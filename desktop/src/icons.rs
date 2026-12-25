use gpui_kit::{
    AssetSource, Result, SharedString,
    assets::{Assets, icon_assets},
};
use std::borrow::Cow;

icon_assets!(
    SectionAssets,
    [
        Clapperboard,
        Music,
        List,
        ChartNoAxesCombined,
        Folder,
        Star,
        Puzzle,
        BrushCleaning,
        LayoutDashboard,
        ChartPie,
        TrendingUp,
        FolderInput
    ]
);

pub struct AppAssets;
impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match SectionAssets.load(path)? {
            None => Assets.load(path),
            icon => Ok(icon),
        }
    }
    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = Assets.list(path)?;
        paths.extend(SectionAssets.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

#[test]
fn section_icons_are_embedded() {
    let icons = SectionAssets.list("icons/").unwrap();
    assert_eq!(icons.len(), 12);
    for path in icons {
        assert!(
            AppAssets
                .load(&path)
                .unwrap()
                .is_some_and(|svg| !svg.is_empty())
        );
    }
    assert!(AppAssets.load("icons/settings.svg").unwrap().is_some());
}
