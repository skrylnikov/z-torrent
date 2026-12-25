use serde_json::{Value, json};
use ztorrent_extension_sdk::{
    Panel,
    metrics::{bytes, name, row},
};
ztorrent_extension_sdk::extension!(respond);

fn ratio(sent: u128, received: u128) -> String {
    if received == 0 {
        return "—".into();
    }
    format!("{:.2}", sent as f64 / received as f64)
}

fn respond(input: &Value) -> Value {
    let ru = input["request"]["language"] == "ru";
    let tr = |ru_text: &'static str, en: &'static str| if ru { ru_text } else { en };
    let torrents = input["torrents"].as_array().unwrap();
    let (mut sent, mut received) = (0u128, 0u128);
    let mut ranked = Vec::new();
    for t in torrents {
        let up = t["sent"].as_u64().unwrap_or_default() as u128;
        let down = t["received"].as_u64().unwrap_or_default() as u128;
        sent += up;
        received += down;
        if down > 0 {
            ranked.push((up, down, t));
        }
    }
    ranked.sort_by(|(a, b, _), (x, y, _)| (x * b).cmp(&(a * y)).then(x.cmp(a)));
    let reached = ranked.iter().filter(|(up, down, _)| up >= down).count();
    let mut rows = vec![
        row(
            tr("Общий рейтинг", "Overall ratio"),
            ratio(sent, received),
            None,
        ),
        row(
            tr("Отдано / скачано", "Uploaded / downloaded"),
            format!("{} / {}", bytes(sent), bytes(received)),
            None,
        ),
        row(
            tr("Без скачанных данных", "No downloaded data"),
            (torrents.len() - ranked.len()).to_string(),
            None,
        ),
        row(
            tr("Рейтинг ≥ 1", "Ratio ≥ 1"),
            format!("{reached} / {}", ranked.len()),
            None,
        ),
        row(
            tr("Лидеры · цель 1,00", "Top ratios · target 1.00"),
            format!("{} / {}", ranked.len().min(11), ranked.len()),
            None,
        ),
    ];
    for (up, down, t) in ranked.into_iter().take(11) {
        rows.push(row(
            name(t),
            format!(
                "↑ {}   ↓ {}   ·   {}",
                bytes(up),
                bytes(down),
                ratio(up, down)
            ),
            Some((100 * up / down).min(100) as u8),
        ));
    }
    json!(Panel {
        title: tr("Рейтинг отдачи", "Ratio Monitor").into(),
        rows
    })
}

#[test]
fn weighted_ratio_and_zero_downloads() {
    let result = respond(
        &json!({"torrents":[{"sent":100,"received":200},{"name":"best","sent":30,"received":10},{"sent":80,"received":0}]}),
    );
    let rows = &result["rows"];
    assert_eq!(rows[0]["value"], "1.00");
    assert_eq!(rows[2]["value"], "1");
    assert_eq!(rows[5]["label"], "best");
    assert_eq!(rows[6]["progress"], 50);
    assert_eq!(ratio(10, 0), "—");
}
