#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

macro_rules! tr {
    ($ru:literal, $en:literal) => {
        if crate::russian() { $ru } else { $en }
    };
}

macro_rules! tf {
    ($ru:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        if crate::russian() { format!($ru $(, $arg)*) } else { format!($en $(, $arg)*) }
    };
}

use settings::Language;
use std::sync::atomic::{AtomicBool, Ordering};

static RUSSIAN: AtomicBool = AtomicBool::new(false);

fn russian() -> bool {
    RUSSIAN.load(Ordering::Relaxed)
}

fn apply_language(language: Language) {
    let ru = match language {
        Language::En => false,
        Language::Ru => true,
        Language::System => std::env::var("ZT_LANG")
            .ok()
            .or_else(sys_locale::get_locale)
            .is_some_and(|locale| {
                locale
                    .split(['-', '_', '.'])
                    .next()
                    .is_some_and(|code| code.eq_ignore_ascii_case("ru"))
            }),
    };
    RUSSIAN.store(ru, Ordering::Relaxed);
}

#[cfg(target_os = "macos")]
mod audio;
mod automation;
#[cfg(target_os = "macos")]
mod backdrop;
mod engine;
mod icons;
mod inspector;
mod library;
#[cfg(not(target_os = "macos"))]
mod package_update;
#[cfg(target_os = "macos")]
mod player;
mod ports;
mod preferences;
mod settings;
mod statistics;
mod system;
#[cfg(target_os = "macos")]
mod updates;
#[cfg(windows)]
mod windows_startup;
use engine::{Command, Sender, Snapshot};
use gpui_kit::base::{Transition, transition};
use gpui_kit::component::{
    ActiveTheme, Icon, IconName, Sizable, Theme, ThemeMode,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
    progress::Progress,
    tooltip::Tooltip,
};
use gpui_kit::{prelude::*, *};
use settings::Settings;
use std::path::PathBuf;
use tokio::sync::{mpsc, watch};
use ztorrent_rust::Status;

const MUTED: u32 = 0x596678;
fn filters() -> [&'static str; 5] {
    [
        tr!("Все торренты", "All torrents"),
        tr!("Загрузки", "Downloads"),
        tr!("Раздачи", "Seeding"),
        tr!("На паузе", "Paused"),
        tr!("Статистика", "Statistics"),
    ]
}

