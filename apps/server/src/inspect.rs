use super::*;
use ztorrent_rust::{Torrent, TrackerState};

pub fn find(client: &Client, id: &str) -> Result<Torrent, Failure> {
    client
        .torrents()
        .into_iter()
        .find(|t| t.info_hash().is_ok_and(|hash| hash == id))
        .ok_or((
            StatusCode::NOT_FOUND,
            tr!("Торрент не найден", "Torrent not found").into(),
        ))
}

pub async fn inspect(
    State(client): Session,
    Path(id): Path<String>,
) -> Result<Json<Value>, Failure> {
    let torrent = find(&client, &id)?;
    let missing = |e: anyhow::Error| (StatusCode::NOT_FOUND, e.to_string());
    let info = torrent.info().map_err(missing)?;
    let s = torrent.status().map_err(missing)?;
    let a = torrent.activity().map_err(missing)?;
    let files: Vec<_> = info
        .files
        .iter()
        .zip(&a.verified_bytes)
        .map(|(f, done)| json!([f.path, f.length, done]))
        .collect();
    let trackers: Vec<_> = info
        .trackers
        .iter()
        .enumerate()
        .map(|(index, raw)| {
            let host = url::Url::parse(raw)
                .ok()
                .and_then(|u| u.host_str().map(|h| format!("{}://{}", u.scheme(), h)))
                .unwrap_or_default();
            let state = match a
                .trackers
                .get(index)
                .copied()
                .unwrap_or(TrackerState::Unsupported)
            {
                TrackerState::Success => tr!("Ответ получен", "Response received").into(),
                TrackerState::Waiting => tr!("Ожидание ответа", "Awaiting response").into(),
                TrackerState::Paused => tr!("На паузе", "Paused").into(),
                TrackerState::Disabled => tr!("Отключён", "Disabled").into(),
                TrackerState::Unsupported => tr!("Не поддерживается", "Unsupported").into(),
                TrackerState::Failed(e) => diagnostics::tracker_failure(e, crate::russian()),
            };
            json!([host, state])
        })
        .collect();
    let peers: Vec<_> = a
        .connections
        .iter()
        .map(|c| {
            json!([
                c.endpoint,
                c.incoming,
                c.transport,
                c.pieces,
                c.downloaded,
                c.uploaded,
                c.mse
            ])
        })
        .collect();
    Ok(Json(json!({
        "files":files,"trackers":trackers,"connections":peers,"folder":s.folder,
        "version":format!("{:?}",info.version),"private":info.private,"pieces":info.pieces,"piece":info.piece_size,
        "facts":[[tr!("Сейчас", "Now"),diagnostics::diagnosis(&s,&a,crate::russian())],[tr!("Порт", "Port"),a.port],
        [tr!("За сеанс", "This session"),tf!("Входящих {} · Исходящих {} · Адресов сейчас {}", "Incoming {} · Outgoing {} · Current addresses {}",a.incoming,a.outgoing,a.candidates)],
        [tr!("Неудачи", "Failures"),tf!("Подключение {} · BitTorrent {} · Чтение {}", "Connect {} · BitTorrent {} · Read {}",a.dial_failures,a.handshake_failures,a.read_errors)],
        [tr!("Запросы", "Requests"),tf!("Ждут данные {} · Слотов открыто {} · Запросов {} · Отклонено {}", "Waiting {} · Open slots {} · Requests {} · Rejected {}",a.demand,a.unchoked,a.requests,a.rejected)]]
    })))
}

pub async fn download(
    State(client): Session,
    Path((id, index)): Path<(String, usize)>,
) -> Result<Response, Failure> {
    let torrent = find(&client, &id)?;
    let len = torrent
        .files()
        .ok()
        .and_then(|files| files.get(index).map(|file| file.length))
        .ok_or((
            StatusCode::NOT_FOUND,
            tr!("Файл не найден", "File not found").into(),
        ))?;
    if torrent
        .activity()
        .ok()
        .and_then(|a| a.verified_bytes.get(index).copied())
        != Some(len)
    {
        return Err((
            StatusCode::CONFLICT,
            tr!("Файл ещё не загружен", "File not downloaded yet").into(),
        ));
    }
    let stream = async_stream::stream! {
        let mut offset=0;
        while offset<len{
            match torrent.read(index,offset as u64,(len-offset).min(512*1024)).await{
                Ok(bytes) if !bytes.is_empty()=>{offset+=bytes.len();yield Ok(bytes);}
                _=>{yield Err(std::io::Error::other("File unavailable"));break;}
            }
        }
    };
    Ok(Response::builder()
        .header("content-type", "application/octet-stream")
        .header("content-disposition", "attachment")
        .header("content-length", len)
        .body(axum::body::Body::from_stream(stream))
        .unwrap())
}
