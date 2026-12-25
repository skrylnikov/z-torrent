use serde_json::{Value, json};
use ztorrent_extension_sdk::{
    Panel,
    metrics::{bytes, name, row},
};
ztorrent_extension_sdk::extension!(respond);

fn respond(input: &Value) -> Value {
    let ru = input["request"]["language"] == "ru";
    let t = |a: &'static str, b: &'static str| if ru { a } else { b };
    let jobs = input["torrents"].as_array().unwrap();
    let sum = |key: &str| {
        jobs.iter()
            .map(|j| j[key].as_u64().unwrap_or_default() as u128)
            .sum::<u128>()
    };
    let (done, size) = (sum("done"), sum("size"));
    let speed = |v| format!("{}/{}", bytes(v), t("с", "s"));
    let mut groups = [0; 5];
    let mut active = Vec::new();
    for job in jobs {
        let group = if !job["error"].is_null() {
            4
        } else if job["paused"] == true {
            2
        } else if job["queued"] == true {
            3
        } else if job["finished"] == true {
            1
        } else {
            0
        };
        groups[group] += 1;
        let up = job["up"].as_u64().unwrap_or_default() as u128;
        let down = job["down"].as_u64().unwrap_or_default() as u128;
        if up + down > 0 {
            active.push((down, up, job));
        }
    }
    active.sort_by_key(|(down, up, _)| std::cmp::Reverse(down + up));
    let mut rows = vec![
        row(
            t("Всего торрентов", "Total torrents"),
            jobs.len().to_string(),
            None,
        ),
        row(
            t("Проверено", "Verified"),
            format!("{} / {}", bytes(done), bytes(size)),
            (100 * done).checked_div(size).map(|p| p.min(100) as u8),
        ),
        row(
            t("Скорость", "Speed"),
            format!("↓ {}   ↑ {}", speed(sum("down")), speed(sum("up"))),
            None,
        ),
        row(
            t("Трафик", "Traffic"),
            format!("↓ {}   ↑ {}", bytes(sum("received")), bytes(sum("sent"))),
            None,
        ),
    ];
    let labels = if ru {
        ["Загрузка", "Раздача", "На паузе", "В очереди", "Ошибки"]
    } else {
        ["Downloading", "Seeding", "Paused", "Queued", "Errors"]
    };
    for (label, n) in labels.into_iter().zip(groups) {
        rows.push(row(label, n.to_string(), None));
    }
    rows.push(row(
        t("Активный трафик", "Transferring"),
        active.len().to_string(),
        None,
    ));
    for (down, up, job) in active.into_iter().take(6) {
        rows.push(row(
            name(job),
            format!("↓ {}   ↑ {}", speed(down), speed(up)),
            None,
        ));
    }
    json!(Panel {
        title: t("Обзор торрентов", "Torrent Dashboard").into(),
        rows
    })
}

#[test]
fn empty_and_busy() {
    for count in [0, 24] {
        let result =
            respond(&json!({"torrents":vec![json!({"up":1,"finished":true,"paused":true});count]}));
        assert_eq!(result["rows"][6]["value"], count.to_string());
        assert!(serde_json::from_value::<Panel>(result).unwrap().valid());
    }
}
