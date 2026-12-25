use serde_json::{Value, json};
use ztorrent_extension_sdk::{
    Panel,
    metrics::{name, row},
};
ztorrent_extension_sdk::extension!(respond);

fn respond(input: &Value) -> Value {
    let ru = input["request"]["language"] == "ru";
    let t = |a: &'static str, b: &'static str| if ru { a } else { b };
    let cfg = &input["automation"];
    let path = cfg["folder"]
        .as_str()
        .map(|path| name(&json!({"name":path})))
        .unwrap_or_else(|| t("Выберите в настройках", "Choose in settings").into());
    let mut rows = vec![
        row(t("Папка", "Folder"), path, None),
        row(t("Формат", "Format"), "*.torrent", None),
        row(
            t("Исходные файлы", "Source files"),
            t("Сохраняются", "Kept"),
            None,
        ),
        row(
            t("Обработано за сеанс", "Processed this session"),
            cfg["processed"].to_string(),
            None,
        ),
    ];
    if let Some(recent) = cfg["recent"].as_array() {
        for file in recent.iter().take(10) {
            rows.push(row(
                name(&json!({"name":file})),
                t("Обработан", "Processed"),
                None,
            ));
        }
    }
    json!(Panel {
        title: t("Папка импорта", "Watch Folder").into(),
        rows
    })
}
