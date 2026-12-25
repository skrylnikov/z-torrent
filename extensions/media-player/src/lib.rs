use serde_json::{Value, json};
use ztorrent_extension_sdk::{Panel, Row};
ztorrent_extension_sdk::extension!(respond);

fn respond(input: &Value) -> Value {
    let request = &input["request"];
    if request["method"] != "ui.panel" {
        return json!({"error":"unknown method"});
    }
    let ru = request["language"] == "ru";
    let mut tracks: Vec<_> = request["media"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .collect();
    tracks.sort_by_key(|(_, file)| file["name"].as_str().unwrap_or_default().to_lowercase());
    let mut rows: Vec<_> = tracks
        .into_iter()
        .take(16)
        .map(|(index, file)| Row {
            label: file["name"].as_str().unwrap_or("—").into(),
            value: format!(
                "{:.1} MiB",
                file["size"].as_u64().unwrap_or_default() as f64 / 1048576.
            ),
            progress: None,
            media: Some(index),
        })
        .collect();
    if rows.is_empty() {
        rows.push(Row {
            label: if ru {
                "Нет медиафайлов"
            } else {
                "No media files"
            }
            .into(),
            value: "—".into(),
            progress: None,
            media: None,
        });
    }
    json!(Panel {
        title: if ru {
            "Медиаплеер"
        } else {
            "Media player"
        }
        .into(),
        rows
    })
}
