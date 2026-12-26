use super::*;
use std::sync::Arc;

pub trait SlotDisplay {
    fn title(&self) -> &str;
    fn glyph(&self) -> gpui_kit::assets::IconName;
}
impl SlotDisplay for engine::Slot {
    fn title(&self) -> &str {
        let t = &self.section.title;
        if crate::russian() {
            t.ru.as_deref().unwrap_or(&t.en)
        } else {
            &t.en
        }
    }
    fn glyph(&self) -> gpui_kit::assets::IconName {
        use engine::SectionIcon::*;
        use gpui_kit::assets::IconName as Svg;
        match self.section.icon {
            Film => Svg::Clapperboard,
            Music => Svg::Music,
            List => Svg::List,
            Chart => Svg::ChartNoAxesCombined,
            Folder => Svg::Folder,
            Star => Svg::Star,
            Puzzle => Svg::Puzzle,
            BrushCleaning => Svg::BrushCleaning,
            LayoutDashboard => Svg::LayoutDashboard,
            ChartPie => Svg::ChartPie,
            TrendingUp => Svg::TrendingUp,
            FolderInput => Svg::FolderInput,
        }
    }
}

#[derive(Clone)]
pub struct Card {
    #[cfg(target_os = "macos")]
    pub session_id: usize,
    pub mime: &'static str,
    pub label: String,
    pub detail: String,
    pub url: String,
    pub cover: Option<Arc<Image>>,
}

