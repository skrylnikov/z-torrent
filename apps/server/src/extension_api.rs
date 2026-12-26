use super::*;
pub(super) async fn extension_list(
    axum::Extension(config): axum::Extension<Arc<Config>>,
) -> Json<extensions::manager::View> {
    Json(config.extensions.lock().await.view())
}

fn parse_action(body: &[u8]) -> serde_json::Result<extensions::manager::Action> {
    let mut request: Value = serde_json::from_slice(body)?;
    if request.get("id").is_none()
        && let Some(name) = request["action"]
            .as_str()
            .and_then(|a| a.strip_prefix("install_"))
        && let Some(item) = extensions::catalog()
            .iter()
            .find(|i| i.package.replace('-', "_") == name)
    {
        request["action"] = json!("install");
        request["id"] = json!(item.id);
    }
    serde_json::from_value(request)
}

#[test]
fn catalog_actions() {
    for item in extensions::catalog() {
        for request in [
            json!({"action":"install","id":item.id}),
            json!({"action":format!("install_{}",item.package.replace('-', "_"))}),
        ] {
            assert!(
                matches!(parse_action(request.to_string().as_bytes()).unwrap(), extensions::manager::Action::Install{id} if id==item.id)
            );
        }
    }
}

pub(super) async fn extension_action(
    State(client): Session,
    axum::Extension(config): axum::Extension<Arc<Config>>,
    body: Bytes,
) -> Result<Json<Value>, Failure> {
    let action = parse_action(&body).map_err(|_| {
        (
            StatusCode::BAD_REQUEST,
            "Invalid extension action".to_string(),
        )
    })?;
    manage(&client, &config, action).await
}

pub(super) async fn extension_upload(
    State(client): Session,
    axum::Extension(config): axum::Extension<Arc<Config>>,
    body: Bytes,
) -> Result<Json<Value>, Failure> {
    manage(
        &client,
        &config,
        extensions::manager::Action::Import(body.to_vec()),
    )
    .await
}

async fn manage(
    client: &Arc<Client>,
    config: &Config,
    action: extensions::manager::Action,
) -> Result<Json<Value>, Failure> {
    let mut manager = config.extensions.lock().await;
    let reply = manager
        .apply(client, action)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    let state = manager.view();
    drop(manager);
    Ok(Json(
        json!({"state":state,"password":reply.password,"panel":reply.panel,"tracks":reply.tracks,"page":reply.page,"more":reply.more}),
    ))
}