struct Desktop {
    #[cfg(not(target_os = "macos"))]
    package_update: package_update::State,
    tx: Sender,
    state: watch::Receiver<Snapshot>,
    prefs: Settings,
    root: PathBuf,
    tab: usize,
    preferences: bool,
    startup: bool,
    active_utp: bool,
    feedback: Option<String>,
    filter: usize,
    collapsed: bool,
    port_input: Entity<InputState>,
    extension_port: Option<(String, Entity<InputState>)>,
    slot: Option<engine::Slot>,
    section_panel: Option<engine::Panel>,
    cards: Vec<library::Card>,
    library_page: (usize, bool),
    library_scroll: ScrollHandle,
    #[cfg(target_os = "macos")]
    video: Option<player::Video>,
    #[cfg(target_os = "macos")]
    audio: Option<audio::Audio>,
    #[cfg(target_os = "macos")]
    audio_timer: bool,
    extension_busy: bool,
    extension_loading: Option<String>,
    extension_details: Option<String>,
    cleaner: Option<automation::Editor>,
    extension_page: (usize, bool),
    extension_tracks: Vec<(usize, String, &'static str)>,
    extension_view: Option<(String, engine::Panel)>,
    search: Entity<InputState>,
    message: Option<String>,
}

fn bytes(n: u64) -> String {
    if n == 0 {
        return tr!("0 Б", "0 B").into();
    }
    let mut value = n as f64;
    for unit in [
        tr!("Б", "B"),
        tr!("КиБ", "KiB"),
        tr!("МиБ", "MiB"),
        tr!("ГиБ", "GiB"),
        tr!("ТиБ", "TiB"),
    ] {
        if value < 1024. || unit == tr!("ТиБ", "TiB") {
            return format!("{value:.1} {unit}");
        }
        value /= 1024.;
    }
    unreachable!()
}

fn category(s: &Status) -> usize {
    if s.paused {
        3
    } else if s.finished {
        2
    } else {
        1
    }
}

fn line() -> Div {
    div().flex().items_center().gap_3()
}
fn icon(name: IconName, color: u32) -> Icon {
    Icon::new(name).with_size(px(17.)).text_color(rgb(color))
}
fn drag() -> Div {
    div().on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
}
fn tool(id: impl Into<ElementId>, glyph: IconName, hint: &'static str) -> Button {
    Button::new(id)
        .ghost()
        .rounded(px(14.))
        .icon(glyph)
        .tooltip(hint)
}
impl Desktop {
    fn pick(&mut self, cx: &mut Context<Self>) {
        let result = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(tr!("Добавить .torrent", "Add .torrent").into()),
        });
        let tx = self.tx.clone();
        cx.spawn(async move |_, _| {
            if let Ok(Ok(Some(paths))) = result.await {
                for path in paths {
                    let _ = tx.send(Command::File(path));
                }
            }
        })
        .detach()
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        let uri = cx
            .read_from_clipboard()
            .and_then(|v| v.text())
            .unwrap_or_default();
        if uri.trim().starts_with("magnet:?") {
            self.message = None;
            let _ = self.tx.send(Command::Magnet(uri.trim().to_owned()));
        } else {
            self.message = Some(
                tr!(
                    "Скопируйте magnet-ссылку в буфер обмена.",
                    "Copy a magnet link to the clipboard."
                )
                .into(),
            )
        }
        cx.notify()
    }

    fn row(&self, id: usize, s: &Status, known: usize, cx: &Context<Self>) -> Div {
        let pause = !s.paused;
        let progress = if s.finished {
            1.
        } else {
            s.progress_bytes as f32 / s.total_bytes.max(1) as f32
        };
        let (label, tint) = if s.error.is_some() {
            (tr!("Ошибка", "Error"), 0xc34136)
        } else if s.queued {
            (tr!("В очереди", "Queued"), MUTED)
        } else if s.paused {
            (tr!("На паузе", "Paused"), MUTED)
        } else if s.upload_bps > 0 && s.finished {
            (tr!("Раздаётся", "Seeding"), self.prefs.accent)
        } else if s.finished && s.peers == 0 {
            (
                if known == 0 {
                    tr!("Поиск пиров", "Finding peers")
                } else {
                    tr!("Нет подключений", "No connections")
                },
                MUTED,
            )
        } else if s.finished && s.peers == s.seeds {
            (tr!("Только сиды", "Seeds only"), MUTED)
        } else if s.finished {
            (
                tr!("Ожидание запросов", "Awaiting requests"),
                self.prefs.accent,
            )
        } else if s.download_bps > 0 {
            (tr!("Загрузка", "Downloading"), self.prefs.accent)
        } else if s.peers == 0 && known == 0 {
            (tr!("Поиск пиров", "Finding peers"), MUTED)
        } else if s.peers == 0 {
            (tr!("Подключение", "Connecting"), self.prefs.accent)
        } else {
            (tr!("Ожидание данных", "Waiting for data"), MUTED)
        };
        let size = if s.finished {
            bytes(s.total_bytes as u64)
        } else {
            tf!(
                "{:.1}%  ·  {} из {}",
                "{:.1}%  ·  {} of {}",
                progress * 100.,
                bytes(s.progress_bytes as u64),
                bytes(s.total_bytes as u64)
            )
        };
        let peers = if s.paused {
            String::new()
        } else {
            tf!(
                "Пиры {}  ·  Сиды {}",
                "Peers {}  ·  Seeds {}",
                s.peers.saturating_sub(s.seeds),
                s.seeds
            )
        };
        let accent = if s.paused { MUTED } else { self.prefs.accent };
        let folder = s.folder.clone();
        let name = s.name.clone();
        let selected = self
            .state
            .borrow()
            .inspector
            .as_ref()
            .is_some_and(|(key, _, _)| *key == id);
        let details = div()
            .py_2()
            .pl_2()
            .id(("payload", id))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    if event.click_count == 1 {
                        let _ = this.tx.send(Command::Inspect(Some(id)));
                    } else if event.click_count == 2 {
                        if folder.is_dir() {
                            cx.open_with_system(&folder)
                        } else {
                            this.message = Some(tf!(
                                "Папка недоступна · {}",
                                "Folder unavailable · {}",
                                folder.display()
                            ));
                            cx.notify();
                        }
                    }
                }),
            )
            .flex()
            .flex_col()
            .gap_1()
            .min_w_0()
            .flex_1()
            .child(
                line()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .id(("name", id))
                            .tooltip(move |w, c| Tooltip::new(name.clone()).build(w, c))
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(s.name.clone()),
                    )
                    .child(div().text_color(rgb(tint)).child(label)),
            )
            .child(
                line()
                    .text_color(rgb(MUTED))
                    .gap_2()
                    .text_size(px(11.))
                    .child(div().min_w_0().flex_1().truncate().child(size))
                    .child(peers)
                    .child(tf!("↓ {}/с", "↓ {}/s", bytes(s.download_bps)))
                    .child(tf!("↑ {}/с", "↑ {}/s", bytes(s.upload_bps))),
            )
            .child(
                Progress::new(("progress", id))
                    .accessibility_label(s.name.clone())
                    .value(progress * 100.)
                    .color(rgb(accent))
                    .h(px(3.)),
            )
            .children(
                s.error
                    .clone()
                    .map(|e| div().text_color(rgb(tint)).child(e)),
            );
        line()
            .gap_4()
            .rounded_lg()
            .pr_2()
            .when(selected, |d| d.bg(rgba((self.prefs.accent << 8) | 24)))
            .when(!selected, |d| d.hover(|d| d.bg(rgb(0xeff3f8))))
            .border_b_1()
            .border_color(rgba(0x26395416))
            .child(details)
            .child(
                line()
                    .gap_1()
                    .child(
                        tool(
                            ("pause", id),
                            if pause {
                                IconName::Pause
                            } else {
                                IconName::Play
                            },
                            if pause {
                                tr!("Пауза", "Pause")
                            } else {
                                tr!("Продолжить", "Resume")
                            },
                        )
                        .on_click(cx.listener(move |this, _, _, _| {
                            let _ = this.tx.send(Command::Pause(id, pause));
                        })),
                    )
                    .child(
                        tool(
                            ("remove", id),
                            IconName::Close,
                            tr!(
                                "Убрать из очереди, сохранив файлы",
                                "Remove from queue and keep files"
                            ),
                        )
                        .on_click(cx.listener(move |this, _, _, _| {
                            let _ = this.tx.send(Command::Remove(id));
                        })),
                    ),
            )
    }
}

