use serde_json::{Value, json};
use ztorrent_extension_sdk::{
    Panel,
    metrics::{bytes, name, row},
};
ztorrent_extension_sdk::extension!(respond);

fn respond(input: &Value) -> Value {
    let ru = input["request"]["language"] == "ru";
    let t = |a: &'static str, b: &'static str| if ru { a } else { b };
    let cfg = &input["automation"];
    let mode = if cfg["automatic"] == true {
        t("Автоматически", "Automatic")
    } else {
        t("Предпросмотр", "Preview")
    };
    let mut rules = Vec::new();
    if cfg["rule"]["ratio_enabled"] == true
        && let Some(r) = cfg["rule"]["ratio"].as_u64()
    {
        rules.push(format!(
            "{} ≥ {:.2}",
            t("Рейтинг", "Ratio"),
            r as f64 / 100.
        ));
    }
    if cfg["rule"]["hours_enabled"] == true
        && let Some(h) = cfg["rule"]["hours"].as_u64()
    {
        rules.push(format!(
            "{} ≥ {} {}",
            t("Раздача", "Seeding"),
            h,
            t("ч", "h")
        ));
    }
    let rule = rules.join(if cfg["rule"]["any"] == true {
        t(" или ", " or ")
    } else {
        t(" и ", " and ")
    });
    let files = if cfg["rule"]["files"] == true {
        t("Удалять", "Delete")
    } else {
        t("Сохранять", "Keep")
    };
    let mut jobs: Vec<_> = input["torrents"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|j| j["eligible"] == true)
        .collect();
    jobs.sort_by_key(|j| std::cmp::Reverse(j["done"].as_u64().unwrap_or_default()));
    let mut rows = vec![
        row(t("Режим", "Mode"), mode, None),
        row(t("Завершённые торренты", "Completed torrents"), rule, None),
        row(t("Файлы на диске", "Files on disk"), files, None),
        row(
            t("Убрано за сеанс", "Removed this session"),
            cfg["processed"].to_string(),
            None,
        ),
        row(
            t("Подходят под правило", "Matching torrents"),
            jobs.len().to_string(),
            None,
        ),
    ];
    for job in jobs.into_iter().take(11) {
        rows.push(row(
            name(job),
            bytes(job["done"].as_u64().unwrap_or_default() as u128),
            None,
        ));
    }
    json!(Panel {
        title: t("Автоочистка", "Auto Cleaner").into(),
        rows
    })
}
