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
use library::SlotDisplay;
#[cfg(not(target_os = "macos"))]
mod package_update;
#[cfg(target_os = "macos")]
mod player;
use ztorrent_app_core::ports;
mod preferences;
mod publisher;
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
fn filters() -> [&'static str; 6] {
    [
        tr!("Все торренты", "All torrents"),
        tr!("Загрузки", "Downloads"),
        tr!("Раздачи", "Seeding"),
        tr!("На паузе", "Paused"),
        tr!("Статистика", "Statistics"),
        tr!("Поиск DHT", "DHT search"),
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
    publisher: Option<publisher::Editor>,
    search: Entity<InputState>,
    message: Option<String>,
}

fn bytes(n: u64) -> String {
    ztorrent_app_core::diagnostics::bytes(n, russian())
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
mod queue;
mod shell;
mod sidebar;
actions!(desktop, [Quit, OpenSettings]);
fn main() {
    #[cfg(target_os = "macos")]
    system::raise_file_limit();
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
                    cx.subscribe(&search, |this, input, event: &InputEvent, cx| {
                        if matches!(event, InputEvent::Change) {
                            let query = input.read(cx).value().trim().to_lowercase();
                            let _ = this
                                .tx
                                .send(Command::SearchCatalog(query, this.filter == 5));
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
                        publisher: None,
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
