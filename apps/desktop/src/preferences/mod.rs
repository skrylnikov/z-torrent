mod extensions;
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
                let limits_changed = self.prefs.download != next.download
                    || self.prefs.upload != next.upload
                    || self.prefs.downloads != next.downloads;
                if limits_changed && self.tx.send(Command::Configure(next.clone())).is_err() {
                    self.feedback = Some(
                        tr!(
                            "Движок остановлен. Перезапустите приложение.",
                            "Engine stopped. Restart the app."
                        )
                        .into(),
                    );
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
                    format!("UDP   ·   {}",net.status(1,crate::russian()))
                }else{tr!("UDP   ·   µTP выключен", "UDP   ·   µTP disabled").to_string()};
                d.child(setting(tr!("Сейчас", "Now")).child(tf!("Порт {port}", "Port {port}")).child(probe))
                .when(port!=p.port,|d|d.child(note(tr!("Активный порт отличается от настройки. При занятом порте проброс отключён.", "Active port differs from settings. Forwarding is disabled when the port is busy."))))
                .child(note(format!("TCP   ·   {}",net.status(0,crate::russian()))))
                .child(note(udp))
                .children(net.check.target(port,crate::russian()).map(|target|setting(tr!("Внешний IPv4 при проверке", "External IPv4 during test")).child(div().font_weight(FontWeight::MEDIUM).child(target))))
                .when(net.check.different_routes,|d|d.child(note(tr!("Маршруты до ipify и Transmission различаются. Адрес проверки может быть другим.", "Routes to ipify and Transmission differ. The test address may vary."))))
                .children(net.result(crate::russian()).map(note))
                .child(note(tr!("По кнопке ipify определяет внешний IPv4, а Transmission проверяет TCP-порт со своей стороны. При VPN адреса могут различаться.", "During the test, ipify detects your external IPv4 and Transmission checks the TCP port remotely. Addresses may differ with a VPN.")))
            })
            .child(self.toggle(tr!("Поиск пиров в DHT", "DHT peer discovery"), p.dht, |p, v| p.dht = v, cx))
            .child(setting(tr!("Каталог DHT", "DHT catalog")).child(
                Button::new("catalog-size").small()
                .label(match p.catalog_mib {
                    0 => tr!("Выкл.", "Off").to_string(),
                    n => format!("{} {}", n, tr!("МиБ", "MiB")),
                })
                .on_click(cx.listener(|this,_,_,cx| {
                    let mut next = this.prefs.clone();
                    next.catalog_mib = match next.catalog_mib { 0 => 4, 4 => 16, 16 => 64, _ => 0 };
                    this.save_prefs(next,cx)
                }))
            ))
            .child(note(tr!("При включённом DHT каталог запрашивает метаданные у пиров в фоне. Поиск локальный.", "With DHT enabled, the catalog requests metadata from peers in the background. Searches stay local.")))
            .child(self.toggle(tr!("Обмен пирами (PEX)", "Peer exchange (PEX)"), p.pex, |p, v| p.pex = v, cx))
            .child(self.toggle(
                tr!("Трекеры", "Trackers"),
                p.trackers,
                |p, v| p.trackers = v,
                cx,
            ))
            .child(self.toggle(
                tr!("WebTorrent через трекеры WS/WSS", "WebTorrent via WS/WSS trackers"),
                p.webrtc,
                |p, v| p.webrtc = v,
                cx,
            ))
            .child(self.toggle(tr!("µTP в дополнение к TCP", "µTP alongside TCP"), p.utp, |p, v| p.utp = v, cx))
            .when(p.utp, |d| d.child(self.toggle(
                tr!("Быстрый старт µTP", "µTP fast start"),
                p.utp_fast_start,
                |p, v| p.utp_fast_start = v,
                cx,
            )))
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
