//! Declarative sidebar slot. IDs are local to the package.
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Section {
    pub id: String,
    pub title: Title,
    pub icon: Icon,
    #[serde(default)]
    pub view: Layout,
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Title {
    pub en: String,
    #[serde(default)]
    pub ru: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Icon {
    Film,
    Music,
    List,
    Chart,
    Folder,
    Star,
    Puzzle,
    BrushCleaning,
    LayoutDashboard,
    ChartPie,
    TrendingUp,
    FolderInput,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    #[default]
    Panel,
    Video,
    Audio,
}

/// Validate a single package before registering any of its contributions.
pub fn valid(items: &[Section], panel: bool, media: bool) -> bool {
    let label = |s: &str| {
        !s.trim().is_empty()
            && s.chars().count() <= 40
            && !s.contains(|c: char| {
                c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
            })
    };
    items.len() <= 8
        && items.iter().enumerate().all(|(i, s)| {
            panel
                && (media || s.view == Layout::Panel)
                && (1..=48).contains(&s.id.len())
                && s.id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
                && !items[..i].iter().any(|other| other.id == s.id)
                && label(&s.title.en)
                && s.title.ru.as_deref().is_none_or(label)
        })
}
