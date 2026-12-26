mod queue;
use super::*;
pub(super) async fn list(
    State(client): Session,
    axum::Extension(config): axum::Extension<Arc<Config>>,
) -> Json<queue::Queue> {
    let sidebar = config
        .extensions
        .try_lock()
        .ok()
        .map(|manager| manager.sidebar());
    Json(queue::snapshot(&client, sidebar))
}

pub(super) async fn add(
    State(client): Session,
    Path(kind): Path<String>,
    body: Bytes,
) -> Result<StatusCode, Failure> {
    let result = match kind.as_str() {
        "file" => client.add(body.as_ref()).await,
        "magnet" => {
            let uri = std::str::from_utf8(&body).unwrap_or_default().trim();
            if !uri.starts_with("magnet:?") {
                return Err((
                    StatusCode::BAD_REQUEST,
                    tr!("Нужна magnet-ссылка", "Magnet link required").into(),
                ));
            }
            timeout(Duration::from_secs(120), client.add(uri))
                .await
                .map_err(|_| {
                    (
                        StatusCode::GATEWAY_TIMEOUT,
                        tr!(
                            "Не удалось получить метаданные за 2 минуты",
                            "Metadata request timed out after 2 minutes"
                        )
                        .into(),
                    )
                })?
        }
        _ => return Err((StatusCode::NOT_FOUND, kind)),
    };
    result.map_err(|e| (StatusCode::UNPROCESSABLE_ENTITY, e.to_string()))?;
    Ok(StatusCode::CREATED)
}

pub(super) async fn change(
    State(client): Session,
    Path((id, action)): Path<(String, String)>,
) -> Result<StatusCode, Failure> {
    let torrent = inspect::find(&client, &id)?;
    match action.as_str() {
        "pause" => torrent.pause().await,
        "resume" => torrent.resume().await,
        "remove" => torrent.remove().await,
        _ => return Err((StatusCode::NOT_FOUND, action)),
    }
    .map_err(|e| (StatusCode::CONFLICT, e.to_string()))?;
    Ok(StatusCode::NO_CONTENT)
}
