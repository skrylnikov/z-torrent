use super::*;
use engine::{ExtensionAction as Action, ExtensionEntry};
use gpui_kit::component::{spinner::Spinner, switch::Switch};
use settings::{COLORS, RATES};
use std::time::Duration;

fn card() -> Div {
    div()
        .flex()
        .flex_col()
        .flex_none()
        .my_1()
        .px_3()
        .py_1()
        .rounded_lg()
        .bg(rgb(0xf6f8fa))
}

fn card_heading(title: String, subtitle: &str, active: bool, loading: bool, accent: u32) -> Div {
    let key = SharedString::from(format!("ext-{title}-{subtitle}-{loading}"));
    let status = line()
        .gap_1()
        .when(loading, |d| {
            d.child(Spinner::new().small().color(rgb(accent).into()))
        })
        .when(active && !loading, |d| {
            d.child(div().size(px(6.)).rounded_full().bg(rgb(0x219465)))
        })
        .child(
            note(if loading {
                tr!("Подождите…", "Working…").into()
            } else {
                subtitle.to_owned()
            })
            .truncate(),
        )
        .with_animation(
            key,
            Animation::new(Duration::from_millis(200)).with_easing(ease_in_out),
            |d, t| d.opacity(0.35 + 0.65 * t),
        );
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .child(status)
}

pub fn accent(color: u32, cx: &mut App) {
    let tokens = &mut Theme::global_mut(cx).tokens;
    let base: Hsla = rgb(color).into();
    tokens.button_primary.background = base.into();
    tokens.button_primary_hover.background = Hsla {
        l: base.l * 0.9,
        ..base
    }
    .into();
    tokens.button_primary_active.background = Hsla {
        l: base.l * 0.8,
        ..base
    }
    .into();
}

