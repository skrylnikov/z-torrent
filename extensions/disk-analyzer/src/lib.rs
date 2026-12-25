use serde_json::{Value, json};
use ztorrent_extension_sdk::{
    Panel,
    metrics::{bytes, name, row},
};
ztorrent_extension_sdk::extension!(respond);

fn respond(input: &Value) -> Value {
    let ru = input["request"]["language"] == "ru";
    let tr = |ru_text: &'static str, en: &'static str| if ru { ru_text } else { en };
    let torrents = input["torrents"].as_array().unwrap();
    let mut ranked: Vec<_> = torrents
        .iter()
        .map(|t| (t["done"].as_u64().unwrap_or_default() as u128, t))
        .collect();
    ranked.sort_by_key(|(n, _)| std::cmp::Reverse(*n));
    let total: u128 = ranked.iter().map(|(n, _)| n).sum();
    let size: u128 = torrents
        .iter()
        .map(|t| t["size"].as_u64().unwrap_or_default() as u128)
        .sum();
    let share = |n: u128| {
        (100 * n + total / 2)
            .checked_div(total)
            .map(|p| p.min(100) as u8)
    };
    let mut rows = vec![
        row(tr("Проверено", "Verified data"), bytes(total), None),
        row(
            tr("Осталось до полного объёма", "Remaining to full size"),
            bytes(size.saturating_sub(total)),
            None,
        ),
    ];
    let mut groups = [0u128; 5];
    if let Some(types) = input["file_types"].as_object() {
        for (ext, n) in types {
            let category = match ext.as_str() {
                "mp4" | "avi" | "webm" | "mkv" | "mov" | "m4v" | "ts" | "wmv" | "m2ts" | "mpg"
                | "mpeg" => 0,
                "mp3" | "aac" | "flac" | "m4a" | "wav" | "opus" | "ogg" | "ape" | "alac"
                | "wma" => 1,
                "jpg" | "png" | "jpeg" | "gif" | "webp" | "heic" | "avif" | "bmp" => 2,
                "zip" | "7z" | "rar" | "iso" | "tar" | "gz" | "xz" | "dmg" => 3,
                _ => 4,
            };
            groups[category] += n.as_u64().unwrap_or_default() as u128;
        }
    }
    let labels = if ru {
        [
            "Видео",
            "Музыка",
            "Изображения",
            "Архивы и образы",
            "Остальное",
        ]
    } else {
        ["Video", "Music", "Images", "Archives and images", "Other"]
    };
    for (label, n) in labels.into_iter().zip(groups) {
        if n > 0 {
            rows.push(row(label, bytes(n), share(n)));
        }
    }
    rows.push(row(
        tr("Крупнейшие торренты", "Largest torrents"),
        format!("{} / {}", ranked.len().min(8), ranked.len()),
        None,
    ));
    for (n, t) in ranked.into_iter().take(8) {
        rows.push(row(name(t), bytes(n), share(n)));
    }
    json!(Panel {
        title: tr("Анализ диска", "Disk Analyzer").into(),
        rows
    })
}

#[test]
fn partial_and_types() {
    let result = respond(
        &json!({"torrents":[{"name":"small","size":1000,"done":20},{"name":"large","size":80,"done":80}],"file_types":{"mp3":12,"flac":8,"avi":80}}),
    );
    assert_eq!(result["rows"][1]["value"], "980 B");
    assert_eq!(result["rows"][3]["progress"], 20);
    assert_eq!(result["rows"][5]["label"], "large");
}
