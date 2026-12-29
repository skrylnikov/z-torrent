mod queue;
use super::*;
pub(super) async fn catalog(
    State(client): Session,
    query: String,
) -> Result<Json<Vec<ztorrent_rust::CatalogEntry>>, Failure> {
    client
        .search_catalog(query)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

pub(super) async fn catalog_view(
    State(client): Session,
    query: String,
) -> Result<Json<ztorrent_rust::CatalogView>, Failure> {
    client
        .catalog_view(query)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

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

pub(super) async fn feed_item(
    State(client): Session,
    Path((id, index)): Path<(String, usize)>,
) -> Result<StatusCode, Failure> {
    let torrent = inspect::find(&client, &id)?;
    client
        .add_feed_item(torrent.session_id(), index)
        .await
        .map_err(|e| (StatusCode::UNPROCESSABLE_ENTITY, e.to_string()))?;
    Ok(StatusCode::CREATED)
}

pub(super) async fn add(
    State(client): Session,
    Path(kind): Path<String>,
    body: Bytes,
) -> Result<StatusCode, Failure> {
    let result = match kind.as_str() {
        "rss" => {
            let url = std::str::from_utf8(&body).unwrap_or_default().trim();
            client
                .subscribe_rss(url)
                .await
                .map_err(|e| (StatusCode::UNPROCESSABLE_ENTITY, e.to_string()))?;
            return Ok(StatusCode::CREATED);
        }
        "file" => client.add(body.as_ref()).await,
        "magnet" => {
            let uri = std::str::from_utf8(&body).unwrap_or_default().trim();
            if !uri.starts_with("magnet:?") {
                return Err((
                    StatusCode::BAD_REQUEST,
                    tr!("Нужна magnet-ссылка", "Magnet link required").into(),
                ));
            }
            let lookup = client
                .prepare_magnet(uri.to_owned(), None)
                .map_err(|e| (StatusCode::UNPROCESSABLE_ENTITY, e.to_string()))?;
            match lookup.download(Duration::from_secs(120)).await {
                Err(e) if e.is::<tokio::time::error::Elapsed>() => {
                    return Err((
                        StatusCode::GATEWAY_TIMEOUT,
                        tr!(
                            "Не удалось получить метаданные за 2 минуты",
                            "Metadata request timed out after 2 minutes"
                        )
                        .into(),
                    ));
                }
                result => result,
            }
        }
        _ => return Err((StatusCode::NOT_FOUND, kind)),
    };
    result.map_err(|e| (StatusCode::UNPROCESSABLE_ENTITY, e.to_string()))?;
    Ok(StatusCode::CREATED)
}

pub(super) async fn subscription(
    State(client): Session,
    Path((id, action)): Path<(String, String)>,
) -> Result<StatusCode, Failure> {
    client
        .subscription_action(&id, &action)
        .await
        .map_err(|e| (StatusCode::CONFLICT, e.to_string()))?;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn change(
    State(client): Session,
    Path((id, action)): Path<(String, String)>,
) -> Result<StatusCode, Failure> {
    let torrent = inspect::find(&client, &id)?;
    match action.as_str() {
        "follow" => client.follow_updates(torrent.session_id()).await,
        "pause" => torrent.pause().await,
        "resume" => torrent.resume().await,
        "remove" => torrent.remove().await,
        _ => return Err((StatusCode::NOT_FOUND, action)),
    }
    .map_err(|e| (StatusCode::CONFLICT, e.to_string()))?;
    Ok(StatusCode::NO_CONTENT)
}
