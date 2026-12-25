//! Formatting shared by statistics panels.
use crate::Row;
use serde_json::Value;

pub fn bytes(n: u128) -> String {
    let mut value = n as f64;
    for unit in ["B", "KiB", "MiB", "GiB", "TiB", "PiB"] {
        if value < 1024. || unit == "PiB" {
            return if unit == "B" {
                format!("{n} B")
            } else {
                format!("{value:.2} {unit}")
            };
        }
        value /= 1024.;
    }
    unreachable!()
}

pub fn name(t: &Value) -> String {
    let text: String = t["name"]
        .as_str()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control() && !matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        .take(60)
        .collect();
    if text.trim().is_empty() {
        "—".into()
    } else {
        text
    }
}

pub fn row(label: impl Into<String>, value: impl Into<String>, progress: Option<u8>) -> Row {
    Row {
        label: label.into(),
        value: value.into(),
        progress,
        media: None,
    }
}
