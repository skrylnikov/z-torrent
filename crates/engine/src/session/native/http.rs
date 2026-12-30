//! Loopback playback endpoint. Resolve only files in a live layout and read
//! from the same verified file handles used by the session ABI.
use super::*;
use bytes::Bytes;
use http_body_util::{BodyExt, Empty, StreamBody, combinators::UnsyncBoxBody};
use hyper::{
    Method, Request, Response, StatusCode,
    body::{Frame, Incoming},
    header,
    server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use std::{convert::Infallible, ops::Range};
use url::Url;

const PATH: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~')
    .remove(b'!')
    .remove(b'*')
    .remove(b'\'')
    .remove(b'(')
    .remove(b')');
const PREFIX: &str = "/z-torrent/";
type Body = UnsyncBoxBody<Bytes, anyhow::Error>;

#[derive(Clone)]
pub(super) struct Server {
    pub base: String,
    host: String,
    origin: Option<String>,
}

fn empty(status: StatusCode) -> Response<Body> {
    let mut res = Response::new(Empty::new().map_err(|never| match never {}).boxed_unsync());
    *res.status_mut() = status;
    res
}

pub(super) fn range(value: &str, size: usize) -> Option<Range<usize>> {
    let (a, b) = value.strip_prefix("bytes=")?.split_once('-')?;
    let number = |s: &str| {
        s.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| s.parse::<usize>().ok())
            .flatten()
    };
    let (start, end) = if a.is_empty() {
        (size.saturating_sub(number(b)?), size)
    } else {
        (
            number(a)?,
            if b.is_empty() {
                size
            } else {
                number(b)?.saturating_add(1).min(size)
            },
        )
    };
    (start < end).then_some(start..end)
}

impl Server {
    pub async fn bind(
        addr: Option<SocketAddr>,
        origin: Option<String>,
    ) -> Result<Option<(Self, TcpListener)>> {
        let Some(addr) = addr else {
            ensure!(origin.is_none(), "http_origin requires http_listen");
            return Ok(None);
        };
        ensure!(
            addr.ip().is_loopback(),
            "HTTP streaming requires a loopback address"
        );
        if let Some(s) = &origin {
            let url = Url::parse(s)?;
            ensure!(
                matches!(url.scheme(), "http" | "https")
                    && url.origin().ascii_serialization() == *s,
                "expected exact HTTP(S) origin"
            );
        }
        let listener = TcpListener::bind(addr).await?;
        let host = listener.local_addr()?.to_string();
        Ok(Some((
            Self {
                base: format!("http://{host}/z-torrent"),
                host,
                origin,
            },
            listener,
        )))
    }

    pub fn urls(&self, layout: &Layout, status: &mut Value) {
        let hash = layout.hash.as_string();
        for i in 0..layout.files.len() {
            let path = layout
                .public_path(i)
                .iter()
                .map(|p| utf8_percent_encode(p.to_str().unwrap(), PATH).to_string())
                .collect::<Vec<_>>()
                .join("/");
            status["files"][i]["stream_url"] = json!(format!("{}/{hash}/{path}", self.base));
        }
    }