fn section(label: &'static str) -> Div {
    div()
        .pt_4()
        .pb_1()
        .text_size(px(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(label)
}
fn setting(label: &'static str) -> Div {
    line()
        .min_h(px(39.))
        .border_b_1()
        .border_color(rgba(0x26395414))
        .child(div().flex_1().child(label))
}
fn note(label: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(12.))
        .text_color(rgb(MUTED))
        .child(label.into())
}
fn rate(value: u32) -> String {
    match value {
        0 => tr!("Без лимита", "Unlimited").into(),
        n if n >= 1024 => tf!("{} МиБ/с", "{} MiB/s", n / 1024),
        n => tf!("{n} КиБ/с", "{n} KiB/s"),
    }
}

impl Desktop {
    fn save_prefs(&mut self, next: Settings, cx: &mut Context<Self>) {
        match next.save(&self.root) {
            Ok(()) => {
                if self.prefs.accent != next.accent {
                    accent(next.accent, cx)
                }
                self.feedback = None;
                if self.prefs.download != next.download
                    || self.prefs.upload != next.upload
                    || self.prefs.downloads != next.downloads
                {
                    if self.tx.send(Command::Configure(next.clone())).is_err() {
                        self.feedback = Some(
                            tr!(
                                "Движок остановлен. Перезапустите приложение.",
                                "Engine stopped. Restart the app."
                            )
                            .into(),
                        );
                    }
                }
                self.prefs = next;
            }
            Err(e) => self.feedback = Some(tf!("Не удалось сохранить: {e}", "Could not save: {e}")),
        }
        cx.notify();
    }
    fn choose_dir(&mut self, cx: &mut Context<Self>) {
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            directories: true,
            files: false,
            multiple: false,
            prompt: Some(tr!("Выбрать папку", "Choose folder").into()),
        });
        cx.spawn(async move |view, cx| {
            let result = prompt.await;
            let _ = view.update(cx, |this, cx| {
                let path = match result {
                    Ok(Ok(Some(mut paths))) => paths.pop(),
                    Ok(Ok(None)) => None,
                    _ => {
                        this.feedback = Some(
                            tr!(
                                "Не удалось открыть выбор папки",
                                "Could not open folder picker"
                            )
                            .into(),
                        );
                        cx.notify();
                        None
                    }
                };
                if let Some(path) = path {
                    let mut next = this.prefs.clone();
                    match next.choose(&path, &this.root) {
                        Ok(()) => this.save_prefs(next, cx),
                        Err(e) => {
                            this.feedback = Some(e.to_string());
                            cx.notify();
                        }
                    }
                }
            });
        })
        .detach()
    }
    fn toggle(
        &self,
        label: &'static str,
        checked: bool,
        set: fn(&mut Settings, bool),
        cx: &Context<Self>,
    ) -> Div {
        setting(label).child(
            Switch::new(label)
                .small()
                .color(rgb(self.prefs.accent))
                .accessibility_label(label)
                .checked(checked)
                .on_change(cx.listener(move |this, checked: &bool, _, cx| {
                    let mut next = this.prefs.clone();
                    set(&mut next, *checked);
                    this.save_prefs(next, cx)
                })),
        )
    }
    fn limit(&self, upload: bool, cx: &Context<Self>) -> Div {
        let value = if upload {
            self.prefs.upload
        } else {
            self.prefs.download
        };
        let index = RATES.iter().position(|v| *v == value).unwrap_or(0);
        let step = |delta: isize| {
            let id = if upload { "up" } else { "down" };
            let target = (index as isize + delta).rem_euclid(RATES.len() as isize) as usize;
            Button::new((id, usize::from(delta > 0)))
                .small()
                .label(if delta > 0 { "+" } else { "−" })
                .tooltip(rate(RATES[target]))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let mut next = this.prefs.clone();
                    if upload {
                        next.upload = RATES[target]
                    } else {
                        next.download = RATES[target]
                    }
                    this.save_prefs(next, cx)
                }))
        };
        setting(if upload {
            tr!("Отдача", "Upload")
        } else {
            tr!("Загрузка", "Download")
        })
        .child(step(-1))
        .child(div().w(px(100.)).text_center().child(rate(value)))
        .child(step(1))
    }

    fn register(&mut self, magnet: bool, cx: &mut Context<Self>) {
        let (tx, mut rx) = mpsc::unbounded_channel();
        self.feedback =
            Some(tr!("Ожидание ответа системы…", "Waiting for system response…").into());
        system::associate(magnet, move |result| {
            let _ = tx.send(result);
        });
        cx.spawn(async move |view, cx| {
            if let Some(answer) = rx.recv().await {
                let _ = view.update(cx, |this, cx| {
                    this.feedback = Some(match answer {
                        #[cfg(windows)]
                        Ok(()) => tr!(
                            "Выберите Z-Torrent в настройках Windows",
                            "Select Z-Torrent in Windows settings"
                        )
                        .into(),
                        #[cfg(not(windows))]
                        Ok(()) => tf!(
                            "Z-Torrent назначен для {}",
                            "Z-Torrent is the default for {}",
                            if magnet {
                                tr!("magnet-ссылок", "magnet links")
                            } else {
                                tr!("файлов .torrent", ".torrent files")
                            }
                        ),
                        Err(e) => e,
                    });
                    cx.notify()
                });
            }
        })
        .detach();
        cx.notify()
    }

    pub fn preferences_view(&self, cx: &Context<Self>) -> Div {
        let p = &self.prefs;
        let snapshot = self.state.borrow();
        let net = snapshot.network;
        let port = snapshot.port;
        drop(snapshot);
        use ports::Probe;
        let tcp_check = match net.check.probe {
            Probe::Idle => tr!("Проверить TCP извне", "Test external TCP"),
            Probe::Checking => tr!("Проверяем…", "Testing…"),
            _ => tr!("Повторить проверку TCP", "Retest TCP"),
        };
        let save_port = Button::new("save-port")
            .small()
            .label(tr!("Сохранить", "Save"))
            .on_click(cx.listener(|this, _, _, cx| {
                let Ok(port @ 1024..=65535) = this.port_input.read(cx).value().parse::<u16>()
                else {
                    this.feedback = Some(
                        tr!(
                            "Введите порт от 1024 до 65535",
                            "Enter a port between 1024 and 65535"
                        )
                        .into(),
                    );
                    cx.notify();
                    return;
                };
                let mut next = this.prefs.clone();
                next.port = port;
                this.save_prefs(next, cx)
            }));
        let probe = Button::new("check-port")
            .small()
            .label(tcp_check)
            .on_click(cx.listener(|this, _, _, _| {
                let _ = this.tx.send(Command::CheckPort);
            }));
        let association = |label: &'static str, magnet: bool| {
            setting(label).child(
                Button::new(label)
                    .small()
                    .label(tr!("Назначить по умолчанию", "Set as default"))
                    .on_click(cx.listener(move |this, _, _, cx| this.register(magnet, cx))),
            )
        };
        let colors = COLORS.into_iter().enumerate().map(|(i, color)| {
            line()
                .id(("accent", i))
                .size(px(24.))
                .justify_center()
                .rounded_full()
                .bg(rgb(color))
                .cursor_pointer()
                .hover(|d| d.opacity(0.78))
                .when(color == p.accent, |d| {
                    d.child(icon(IconName::Check, 0xffffff))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    let mut next = this.prefs.clone();
                    next.accent = color;
                    this.save_prefs(next, cx)
                }))
        });
        let languages = [
            (Language::System, tr!("Системный", "System")),
            (Language::Ru, "Русский"),
            (Language::En, "English"),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (language, label))| {
            Button::new(("language", i))
                .small()
                .label(label)
                .when(p.language == language, |button| button.primary())
                .on_click(cx.listener(move |this, _, window, cx| {
                    let mut next = this.prefs.clone();
                    next.language = language;
                    this.save_prefs(next, cx);
                    if this.prefs.language == language {
                        apply_language(language);
                        this.search.update(cx, |input, cx| {
                            input.set_placeholder(tr!("Поиск", "Search"), window, cx)
                        });
                        this.message = None;
                        cx.notify();
                    }
                }))
        });
        let content = div()
            .id("options")
            .min_h_0()
            .flex_1()
            .overflow_y_scroll()
            .text_size(px(13.))
            .pb_5()
            .child(setting(tr!("Язык", "Language")).children(languages))
            .child(setting(tr!("Акцентный цвет", "Accent color")).children(colors))
            .child(self.extension_panel(cx))
            .child(section(tr!("Новые загрузки", "New downloads")))
            .child(
                line()
                    .h_10()
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .child(p.downloads.display().to_string()),
                    )
                    .child(
                        Button::new("pick-dir")
                            .small()
                            .label(tr!("Изменить…", "Change…"))
                            .on_click(cx.listener(|this, _, _, cx| this.choose_dir(cx))),
                    ),
            )
            .child(note(tr!("Уже добавленные торренты останутся в своих папках.", "Existing torrents will stay in their current folders.")))
            .child(section(tr!("Система", "System")))
            .child(
                setting(tr!("Запускать при входе в систему", "Launch at login")).child(
                    Switch::new("startup")
                        .small()
                        .accessibility_label(tr!("Автозапуск", "Startup"))
                        .color(rgb(p.accent))
                        .checked(self.startup)
                        .on_change(cx.listener(|this, on: &bool, _, cx| {
                            this.feedback = system::set_startup(*on).err();
                            this.startup = system::startup();
                            cx.notify()
                        })),
                ),
            )
            .child(association(tr!("Magnet-ссылки", "Magnet links"), true))
            .child(association(tr!("Файлы .torrent", ".torrent files"), false))
            .child(section(tr!("Ограничения скорости", "Speed limits")))
            .child(self.limit(false, cx))
            .child(self.limit(true, cx))
            .child(section(tr!("Сеть", "Network")))
            .child(note(
                tr!("Изменения сетевых параметров вступят в силу после перезапуска.", "Network changes take effect after restart."),
            ))
            .child(setting(tr!("Входящий порт", "Listening port")).child(div().w(px(90.)).child(Input::new(&self.port_input).small())).child(save_port))
            .child(self.toggle(tr!("Автопроброс через NAT-PMP или UPnP", "Automatic forwarding via NAT-PMP or UPnP"), p.auto_forward,|p,v|p.auto_forward=v,cx))
            .when(port!=0,|d| {
                let udp=if self.active_utp{
                    format!("UDP   ·   {}",net.status(1))
                }else{tr!("UDP   ·   µTP выключен", "UDP   ·   µTP disabled").to_string()};
                d.child(setting(tr!("Сейчас", "Now")).child(tf!("Порт {port}", "Port {port}")).child(probe))
                .when(port!=p.port,|d|d.child(note(tr!("Активный порт отличается от настройки. При занятом порте проброс отключён.", "Active port differs from settings. Forwarding is disabled when the port is busy."))))
                .child(note(format!("TCP   ·   {}",net.status(0))))
                .child(note(udp))
                .children(net.check.target(port).map(|target|setting(tr!("Внешний IPv4 при проверке", "External IPv4 during test")).child(div().font_weight(FontWeight::MEDIUM).child(target))))
                .when(net.check.different_routes,|d|d.child(note(tr!("Маршруты до ipify и Transmission различаются. Адрес проверки может быть другим.", "Routes to ipify and Transmission differ. The test address may vary."))))
                .children(net.result().map(note))
                .child(note(tr!("По кнопке ipify определяет внешний IPv4, а Transmission проверяет TCP-порт со своей стороны. При VPN адреса могут различаться.", "During the test, ipify detects your external IPv4 and Transmission checks the TCP port remotely. Addresses may differ with a VPN.")))
            })
            .child(self.toggle(tr!("Поиск пиров в DHT", "DHT peer discovery"), p.dht, |p, v| p.dht = v, cx))
            .child(self.toggle(tr!("Обмен пирами (PEX)", "Peer exchange (PEX)"), p.pex, |p, v| p.pex = v, cx))
            .child(self.toggle(
                tr!("Трекеры HTTP, HTTPS и UDP", "HTTP, HTTPS and UDP trackers"),
                p.trackers,
                |p, v| p.trackers = v,
                cx,
            ))
            .child(self.toggle(tr!("µTP в дополнение к TCP", "µTP alongside TCP"), p.utp, |p, v| p.utp = v, cx))
            .child(self.toggle(
                tr!("Загрузка с веб-сидов", "Download from web seeds"),
                p.web_seeds,
                |p, v| p.web_seeds = v,
                cx,
            ))
            .child(section(tr!("О приложении", "About")))
            .child(setting(concat!("Z-Torrent ", env!("CARGO_PKG_VERSION"))).child(
                {
                #[cfg(not(target_os="macos"))]
                let control=self.update_control(cx);
                #[cfg(target_os="macos")]
                let control=if updates::available() {
                    Button::new("check-updates").small().label(tr!("Проверить обновления", "Check for updates"))
                        .on_click(|_, _, _| updates::check()).into_any_element()
                } else {
                    note(tr!("Автообновления в этой сборке недоступны", "Automatic updates unavailable in this build")).into_any_element()
                };control}
            ));
        div()
            .min_w_0()
            .flex_1()
            .h_full()
            .flex()
            .flex_col()
            .px_5()
            .rounded(px(16.))
            .bg(rgb(0xffffff))
            .shadow_sm()
            .child(
                line()
                    .h(px(60.))
                    .flex_none()
                    .child(
                        drag()
                            .flex_1()
                            .text_size(px(19.))
                            .font_weight(FontWeight::BOLD)
                            .child(tr!("Настройки", "Settings")),
                    )
                    .when_some(self.feedback.clone(), |d, message| {
                        d.child(
                            note(message.clone())
                                .max_w(relative(0.55))
                                .truncate()
                                .id("settings-feedback")
                                .tooltip(move |w, c| Tooltip::new(message.clone()).build(w, c)),
                        )
                    })
                    .child(
                        Button::new("done")
                            .primary()
                            .small()
                            .rounded(px(16.))
                            .label(tr!("Готово", "Completed"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.preferences = false;
                                cx.notify()
                            })),
                    ),
            )
            .child(content)
    }
}

