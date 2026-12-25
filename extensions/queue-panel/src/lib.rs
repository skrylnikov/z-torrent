use serde_json::{Value, json};
use ztorrent_extension_sdk::{Panel, Row};

ztorrent_extension_sdk::extension!(respond);

fn respond(input: &Value) -> Value {
    if input["request"]["method"] != "ui.panel" {
        return json!({"error":"unknown method"});
    }
    let torrents = input["torrents"].as_array().unwrap();
    let ru = input["request"]["language"] == "ru";
    let mut rows = vec![Row {
        label: if ru {
            "Завершено"
        } else {
            "Completed"
        }
        .into(),
        value: format!(
            "{} / {}",
            torrents.iter().filter(|t| t["finished"] == true).count(),
            torrents.len()
        ),
        progress: None,
        media: None,
    }];
    for t in torrents.iter().take(10) {
        let size = t["size"].as_u64().unwrap_or_default();
        let done = t["done"].as_u64().unwrap_or_default();
        let progress = (done as u128 * 100)
            .checked_div(size as u128)
            .map(|p| p.min(100) as u8);
        let name: String = t["name"]
            .as_str()
            .unwrap_or_default()
            .chars()
            .filter(|c| !c.is_control())
            .take(60)
            .collect();
        rows.push(Row {
            label: if name.trim().is_empty() {
                "—".into()
            } else {
                name
            },
            value: progress
                .map(|p| format!("{p}%"))
                .unwrap_or_else(|| "—".into()),
            progress,
            media: None,
        });
    }
    json!(Panel {
        title: if ru {
            "Очередь загрузок"
        } else {
            "Download queue"
        }
        .into(),
        rows
    })
}