impl Render for Desktop {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let expanded = transition(
            "sidebar-expansion",
            if self.collapsed { 0.0_f32 } else { 1.0 },
            Transition::new(std::time::Duration::from_millis(270))
                .easing(cx.theme().motion_tokens().easing_move.clone()),
            window,
            cx,
        )
        .clamp(0., 1.);
        let labels = ((expanded - 0.74) / 0.26).clamp(0., 1.);
        let compact = expanded < 0.5;
        let inset = px(12.5 - 0.5 * expanded);
        let state = self.state.borrow().clone();
        #[cfg(target_os = "macos")]
        if let Some(video) = &self.video {
            if state
                .extensions
                .packages
                .iter()
                .any(|p| p.running && p.id == video.package)
            {
                return div()
                    .size_full()
                    .bg(rgb(0x101114))
                    .text_color(rgb(0xffffff))
                    .child(
                        line()
                            .h(px(60.))
                            .pl(px(90.))
                            .pr_4()
                            .w_full()
                            .child(
                                Button::new("back-video")
                                    .label(tr!("‹ Назад", "‹ Back"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.video = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .child(video.title.clone()),
                            ),
                    );
            }
            self.video = None;
        }
        let slots = &state.extensions.sidebar;
        if self.slot.as_ref().is_some_and(|s| !slots.contains(s)) {
            self.slot = None;
            self.section_panel = None;
            self.cards.clear();
            self.filter = 0;
        }
        let search = || {
            div()
                .bg(rgba(0xffffff99))
                .rounded_full()
                .px_2()
                .h(px(30.))
                .flex()
                .items_center()
                .border_1()
                .border_color(rgba(0x24375418))
                .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                    if this.search.read(cx).focus_handle(cx).is_focused(window) {
                        window.blur(cx);
                    }
                }))
                .child(
                    Input::new(&self.search)
                        .small()
                        .appearance(false)
                        .flex_1()
                        .min_w_0()
                        .prefix(icon(IconName::Search, MUTED))
                        .cleanable(true),
                )
        };
        let sidebar = div()
            .w(px(88. + 98. * expanded))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .px(px(23. - 11. * expanded))
            .pb_4()
            .gap_1()
            .child(drag().h(px(39.)))
            .when(expanded > 0., |d| {
                d.child(
                    div()
                        .flex_none()
                        .h(px(68. * expanded))
                        .overflow_hidden()
                        .opacity(labels)
                        .when(!compact, |d| d.child(div().w(px(162.)).child(search())))
                        .child(
                            div()
                                .mt_3()
                                .px_3()
                                .whitespace_nowrap()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(MUTED))
                                .child("Z-Torrent"),
                        ),
                )
            })
            .children(filters().into_iter().enumerate().map(|(i, label)| {
                let count = state.counts.get(i).copied();
                let selected = !self.preferences && self.slot.is_none() && self.filter == i;
                line()
                    .id(("filter", i))
                    .when(self.collapsed, |d| {
                        d.tooltip(move |window, cx| {
                            Tooltip::new(
                                count.map_or_else(
                                    || label.to_string(),
                                    |n| format!("{label} · {n}"),
                                ),
                            )
                            .build(window, cx)
                        })
                    })
                    .px(inset)
                    .h(px(40. - 6. * expanded))
                    .overflow_hidden()
                    .gap_2()
                    .rounded_lg()
                    .cursor_pointer()
                    .when(selected, |d| {
                        d.bg(rgba((self.prefs.accent << 8) | 0x32))
                            .hover(|d| d.bg(rgba((self.prefs.accent << 8) | 0x4a)))
                    })
                    .when(!selected, |d| d.hover(|d| d.bg(rgba(0x18233821))))
                    .when(i == 4, |d| {
                        d.child(div().flex().items_end().w(px(17.)).gap(px(2.)).children(
                            [6., 11., 16.].map(|h| {
                                div()
                                    .w(px(4.))
                                    .h(px(h))
                                    .rounded_sm()
                                    .bg(rgb(self.prefs.accent))
                            }),
                        ))
                    })
                    .when(i < 4, |d| {
                        d.child(icon(
                            [
                                IconName::Inbox,
                                IconName::ArrowDown,
                                IconName::ArrowUp,
                                IconName::Pause,
                            ][i]
                                .clone(),
                            self.prefs.accent,
                        ))
                    })
                    .when(labels > 0., |d| {
                        d.child(
                            line()
                                .flex_1()
                                .min_w_0()
                                .gap_1()
                                .opacity(labels)
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .flex_1()
                                        .whitespace_nowrap()
                                        .child(label),
                                )
                                .child(
                                    div()
                                        .text_color(rgb(MUTED))
                                        .opacity(labels * labels)
                                        .child(count.map(|n| n.to_string()).unwrap_or_default()),
                                ),
                        )
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.slot = None;
                        this.cards.clear();
                        this.section_panel = None;
                        this.preferences = false;
                        this.filter = i;
                        cx.notify()
                    }))
            }))
            .child(
                div()
                    .id("extension-slots")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(slots.iter().cloned().enumerate().map(|(i, slot)| {
                        let selected = !self.preferences && self.slot.as_ref() == Some(&slot);
                        let title = slot.title().to_string();
                        let hint = title.clone();
                        line()
                            .id(("section", i))
                            .px(inset)
                            .h(px(40. - 6. * expanded))
                            .gap_2()
                            .rounded_lg()
                            .cursor_pointer()
                            .tooltip(move |w, c| Tooltip::new(hint.clone()).build(w, c))
                            .when(selected, |d| d.bg(rgba((self.prefs.accent << 8) | 0x32)))
                            .hover(|d| d.bg(rgba(0x18233821)))
                            .child(
                                Icon::new(slot.glyph())
                                    .with_size(px(17.))
                                    .text_color(rgb(self.prefs.accent)),
                            )
                            .when(labels > 0., |d| {
                                d.child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .opacity(labels)
                                        .child(title),
                                )
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_section(slot.clone(), 0, cx)
                            }))
                    })),
            )
            .child(
                line()
                    .id("preferences")
                    .px(inset)
                    .h(px(40. - 8. * expanded))
                    .overflow_hidden()
                    .rounded_lg()
                    .gap_2()
                    .cursor_pointer()
                    .when(self.preferences, |d| {
                        d.bg(rgba((self.prefs.accent << 8) | 0x32))
                    })
                    .hover(|d| d.bg(rgba(0x18233821)))
                    .tooltip(|w, c| Tooltip::new(tr!("Настройки", "Settings")).build(w, c))
                    .child(icon(IconName::Settings, self.prefs.accent))
                    .when(labels > 0., |d| {
                        d.child(
                            div()
                                .opacity(labels)
                                .whitespace_nowrap()
                                .child(tr!("Настройки", "Settings")),
                        )
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.preferences = !this.preferences;
                        if this.preferences {
                            this.startup = system::startup();
                        }
                        cx.notify()
                    })),
            )
            .child(
                line()
                    .id("folder")
                    .when(self.collapsed, |d| {
                        d.tooltip(|window, cx| {
                            Tooltip::new(tr!("Папка загрузок", "Download folder")).build(window, cx)
                        })
                    })
                    .px(inset)
                    .h(px(40. - 8. * expanded))
                    .overflow_hidden()
                    .rounded_lg()
                    .gap_2()
                    .cursor_pointer()
                    .hover(|d| d.bg(rgba(0x18233821)))
                    .child(icon(IconName::Folder, self.prefs.accent))
                    .when(labels > 0., |d| {
                        d.child(
                            div()
                                .opacity(labels)
                                .whitespace_nowrap()
                                .child(tr!("Папка загрузок", "Download folder")),
                        )
                    })
                    .on_click(
                        cx.listener(|this, _, _, cx| cx.open_with_system(&this.prefs.downloads)),
                    ),
            );
        #[cfg(target_os = "macos")]
        if self.audio.as_ref().is_some_and(|a| {
            !state
                .extensions
                .packages
                .iter()
                .any(|p| p.running && p.id == a.package)
        }) {
            self.audio = None;
        }
        let wrap = |frame: Div| {
            #[cfg(target_os = "macos")]
            if let Some(a) = &self.audio {
                return div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(frame.h_auto().min_h_0().flex_1())
                    .child(a.bar(cx));
            }
            frame
        };
        let frame = div()
            .size_full()
            .flex()
            .p_2()
            .pl_0()
            .text_size(px(12.))
            .text_color(rgb(0x202530))
            .bg(if cfg!(target_os = "macos") {
                rgba(0xf6f6f719)
            } else {
                rgba(0xf6f6f7ee)
            })
            .child(sidebar);
        if self.preferences {
            return wrap(frame.child(self.preferences_view(cx)));
        }
        if let Some(slot) = &self.slot {
            return wrap(frame.child(self.section_view(slot, window, cx)));
        }
        if self.filter == 4 {
            return wrap(frame.child(statistics::view(&state, self.prefs.accent)));
        }
        let rows = &state.rows;
        let query = self.search.read(cx).value().trim().to_lowercase();
        let mut indices = Vec::with_capacity(rows.len());
        let (mut down, mut up) = (0, 0);
        let mut fixed_height = true;
        for (index, (_, s, _)) in rows.iter().enumerate() {
            if self.filter != 0 && category(s) != self.filter {
                continue;
            }
            if !query.is_empty() && !s.name.to_lowercase().contains(&query) {
                continue;
            }
            indices.push(index);
            down += s.download_bps;
            up += s.upload_bps;
            fixed_height &= s.error.is_none();
        }
        let empty = indices.is_empty();
        let inspector = state.inspector.as_ref().and_then(|(id, info, activity)| {
            let index = indices.iter().find(|&&i| rows[i].0 == *id)?;
            Some(self.inspector(*id, &rows[*index].1, info, activity, cx))
        });
        let header = line()
            .h(px(60.))
            .flex_none()
            .child(
                tool(
                    "sidebar",
                    if self.collapsed {
                        IconName::PanelLeftOpen
                    } else {
                        IconName::PanelLeftClose
                    },
                    if self.collapsed {
                        tr!("Развернуть меню", "Expand menu")
                    } else {
                        tr!("Свернуть меню", "Collapse menu")
                    },
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.collapsed = !this.collapsed;
                    cx.notify();
                })),
            )
            .child(
                drag()
                    .flex_1()
                    .h_full()
                    .flex()
                    .items_center()
                    .text_size(px(19.))
                    .font_weight(FontWeight::BOLD)
                    .child(filters()[self.filter]),
            )
            .when(compact, |d| {
                d.child(
                    div()
                        .w(px(170.))
                        .opacity(1. - expanded * 2.)
                        .child(search()),
                )
            })
            .child(
                Button::new("magnet")
                    .ghost()
                    .icon(IconName::Copy)
                    .when(!compact, |b| {
                        b.label(tr!("Magnet из буфера", "Paste magnet"))
                    })
                    .opacity((expanded * 2. - 1.).abs())
                    .tooltip(tr!(
                        "Добавить magnet-ссылку из буфера обмена",
                        "Add magnet link from clipboard"
                    ))
                    .on_click(cx.listener(|this, _, _, cx| this.paste(cx))),
            )
            .child(
                Button::new("add")
                    .primary()
                    .rounded(px(16.))
                    .icon(IconName::Plus)
                    .label(tr!("Добавить", "Add"))
                    .tooltip(tr!("Выбрать файлы .torrent", "Select .torrent files"))
                    .on_click(cx.listener(|this, _, _, cx| this.pick(cx))),
            );
        let queue = if fixed_height && indices.len() > 8 {
            let snapshot = rows.clone();
            uniform_list(
                "virtual-queue",
                indices.len(),
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    range
                        .map(|index| {
                            let (id, s, n) = &snapshot[indices[index]];
                            this.row(*id, s, *n, cx)
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .w_full()
            .flex_1()
            .min_h_0()
            .into_any_element()
        } else {
            div()
                .id("queue")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .when(empty, |d| {
                    d.child(
                        div()
                            .size_full()
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(px(17.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(if !query.is_empty() {
                                        tr!("Ничего не найдено", "No matches")
                                    } else if rows.is_empty() {
                                        tr!("Нет загрузок", "No downloads")
                                    } else {
                                        tr!("Здесь пока пусто", "Nothing here yet")
                                    }),
                            )
                            .child(div().text_color(rgb(MUTED)).child(if query.is_empty() {
                                tr!(
                                    "Выберите .torrent или добавьте magnet-ссылку из буфера.",
                                    "Choose a .torrent file or paste a magnet link."
                                )
                            } else {
                                tr!(
                                    "Измените запрос или выберите другую категорию.",
                                    "Change your search or select another category."
                                )
                            })),
                    )
                })
                .children(indices.into_iter().map(|index| {
                    let (id, s, n) = &rows[index];
                    self.row(*id, s, *n, cx)
                }))
                .into_any_element()
        };
        let footer = line()
            .h_10()
            .flex_none()
            .text_color(rgb(MUTED))
            .border_t_1()
            .border_color(rgba(0x26395416))
            .child(if state.port == 0 {
                tr!("Запуск…", "Starting…").into()
            } else {
                tf!(
                    "Порт {} · {}   ·   Узлы DHT: {}",
                    "Port {} · {}   ·   DHT nodes: {}",
                    state.port,
                    if self.active_utp {
                        tr!("TCP и µTP", "TCP and µTP")
                    } else {
                        "TCP"
                    },
                    state.nodes
                )
            })
            .child(div().flex_1())
            .when(!query.is_empty() || self.filter != 0, |d| {
                d.child(tr!("В списке", "In view"))
            })
            .child(icon(IconName::ArrowDown, self.prefs.accent))
            .child(tf!("{}/с", "{}/s", bytes(down)))
            .child(icon(IconName::ArrowUp, self.prefs.accent))
            .child(tf!("{}/с", "{}/s", bytes(up)));
        #[cfg(not(target_os = "macos"))]
        let update_notice = matches!(
            self.package_update,
            package_update::State::Offer(_) | package_update::State::Downloading
        )
        .then(|| line().child(self.update_control(cx)));
        #[cfg(target_os = "macos")]
        let update_notice: Option<Div> = None;
        let pane = div()
            .min_w_0()
            .flex_1()
            .h_full()
            .flex()
            .flex_col()
            .px_5()
            .rounded(px(16.))
            .bg(rgb(0xffffff))
            .shadow_sm()
            .child(header)
            .children(update_notice)
            .children(
                self.message
                    .clone()
                    .or_else(|| state.error.clone())
                    .map(|e| {
                        line()
                            .child(div().flex_1().text_color(rgb(0xb22d29)).child(e))
                            .child(
                                tool("close", IconName::Close, tr!("Закрыть", "Close")).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.message = None;
                                        let _ = this.tx.send(Command::Clear);
                                        cx.notify()
                                    }),
                                ),
                            )
                    }),
            )
            .when(state.pending > 0, |d| {
                d.child(tf!(
                    "Получение метаданных…  {}",
                    "Fetching metadata…  {}",
                    state.pending
                ))
            })
            .child(queue)
            .children(inspector)
            .child(footer);
        wrap(frame.child(pane))
    }
}
actions!(desktop, [Quit, OpenSettings]);
fn main() {
    apply_language(Language::System);
    #[cfg(windows)]
    windows_startup::init();
    #[cfg(not(target_os = "macos"))]
    velopack::VelopackApp::build()
        .set_auto_apply_on_startup(false)
        .run();
    let root = dirs::data_local_dir().unwrap().join("z-torrent");
    let (prefs, feedback) = match Settings::load(&root) {
        Ok(p) => (p, None),
        Err(e) => (
            Settings::default(),
            Some(tf!(
                "Не удалось прочитать настройки: {e}",
                "Could not read settings: {e}"
            )),
        ),
    };
    apply_language(prefs.language);
    let (tx, rx) = mpsc::unbounded_channel();
    #[cfg(any(target_os = "linux", windows))]
    if system::forward(tx.clone()).unwrap_or_else(|e| {
        eprintln!("{e}");
        false
    }) {
        return;
    }
    let (updates, state) = watch::channel(Snapshot::default());
    let initial = prefs.clone();
    let data = root.clone();
    let mut worker = Some(std::thread::spawn(move || {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        if let Err(e) = runtime.block_on(engine::run(initial, data, rx, updates.clone())) {
            updates.send_modify(|s| s.error = Some(e.to_string()));
        }
    }));
    let app = gpui_kit::application().with_assets(icons::AppAssets);
    let incoming = tx.clone();
    app.on_open_urls(move |urls| {
        for url in urls {
            if let Some(cmd) = system::source(&url) {
                let _ = incoming.send(cmd);
            }
        }
    });
    for arg in std::env::args().skip(1) {
        if let Some(cmd) = system::source(&arg) {
            let _ = tx.send(cmd);
        }
    }
    app.run(move |cx| {
        gpui_kit::init(cx);
        #[cfg(target_os = "macos")]
        updates::available();
        Theme::change(ThemeMode::Light, None, cx);
        // Kit paints its Root over the native visual effect view.
        let tokens = &mut Theme::global_mut(cx).tokens;
        tokens.background = transparent_black().into();
        preferences::accent(prefs.accent, cx);
        cx.bind_keys([
            KeyBinding::new("cmd-,", OpenSettings, None),
            KeyBinding::new("ctrl-,", OpenSettings, None),
            KeyBinding::new("cmd-q", Quit, None),
            KeyBinding::new("ctrl-q", Quit, None),
        ]);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let stop = tx.clone();
        cx.on_app_quit(move |_| {
            let _ = stop.send(Command::Quit);
            if let Some(thread) = worker.take() {
                let _ = thread.join();
            }
            async {}
        })
        .detach();
        let bounds = Bounds::centered(None, size(px(940.), px(640.)), cx);
        let opening = gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(810.), px(420.))),
                window_background: if cfg!(target_os = "macos") {
                    WindowBackgroundAppearance::Transparent
                } else {
                    WindowBackgroundAppearance::Blurred
                },
                titlebar: Some(TitlebarOptions {
                    title: Some("Z-Torrent".into()),
                    appears_transparent: cfg!(target_os = "macos"),
                    traffic_light_position: Some(point(px(20.), px(23.))),
                }),
                ..Default::default()
            },
            cx,
            move |_window, cx| {
                #[cfg(target_os = "macos")]
                if backdrop::install(_window).is_none() {
                    _window.set_background_appearance(WindowBackgroundAppearance::Opaque);
                }
                cx.new(|cx| {
                    let view = cx.weak_entity();
                    App::on_action(cx, move |_: &OpenSettings, cx| {
                        let _ = view.update(cx, |this: &mut Desktop, cx| {
                            this.preferences = true;
                            this.startup = system::startup();
                            cx.notify();
                        });
                    });
                    let port_input = cx.new(|cx| {
                        InputState::new(_window, cx)
                            .default_value(prefs.port.to_string())
                            .validate(|v, _| v.len() <= 5 && v.bytes().all(|b| b.is_ascii_digit()))
                    });
                    let search = cx
                        .new(|cx| InputState::new(_window, cx).placeholder(tr!("Поиск", "Search")));
                    cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
                        if matches!(event, InputEvent::Change) {
                            cx.notify();
                        }
                    })
                    .detach();
                    let mut changes = state.clone();
                    cx.spawn(async move |view, cx| {
                        let watched =
                            |s: &Snapshot| (s.counts, s.network, s.port, s.extensions.clone());
                        let mut counts = watched(&changes.borrow());
                        while changes.changed().await.is_ok() {
                            let next = watched(&changes.borrow_and_update());
                            if view
                                .update(cx, |this, cx| {
                                    if !this.preferences || counts != next {
                                        cx.notify()
                                    }
                                    counts = next;
                                })
                                .is_err()
                            {
                                break;
                            }
                        }
                    })
                    .detach();
                    Desktop {
                        #[cfg(not(target_os = "macos"))]
                        package_update: package_update::State::start(cx),
                        tx,
                        state,
                        active_utp: prefs.utp,
                        port_input,
                        slot: None,
                        section_panel: None,
                        cards: vec![],
                        library_page: (0, false),
                        library_scroll: ScrollHandle::new(),
                        #[cfg(target_os = "macos")]
                        video: None,
                        #[cfg(target_os = "macos")]
                        audio: None,
                        #[cfg(target_os = "macos")]
                        audio_timer: false,
                        extension_busy: false,
                        extension_loading: None,
                        extension_details: None,
                        cleaner: None,
                        extension_tracks: Vec::new(),
                        extension_page: (0, false),
                        extension_view: None,
                        extension_port: None,
                        prefs,
                        root,
                        tab: 0,
                        preferences: false,
                        startup: false,
                        feedback,
                        filter: 0,
                        collapsed: false,
                        search,
                        message: None,
                    }
                })
            },
        );
        #[cfg(not(windows))]
        opening.detach_and_log_err(cx);
        #[cfg(windows)]
        cx.spawn(async move |cx| match opening.await {
            Ok(_) => windows_startup::log("Window opened"),
            Err(error) => {
                windows_startup::failure(&tf!(
                    "Не удалось открыть окно Z-Torrent.\n{error:#}",
                    "Could not open the Z-Torrent window.\n{error:#}"
                ));
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.activate(true)
    });
}