impl Desktop {
    pub(super) fn extension_action(&mut self, action: Action, cx: &mut Context<Self>) {
        if self.extension_busy {
            return;
        }
        let (reply, rx) = tokio::sync::oneshot::channel();
        let library = matches!(
            &action,
            Action::Panel {
                section: Some(_),
                ..
            }
        );
        let panel_id = match &action {
            Action::Panel { id, .. } => Some(id.clone()),
            _ => None,
        };
        let target = match &action {
            Action::InstallTorrentDashboard => "dev.ztorrent.dashboard",
            Action::InstallAutoCleaner => "dev.ztorrent.cleaner",
            Action::InstallWatchFolder => "dev.ztorrent.watch",
            Action::WatchPath { id, .. }
            | Action::WatchInbox { id, .. }
            | Action::Cleaner { id, .. } => id.as_str(),
            Action::InstallMediaPlayer => "dev.ztorrent.media",
            Action::InstallTransmission => "dev.ztorrent.transmission",
            Action::InstallDiskAnalyzer => "dev.ztorrent.disk",
            Action::InstallRatioMonitor => "dev.ztorrent.ratio",
            Action::InstallRuntime | Action::RemoveRuntime => "runtime",
            Action::Import(_) => "import",
            Action::Remove { id }
            | Action::Configure { id, .. }
            | Action::Enable { id }
            | Action::Disable { id }
            | Action::Password { id }
            | Action::Panel { id, .. } => id.as_str(),
        }
        .to_owned();
        let close = matches!(action, Action::Cleaner { .. } | Action::Disable { .. });
        let removed = match &action {
            Action::Remove { id } => Some(id.clone()),
            _ => None,
        };
        if self.tx.send(Command::Extension(action, reply)).is_err() {
            self.feedback = Some(tr!("Движок остановлен", "Engine stopped").into());
            cx.notify();
            return;
        }
        self.extension_busy = true;
        self.feedback = library.then(|| tr!("Подождите…", "Working…").into());
        let delay = cx.background_executor().timer(Duration::from_millis(160));
        cx.notify();
        cx.spawn(async move |view, cx| {
            let mut rx = rx;
            let result = tokio::select! {
                result=&mut rx=>result,
                _=delay=>{
                    let _=view.update(cx,|this,cx|{
                        this.extension_loading=Some(target);
                        cx.notify();
                    });
                    rx.await
                }
            };
            let _ = view.update(cx, |this, cx| {
                this.extension_loading = None;
                this.extension_busy = false;
                this.feedback = match result {
                    Ok(Ok(reply)) if library => {
                        this.library_page = (reply.page, reply.more);
                        if let Some(panel) = reply.panel {
                            for t in reply.tracks {
                                if this.cards.iter().any(|c| c.url == t.url) {
                                    continue;
                                }
                                let row = &panel.rows[t.row];
                                let index = this.cards.len();
                                if t.has_cover {
                                    let (send, recv) = tokio::sync::oneshot::channel();
                                    let token = t.url.rsplit('/').next().unwrap().to_string();
                                    let _ = this.tx.send(Command::Cover(token, send));
                                    let url = t.url.clone();
                                    cx.spawn(async move |view, cx| {
                                        if let Ok(Some(bytes)) = recv.await {
                                            let _ = view.update(cx, |this, cx| {
                                                if let Some(c) = this.cards.get_mut(index)
                                                    && c.url == url
                                                {
                                                    c.cover = Some(std::sync::Arc::new(
                                                        Image::from_bytes(ImageFormat::Jpeg, bytes),
                                                    ));
                                                    #[cfg(target_os = "macos")]
                                                    if let Some(audio) = &mut this.audio {
                                                        audio.cover(c);
                                                    }
                                                    cx.notify();
                                                }
                                            });
                                        }
                                    })
                                    .detach();
                                }
                                this.cards.push(library::Card {
                                    label: row.label.clone(),
                                    detail: row.value.clone(),
                                    url: t.url,
                                    mime: t.mime,
                                    cover: None,
                                });
                            }
                            #[cfg(target_os = "macos")]
                            if let Some(audio) = this.audio.as_mut() {
                                audio.extend(&this.cards);
                            }
                            this.section_panel = Some(panel);
                        }
                        None
                    }
                    Ok(Ok(reply)) => {
                        this.extension_tracks = reply
                            .tracks
                            .into_iter()
                            .map(|t| (t.row, t.url, t.mime))
                            .collect();
                        this.extension_page = (reply.page, reply.more);
                        this.extension_view = panel_id.zip(reply.panel);
                        this.extension_port = None;
                        if close || (removed.is_some() && this.extension_details == removed) {
                            this.cleaner = None;
                            this.extension_details = None;
                        }
                        reply.password.map(|password| {
                            cx.write_to_clipboard(ClipboardItem::new_string(password));
                            tr!("Пароль скопирован", "Password copied").into()
                        })
                    }
                    Ok(Err(message)) => {
                        if library {
                            this.library_page.1 = false;
                        }
                        Some(message)
                    }
                    Err(_) => Some(tr!("Движок остановлен", "Engine stopped").into()),
                };
                cx.notify()
            });
        })
        .detach()
    }

