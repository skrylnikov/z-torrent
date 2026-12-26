//! Optional extension bridge shared by both applications.
mod bridge;
pub mod manager;
pub use bridge::Host;
use serde::Deserialize;
use std::env;
const MAX: usize = 8 * 1024 * 1024;

pub fn download_slots() -> usize {
    env::var("ZT_DOWNLOAD_SLOTS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or_default()
}

#[derive(Deserialize, serde::Serialize, PartialEq, Clone)]
pub struct CatalogItem {
    pub id: &'static str,
    pub title: &'static str,
    pub en: &'static str,
    pub ru: &'static str,
    pub package: &'static str,
}

pub fn catalog() -> &'static [CatalogItem] {
    static ITEMS: std::sync::LazyLock<Vec<CatalogItem>> = std::sync::LazyLock::new(|| {
        serde_json::from_str(include_str!("../../../extensions/catalog.json"))
            .expect("invalid extension catalog")
    });
    &ITEMS
}
