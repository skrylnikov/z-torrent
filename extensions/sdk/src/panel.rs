use serde::{Deserialize, Serialize};

/// Plain text panel rendered by the client.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Panel {
    pub title: String,
    pub rows: Vec<Row>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Row {
    pub label: String,
    pub value: String,
    pub progress: Option<u8>,
    /// Index in the media catalog supplied with this panel request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<usize>,
}

impl Panel {
    /// Keep extension content bounded and single-line on both clients.
    pub fn valid(&self) -> bool {
        let text =
            |s: &str| !s.trim().is_empty() && s.len() <= 256 && !s.contains(char::is_control);
        text(&self.title)
            && (1..=16).contains(&self.rows.len())
            && self
                .rows
                .iter()
                .all(|r| text(&r.label) && text(&r.value) && r.progress.is_none_or(|n| n <= 100))
    }
}