    fn import_extension(&mut self, cx: &mut Context<Self>) {
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            directories: false,
            files: true,
            multiple: false,
            prompt: Some(tr!("Установить .zext", "Install .zext").into()),
        });
        cx.spawn(async move |view, cx| {
            let Ok(Ok(Some(mut paths))) = prompt.await else {
                return;
            };
            let Some(path) = paths.pop() else { return };
            let result = cx
                .background_executor()
                .spawn(async move {
                    if path.extension().is_none_or(|e| e != "zext")
                        || !path
                            .metadata()
                            .is_ok_and(|m| m.is_file() && m.len() <= 10 << 20)
                    {
                        return Err(tr!(
                            "Выберите .zext до 10 МиБ",
                            "Choose a .zext file up to 10 MiB"
                        )
                        .to_owned());
                    }
                    std::fs::read(path).map_err(|e| e.to_string())
                })
                .await;
            let _ = view.update(cx, |this, cx| match result {
                Ok(bytes) => this.extension_action(Action::Import(bytes), cx),
                Err(message) => {
                    this.feedback = Some(message);
                    cx.notify()
                }
            });
        })
        .detach()
    }

    fn extension_panel(&self, cx: &Context<Self>) -> Div {
        let state = self.state.borrow().extensions.clone();
        let mut panel = div()
            .flex()
            .flex_col()
            .child(section(tr!("Расширения", "Extensions")));
        if state.external {
            return panel.child(note(tr!(
                "Управляется переменными окружения",
                "Managed by environment variables"
            )));
        }
        if let Some(message) = state.error {
            return panel.child(note(message));
        }
        let runtime = state.runtime;
        let loading = self.extension_loading.as_deref();
        let mut row = setting("Extension Runtime").child(note(if runtime {
            tr!("Установлен", "Installed")
        } else {
            tr!("Не установлен", "Not installed")
        }));
        if state.packages.is_empty() {
            row = row.child(
                Button::new("runtime")
                    .loading(loading == Some("runtime"))
                    .small()
                    .label(if runtime {
                        tr!("Удалить", "Remove")
                    } else {
                        tr!("Установить", "Install")
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.extension_action(
                            if runtime {
                                Action::RemoveRuntime
                            } else {
                                Action::InstallRuntime
                            },
                            cx,
                        )
                    })),
            );
        }
        panel = panel.child(row);
        let mut packages = state.packages;
        let catalog = [
            (
                "dev.ztorrent.transmission",
                "Transmission RPC",
                "Sonarr · Radarr · Lidarr",
                (|| Action::InstallTransmission) as fn() -> Action,
            ),
            (
                "dev.ztorrent.media",
                "Media Player",
                tr!(
                    "Музыка и видео из торрентов",
                    "Play torrent audio and video"
                ),
                || Action::InstallMediaPlayer,
            ),
            (
                "dev.ztorrent.disk",
                "Disk Analyzer",
                tr!(
                    "Объём данных по типам файлов и торрентам",
                    "Storage by file type and torrent"
                ),
                || Action::InstallDiskAnalyzer,
            ),
            (
                "dev.ztorrent.ratio",
                "Ratio Monitor",
                tr!("Рейтинг отдачи и трафик", "Share ratios and traffic"),
                || Action::InstallRatioMonitor,
            ),
            (
                "dev.ztorrent.dashboard",
                "Torrent Dashboard",
                tr!(
                    "Состояние и скорость загрузок",
                    "Transfer activity and speeds"
                ),
                || Action::InstallTorrentDashboard,
            ),
            (
                "dev.ztorrent.cleaner",
                "Auto Cleaner",
                tr!(
                    "Правила очистки завершённых раздач",
                    "Completed torrent cleanup rules"
                ),
                || Action::InstallAutoCleaner,
            ),
            (
                "dev.ztorrent.watch",
                "Watch Folder",
                tr!(
                    "Автоимпорт файлов .torrent",
                    "Import .torrent files automatically"
                ),
                || Action::InstallWatchFolder,
            ),
        ];
        for (i, (id, title, description, install)) in catalog.iter().copied().enumerate() {
            if let Some(pos) = packages.iter().position(|e| e.id == id) {
                panel =
                    panel.child(self.extension_row(i, title.to_owned(), packages.remove(pos), cx));
            } else {
                panel = panel.child(
                    card().child(
                        line()
                            .h(px(52.))
                            .child(card_heading(
                                title.into(),
                                description,
                                false,
                                loading == Some(id),
                                self.prefs.accent,
                            ))
                            .child(
                                Button::new(id)
                                    .small()
                                    .primary()
                                    .w(px(106.))
                                    .label(tr!("Установить", "Install"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.extension_action(install(), cx)
                                    })),
                            ),
                    ),
                );
            }
        }
        for (i, p) in packages.into_iter().enumerate() {
            panel = panel.child(self.extension_row(catalog.len() + i, p.id.clone(), p, cx))
        }
        panel
            .child(
                line().py_2().child(
                    Button::new("import-extension")
                        .loading(loading == Some("import"))
                        .small()
                        .label(tr!("Установить из .zext…", "Install from .zext…"))
                        .on_click(cx.listener(|this, _, _, cx| this.import_extension(cx))),
                ),
            )
            .child(note(tr!(
                "Расширения видят все загрузки и пути. Runtime устанавливается автоматически.",
                "Extensions see all downloads and paths. Runtime installs automatically."
            )))
    }

    fn extension_row(&self, i: usize, title: String, p: ExtensionEntry, cx: &Context<Self>) -> Div {
        let id = p.id.clone();
        let enabled = p.enabled;
        let mut panel = card();
        let remove_id = id.clone();
        let details_id = id.clone();
        let entry = p.clone();
        panel = panel.child(
            line()
                .h(px(52.))
                .child(card_heading(
                    title,
                    match (p.running, p.automation) {
                        (false, _) => tr!("Остановлено", "Stopped"),
                        (_, Some(engine::Automation::Cleaner)) if !p.options.automatic => {
                            tr!("Предпросмотр", "Preview")
                        }
                        (_, Some(engine::Automation::Cleaner)) if p.options.rule.files => tr!(
                            "Автоочистка с удалением файлов",
                            "Automatic • deletes files"
                        ),
                        (_, Some(engine::Automation::Cleaner)) => {
                            tr!("Автоочистка без удаления файлов", "Automatic • keeps files")
                        }
                        (_, Some(engine::Automation::Watch)) if p.options.folder.is_none() => {
                            tr!("Выберите папку в настройках", "Choose folder in settings")
                        }
                        _ => tr!("Работает", "Running"),
                    },
                    p.running,
                    self.extension_loading.as_deref() == Some(&id),
                    self.prefs.accent,
                ))
                .when(!p.panel || p.automation.is_some(), |d| {
                    d.child(
                        tool(
                            ("rpc-options", i),
                            IconName::Settings,
                            tr!("Параметры расширения", "Extension settings"),
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.extension_details = (this.extension_details.as_ref()
                                    != Some(&details_id))
                                .then(|| details_id.clone());
                                this.edit_automation(&entry, window, cx);
                                cx.notify()
                            },
                        )),
                    )
                })
                .when(!enabled, |d| {
                    d.child(
                        Button::new(("uninstall", i))
                            .small()
                            .ghost()
                            .label(tr!("Удалить", "Remove"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.extension_action(
                                    Action::Remove {
                                        id: remove_id.clone(),
                                    },
                                    cx,
                                )
                            })),
                    )
                })
                .child(
                    Button::new(("extension-enable", i))
                        .w(px(106.))
                        .when(!enabled, |b| b.primary())
                        .small()
                        .label(if enabled {
                            tr!("Отключить", "Disable")
                        } else {
                            tr!("Включить", "Enable")
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.extension_action(
                                if enabled {
                                    Action::Disable { id: id.clone() }
                                } else {
                                    Action::Enable { id: id.clone() }
                                },
                                cx,
                            )
                        })),
                ),
        );
        if let Some(err) = p.error.clone() {
            panel = panel.child(note(err))
        }
        let id = p.id.clone();
        if p.running
            && p.panel
            && !self
                .state
                .borrow()
                .extensions
                .sidebar
                .iter()
                .any(|s| s.package == id)
        {
            let key = id.clone();
            let current = self.extension_view.as_ref().filter(|(k, _)| k == &id);
            panel = panel.child(
                Button::new(("show-panel", i))
                    .small()
                    .label(if current.is_some() {
                        tr!("Обновить панель", "Refresh panel")
                    } else {
                        tr!("Открыть панель", "Open panel")
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.extension_action(
                            Action::Panel {
                                section: None,
                                kind: engine::Kind::All,
                                id: key.clone(),
                                page: 0,
                                language: tr!("ru", "en").into(),
                            },
                            cx,
                        )
                    })),
            );
            if let Some((_, view)) = current {
                panel = panel.child(div().mt_2().truncate().child(view.title.clone()));
                let (page, more) = self.extension_page;
                if page > 0 || more {
                    let mut nav = line().min_h(px(32.)).child(note(format!("{}", page + 1)));
                    for (label, target) in [
                        (tr!("Назад", "Previous"), page.checked_sub(1)),
                        (tr!("Далее", "Next"), more.then(|| page + 1)),
                    ] {
                        if let Some(target) = target {
                            let key = id.clone();
                            nav = nav.child(
                                Button::new(("playlist-page", target))
                                    .small()
                                    .label(label)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.extension_action(
                                            Action::Panel {
                                                section: None,
                                                kind: engine::Kind::All,
                                                id: key.clone(),
                                                language: tr!("ru", "en").into(),
                                                page: target,
                                            },
                                            cx,
                                        )
                                    })),
                            );
                        }
                    }
                    panel = panel.child(nav);
                }
                for (n, row) in view.rows.iter().enumerate() {
                    let mut line_view = line()
                        .min_h(px(30.))
                        .child(div().flex_1().min_w_0().truncate().child(row.label.clone()))
                        .child(
                            div()
                                .max_w(relative(0.5))
                                .truncate()
                                .child(row.value.clone()),
                        );
                    if let Some(start) = self.extension_tracks.iter().position(|(r, _, _)| *r == n)
                    {
                        let (_, url, _mime) = self.extension_tracks[start].clone();
                        #[cfg(target_os = "macos")]
                        let (package, title) = (id.clone(), row.label.clone());
                        line_view = line_view.child(
                            Button::new(("play-track", n))
                                .small()
                                .label(tr!("Слушать / смотреть", "Play"))
                                .on_click(cx.listener(move |_this, _, _window, cx| {
                                    #[cfg(target_os = "macos")]
                                    {
                                        _this.start_video(
                                            package.clone(),
                                            title.clone(),
                                            &url,
                                            _mime == "video/x-msvideo",
                                            _window,
                                            cx,
                                        );
                                    }
                                    #[cfg(not(target_os = "macos"))]
                                    cx.open_url(&url);
                                })),
                        );
                    }
                    panel = panel.child(line_view);
                    if let Some(percent) = row.progress {
                        panel = panel.child(
                            div().h(px(3.)).w_full().bg(rgb(0xdce3ec)).child(
                                div()
                                    .h_full()
                                    .bg(rgb(0x0876e2))
                                    .w(relative(percent as f32 / 100.)),
                            ),
                        );
                    }
                }
            }
        }
        if p.automation.is_some() && self.extension_details.as_ref() == Some(&p.id) {
            panel = panel.child(self.automation_options(&p, cx));
        }
        if !p.panel && self.extension_details.as_ref() == Some(&p.id) {
            let port = p.port;
            let mut endpoint = line()
                .min_h(px(35.))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .child(note(format!("127.0.0.1:{port}{} · ztorrent", p.route))),
                )
                .child(
                    Button::new(("password", i))
                        .small()
                        .label(tr!("Скопировать пароль", "Copy password"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.extension_action(Action::Password { id: id.clone() }, cx)
                        })),
                );
            if enabled {
                return panel.child(endpoint);
            }
            let id = p.id.clone();
            let writable = p.writable;
            let delete = p.delete;
            if let Some((key, input)) = &self.extension_port
                && key == &id
            {
                let field = input.clone();
                endpoint = endpoint
                    .child(div().w(px(78.)).child(Input::new(input).small()))
                    .child(
                        Button::new(("apply-rpc", i))
                            .small()
                            .label(tr!("Сохранить", "Save"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Ok(port @ 1024..=65535) =
                                    field.read(cx).value().parse::<u16>()
                                {
                                    this.extension_action(
                                        Action::Configure {
                                            id: id.clone(),
                                            port,
                                            writable,
                                            delete,
                                        },
                                        cx,
                                    )
                                } else {
                                    this.feedback = Some(
                                        tr!(
                                            "Введите порт от 1024 до 65535",
                                            "Enter a port between 1024 and 65535"
                                        )
                                        .into(),
                                    );
                                    cx.notify()
                                }
                            })),
                    );
            } else {
                endpoint = endpoint.child(
                    Button::new(("edit-rpc", i))
                        .small()
                        .label(tr!("Порт", "Port"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.extension_port = Some((
                                id.clone(),
                                cx.new(|cx| {
                                    InputState::new(window, cx)
                                        .default_value(port.to_string())
                                        .validate(|v, _| {
                                            v.len() <= 5 && v.bytes().all(|b| b.is_ascii_digit())
                                        })
                                }),
                            ));
                            cx.notify();
                        })),
                );
            }
            panel = panel.child(endpoint);
            for (flag, label, checked, available) in [
                (
                    false,
                    tr!("Управление загрузками", "Manage downloads"),
                    writable,
                    p.can_write,
                ),
                (
                    true,
                    tr!("Удаление файлов с диска", "Delete files from disk"),
                    delete,
                    p.can_delete && writable,
                ),
            ] {
                if !available {
                    continue;
                }
                let id = p.id.clone();
                panel = panel.child(
                    setting(label).child(
                        Switch::new((label, i))
                            .small()
                            .accessibility_label(label)
                            .color(rgb(self.prefs.accent))
                            .checked(checked)
                            .on_change(cx.listener(move |this, on: &bool, _, cx| {
                                this.extension_action(
                                    Action::Configure {
                                        id: id.clone(),
                                        port,
                                        writable: if flag { writable } else { *on },
                                        delete: flag && *on,
                                    },
                                    cx,
                                )
                            })),
                    ),
                );
            }
        }
        panel
    }
}