impl Desktop {
    #[cfg(target_os = "macos")]
    pub fn start_video(
        &mut self,
        package: String,
        title: String,
        url: &str,
        mime: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return;
        };
        let RawWindowHandle::AppKit(raw) = handle.as_raw() else {
            return;
        };
        // SAFETY: the window lends its NSView for this main-thread event.
        let parent = unsafe { raw.ns_view.cast::<objc2_app_kit::NSView>().as_ref() };
        match crate::player::Video::attach(parent, package, title, url, mime) {
            Ok(video) => {
                self.audio = None;
                let session = Arc::downgrade(&video.session);
                self.video = Some(video);
                let url = url.to_owned();
                let executor = cx.background_executor().clone();
                cx.spawn(async move |view, cx| {
                    let mut reported = false;
                    while session.upgrade().is_some() {
                        executor.timer(std::time::Duration::from_millis(500)).await;
                        if !view
                            .update(cx, |this, cx| {
                                let Some(video) =
                                    this.video.as_mut().filter(|_| session.upgrade().is_some())
                                else {
                                    return false;
                                };
                                let state = video.poll();
                                if state != video.state {
                                    video.state = state;
                                    cx.notify();
                                }
                                if !reported && let Some(seconds) = video.duration() {
                                    let _ =
                                        this.tx.send(Command::MediaDuration(url.clone(), seconds));
                                    reported = true;
                                }
                                true
                            })
                            .unwrap_or(false)
                        {
                            break;
                        }
                    }
                })
                .detach();
            }
            Err(e) => {
                self.feedback = Some(e.to_string());
                self.message = self.feedback.clone();
            }
        }
        cx.notify();
    }

    pub fn play_cards(&mut self, i: usize, _window: &Window, cx: &mut Context<Self>) {
        let Some(current) = self.cards.get(i) else {
            return;
        };
        #[cfg(target_os = "macos")]
        if current.mime.starts_with("audio/") {
            self.start_audio(self.cards.clone(), i, cx);
        } else if let Some(slot) = &self.slot {
            self.start_video(
                slot.package.clone(),
                current.label.clone(),
                &current.url.clone(),
                current.mime,
                _window,
                cx,
            );
        }
        #[cfg(not(target_os = "macos"))]
        cx.open_url(&current.url.replacen("/media/", "/player#", 1));
    }
    pub fn open_section(&mut self, slot: engine::Slot, page: usize, cx: &mut Context<Self>) {
        if self.extension_busy {
            return;
        }
        self.preferences = false;
        if page == 0 {
            self.cards.clear();
            self.library_page = (0, false);
            self.library_scroll.set_offset(Point::default());
        }
        self.section_panel = None;
        self.slot = Some(slot.clone());
        self.extension_action(
            engine::ExtensionAction::Panel {
                id: slot.package,
                section: Some(slot.section.id),
                page,
                language: tr!("ru", "en").into(),
                kind: engine::Kind::All,
            },
            cx,
        )
    }
    pub fn section_view(
        &self,
        slot: &engine::Slot,
        window: &mut Window,
        cx: &Context<Self>,
    ) -> Div {
        let video = slot.section.view == engine::Layout::Video;
        let refresh = slot.clone();
        let (page, more) = self.library_page;
        let header =
            line()
                .h(px(56.))
                .flex_none()
                .child(
                    tool(
                        "library-sidebar",
                        if self.collapsed {
                            IconName::PanelLeftOpen
                        } else {
                            IconName::PanelLeftClose
                        },
                        tr!("Меню", "Menu"),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.collapsed = !this.collapsed;
                        cx.notify();
                    })),
                )
                .child(
                    drag()
                        .flex_1()
                        .text_size(px(20.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(slot.title().to_string()),
                )
                .child(
                    Button::new("refresh-library")
                        .small()
                        .label(tr!("Обновить", "Refresh"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_section(refresh.clone(), 0, cx)
                        })),
                );
        if more && !self.extension_busy {
            let view = cx.weak_entity();
            let slot = slot.clone();
            window.on_next_frame(move |_, cx| {
                let _ = view.update(cx, |this, cx| {
                    let scroll = &this.library_scroll;
                    if !this.preferences
                        && this.slot.as_ref() == Some(&slot)
                        && this.library_page == (page, true)
                        && scroll.max_offset().y + scroll.offset().y <= px(320.)
                    {
                        this.open_section(slot, page + 1, cx);
                    }
                });
            });
        }
        let query = self.search.read(cx).value().trim().to_lowercase();
        let mut grid = div().flex().flex_wrap().gap_4().pb_4();
        let mut visible = false;
        if slot.section.view == engine::Layout::Panel
            && let Some(panel) = &self.section_panel
        {
            grid = div().flex().flex_col().gap_3().w_full();
            for row in &panel.rows {
                visible = true;
                grid = grid.child(
                    line()
                        .w_full()
                        .child(div().flex_1().truncate().child(row.label.clone()))
                        .child(div().truncate().child(row.value.clone())),
                );
                if let Some(percent) = row.progress {
                    grid = grid.child(
                        div().h(px(4.)).w_full().bg(rgb(0xdce3ec)).child(
                            div()
                                .h_full()
                                .bg(rgb(self.prefs.accent))
                                .w(relative(percent as f32 / 100.)),
                        ),
                    );
                }
            }
        }
        for (i, card) in self.cards.iter().enumerate() {
            if !card.label.to_lowercase().contains(&query) {
                continue;
            }
            visible = true;
            let title = card
                .label
                .rsplit_once('.')
                .map_or(card.label.as_str(), |(stem, _)| stem)
                .replace('.', " ");
            let mut art = div()
                .relative()
                .w_full()
                .h(px(if video { 219. } else { 146. }))
                .rounded_lg()
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgb([0x30536b, 0x674655, 0x385e5c, 0x514e7c][i % 4]));
            if let Some(cover) = &card.cover {
                art = art.child(img(cover.clone()).size_full().object_fit(ObjectFit::Cover));
            } else {
                art = art.child(
                    Icon::new(slot.glyph())
                        .with_size(px(38.))
                        .text_color(rgba(0xffffffbb)),
                );
            }
            art = art.child(
                div()
                    .absolute()
                    .bottom_2()
                    .right_2()
                    .rounded_full()
                    .p_2()
                    .bg(rgba(0x101725b0))
                    .child(icon(IconName::Play, 0xffffff)),
            );
            let label = card.label.clone();
            grid = grid.child(
                div()
                    .id(("media-card", i))
                    .w(px(146.))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .cursor_pointer()
                    .hover(|d| d.opacity(0.85))
                    .tooltip(move |w, c| Tooltip::new(label.clone()).build(w, c))
                    .child(art)
                    .child(
                        div()
                            .mt_1()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(div().text_color(rgb(MUTED)).child(card.detail.clone()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.play_cards(i, window, cx);
                    })),
            );
        }
        if !visible {
            grid = grid.child(self.feedback.clone().unwrap_or_else(|| {
                if query.is_empty() {
                    tr!(
                        "Добавьте торрент и обновите список",
                        "Add a media torrent and refresh the list"
                    )
                    .into()
                } else {
                    tr!("Нет совпадений", "No matches").into()
                }
            }));
        }
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .bg(rgb(0xffffff))
            .rounded_xl()
            .px_5()
            .child(header)
            .child(
                div()
                    .id("extension-section")
                    .flex_1()
                    .track_scroll(&self.library_scroll)
                    .overflow_y_scroll()
                    .child(grid),
            )
    }
}
