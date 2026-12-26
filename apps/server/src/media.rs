use super::*;
pub(super) async fn artwork(
    axum::Extension(config): axum::Extension<Arc<Config>>,
    Path(token): Path<String>,
) -> Result<Response, StatusCode> {
    let source = config.player.artwork(&token).ok_or(StatusCode::NOT_FOUND)?;
    let bytes = source.load().await.ok_or(StatusCode::NOT_FOUND)?;
    Ok(Response::builder()
        .header("content-type", "image/jpeg")
        .header("cache-control", "private, no-store")
        .header("cross-origin-resource-policy", "same-origin")
        .body(axum::body::Body::from(bytes))
        .unwrap())
}

pub(super) async fn playback(
    axum::Extension(config): axum::Extension<Arc<Config>>,
    Path(token): Path<String>,
    method: axum::http::Method,
    headers: axum::http::HeaderMap,
) -> Result<Response, StatusCode> {
    config.player.serve(&token, method, headers)
}