    pub async fn run(self, n: Arc<Native>, listener: TcpListener) {
        let mut workers = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                _=n.cancel.cancelled()=>break,
                Some(_)=workers.join_next(),if !workers.is_empty()=>(),
                result=listener.accept(),if workers.len()<64=>{
                    let Ok((socket,_))=result else{tokio::time::sleep(Duration::from_millis(100)).await;continue};
                    let (server,n)=(self.clone(),n.clone());
                    workers.spawn(async move{
                        let service=service_fn(|req|server.serve(&n,req));
                        let _=http1::Builder::new().timer(TokioTimer::new()).header_read_timeout(Duration::from_secs(10))
                            .max_buf_size(32768).serve_connection(TokioIo::new(socket),service).await;
                    });
                }
            }
        }
    }

    async fn serve(
        &self,
        n: &Native,
        req: Request<Incoming>,
    ) -> Result<Response<Body>, Infallible> {
        let headers = req.headers();
        if headers
            .get(header::HOST)
            .is_none_or(|v| v != self.host.as_str())
        {
            return Ok(empty(StatusCode::FORBIDDEN));
        }
        let origin = headers.get(header::ORIGIN);
        if let Some(v) = origin
            && v != format!("http://{}", self.host).as_str()
            && self.origin.as_ref().is_none_or(|s| v != s.as_str())
        {
            return Ok(empty(StatusCode::FORBIDDEN));
        }
        let mut res = match *req.method() {
            Method::OPTIONS => empty(StatusCode::NO_CONTENT),
            Method::GET | Method::HEAD => self.file(n, &req).await.unwrap_or_else(empty),
            _ => empty(StatusCode::METHOD_NOT_ALLOWED),
        };
        let headers = res.headers_mut();
        headers.insert(
            header::ALLOW,
            header::HeaderValue::from_static("GET, HEAD, OPTIONS"),
        );
        headers.insert(
            header::CACHE_CONTROL,
            header::HeaderValue::from_static("no-store"),
        );
        headers.insert(
            header::X_CONTENT_TYPE_OPTIONS,
            header::HeaderValue::from_static("nosniff"),
        );
        headers.insert(
            header::CONTENT_SECURITY_POLICY,
            header::HeaderValue::from_static("default-src 'none'; sandbox"),
        );
        if let Some(origin) = origin {
            headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin.clone());
            headers.insert(header::VARY, header::HeaderValue::from_static("Origin"));
            headers.insert(
                header::ACCESS_CONTROL_ALLOW_METHODS,
                header::HeaderValue::from_static("GET, HEAD"),
            );
            headers.insert(
                header::ACCESS_CONTROL_ALLOW_HEADERS,
                header::HeaderValue::from_static("Range, Cache-Control"),
            );
            headers.insert(
                header::ACCESS_CONTROL_EXPOSE_HEADERS,
                header::HeaderValue::from_static("Accept-Ranges, Content-Range"),
            );
        }
        Ok(res)
    }

    async fn file(
        &self,
        n: &Native,
        req: &Request<Incoming>,
    ) -> Result<Response<Body>, StatusCode> {
        let missing = StatusCode::NOT_FOUND;
        let (hash, path) = req
            .uri()
            .path()
            .strip_prefix(PREFIX)
            .and_then(|s| s.split_once('/'))
            .ok_or(missing)?;
        let t = n
            .torrents
            .lock()
            .by_swarm(hash.parse().map_err(|_| missing)?)
            .filter(|t| t.store.layout.hash.as_string() == hash)
            .ok_or(missing)?;
        let mut pathbuf = PathBuf::new();
        for part in path.split('/') {
            let name = percent_decode_str(part)
                .decode_utf8()
                .map_err(|_| StatusCode::BAD_REQUEST)?;
            if matches!(name.as_ref(), "" | "." | "..") || name.contains(['/', '\\', '\0']) {
                return Err(missing);
            }
            pathbuf.push(name.as_ref());
        }
        let layout = &t.store.layout;
        let file = pathbuf
            .strip_prefix(layout.folder.strip_prefix(&layout.base).unwrap())
            .map_err(|_| missing)?;
        let index = layout
            .files
            .iter()
            .position(|f| f.path == file)
            .ok_or(missing)?;
        let entry = &layout.files[index];
        let size = entry.length;
        let mut res = empty(StatusCode::OK);
        let span = if let Some(value) = req.headers().get(header::RANGE) {
            let Some(span) = value.to_str().ok().and_then(|s| range(s, size)) else {
                *res.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
                res.headers_mut().insert(
                    header::CONTENT_RANGE,
                    format!("bytes */{size}").parse().unwrap(),
                );
                return Ok(res);
            };
            *res.status_mut() = StatusCode::PARTIAL_CONTENT;
            res.headers_mut().insert(
                header::CONTENT_RANGE,
                format!("bytes {}-{}/{size}", span.start, span.end - 1)
                    .parse()
                    .unwrap(),
            );
            span
        } else {
            0..size
        };
        if !t.selected(index, &span) {
            return Err(missing);
        }
        let mime = mime_guess::from_path(file).first_or_octet_stream();
        let headers = res.headers_mut();
        headers.insert(header::CONTENT_TYPE, mime.as_ref().parse().unwrap());
        headers.insert(
            header::ACCEPT_RANGES,
            header::HeaderValue::from_static("bytes"),
        );
        headers.insert(header::CONTENT_LENGTH, span.len().into());
        if !matches!(mime.type_().as_str(), "video" | "audio" | "image") {
            headers.insert(
                header::CONTENT_DISPOSITION,
                header::HeaderValue::from_static("attachment"),
            );
        }
        if req.method() == Method::GET && !span.is_empty() {
            // Browsers probe the Ogg tail for duration after reading the header.
            let probe = (mime == "audio/ogg"
                && span.end == size
                && (span.start == 0 || span.len() <= 128 << 10)
                && req.headers().contains_key(header::RANGE)
                && req
                    .headers()
                    .get("sec-fetch-dest")
                    .is_some_and(|v| v == "audio"))
            .then(|| {
                let start = if span.start == 0 {
                    size.saturating_sub(64 << 10)
                } else {
                    span.start
                };
                entry.offset + start..entry.offset + size
            });
            let mut reader = Reader {
                at: entry.offset + span.start,
                end: entry.offset + span.end,
                t,
                index,
            };
            let first = reader
                .chunk(probe)
                .await
                .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
            let rest = futures::stream::try_unfold(reader, |mut reader| async move {
                if reader.at == reader.end {
                    return Ok::<_, anyhow::Error>(None);
                }
                let chunk = reader.chunk(None).await?;
                Ok(Some((chunk, reader)))
            });
            let body = futures::stream::iter([Ok(first)]).chain(rest);
            *res.body_mut() = StreamBody::new(body).boxed_unsync();
        }
        Ok(res)
    }
}

struct Reader {
    t: Arc<Torrent>,
    index: usize,
    at: usize,
    end: usize,
}
impl Reader {
    async fn chunk(&mut self, probe: Option<Range<usize>>) -> Result<Frame<Bytes>> {
        let t = self.t.clone();
        let at = self.at;
        let piece = t.store.layout.piece;
        let len = (self.end - at).min(256 << 10).min(piece - at % piece);
        timeout(
            Duration::from_secs(60),
            t.await_range(self.index, at, len, true, None, probe),
        )
        .await??;
        let local = at - t.store.layout.files[self.index].offset;
        ensure!(
            t.selected(self.index, &(local..local + len)),
            "file deselected"
        );
        let bytes = tokio::task::spawn_blocking(move || {
            let mut data = vec![0; len];
            t.memory.read(&t, at, &mut data)?;
            Ok::<_, std::io::Error>(Bytes::from(data))
        })
        .await??;
        self.at += len;
        Ok(Frame::data(bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_ranges() {
        assert_eq!(range("bytes=2-4", 8), Some(2..5));
        assert_eq!(range("bytes=6-", 8), Some(6..8));
        assert_eq!(range("bytes=-99", 8), Some(0..8));
        assert_eq!(range("bytes=2-8", 8), Some(2..8));
        for value in [
            "bytes=-0",
            "bytes=8-",
            "bytes=4-1",
            "bytes=0-1,4-6",
            "bytes=+",
            "other=1-2",
        ] {
            assert!(range(value, 8).is_none());
        }
        assert!(range("bytes=0-", 0).is_none());
    }
}
