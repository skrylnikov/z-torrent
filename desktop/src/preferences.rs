use super::*;
use gpui_kit::component::switch::Switch;
use settings::{COLORS, RATES};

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
        0 => "Без лимита".into(),
        n if n >= 1024 => format!("{} МиБ/с", n / 1024),
        n => format!("{n} КиБ/с"),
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
                        self.feedback = Some("Движок остановлен. Перезапустите приложение.".into());
                    }
                }
                self.prefs = next;
            }
            Err(e) => self.feedback = Some(format!("Не удалось сохранить: {e}")),
        }
        cx.notify();
    }
    fn choose_dir(&mut self, cx: &mut Context<Self>) {
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            directories: true,
            files: false,
            multiple: false,
            prompt: Some("Выбрать папку".into()),
        });
        cx.spawn(async move |view, cx| {
            let result = prompt.await;
            let _ = view.update(cx, |this, cx| {
                let path = match result {
                    Ok(Ok(Some(mut paths))) => paths.pop(),
                    Ok(Ok(None)) => None,
                    _ => {
                        this.feedback = Some("Не удалось открыть выбор папки".into());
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
            "Отдача"
        } else {
            "Загрузка"
        })
        .child(step(-1))
        .child(div().w(px(100.)).text_center().child(rate(value)))
        .child(step(1))
    }

    fn register(&mut self, magnet: bool, cx: &mut Context<Self>) {
        let (tx, mut rx) = mpsc::unbounded_channel();
        self.feedback = Some("Ожидание ответа системы…".into());
        system::associate(magnet, move |result| {
            let _ = tx.send(result);
        });
        cx.spawn(async move |view, cx| {
            if let Some(answer) = rx.recv().await {
                let _ = view.update(cx, |this, cx| {
                    this.feedback = Some(match answer {
                        #[cfg(windows)]
                        Ok(()) => "Выберите Z-Torrent в настройках Windows".into(),
                        #[cfg(not(windows))]
                        Ok(()) => format!(
                            "Z-Torrent назначен для {}",
                            if magnet {
                                "magnet-ссылок"
                            } else {
                                "файлов .torrent"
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
            Probe::Idle => "Проверить TCP извне",
            Probe::Checking => "Проверяем…",
            _ => "Повторить проверку TCP",
        };
        let save_port = Button::new("save-port")
            .small()
            .label("Сохранить")
            .on_click(cx.listener(|this, _, _, cx| {
                let Ok(port @ 1024..=65535) = this.port_input.read(cx).value().parse::<u16>()
                else {
                    this.feedback = Some("Введите порт от 1024 до 65535".into());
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
                    .label("Назначить по умолчанию")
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
        let content = div()
            .id("options")
            .min_h_0()
            .flex_1()
            .overflow_y_scroll()
            .text_size(px(13.))
            .pb_5()
            .child(setting("Акцентный цвет").children(colors))
            .child(section("Новые загрузки"))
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
                            .label("Изменить…")
                            .on_click(cx.listener(|this, _, _, cx| this.choose_dir(cx))),
                    ),
            )
            .child(note("Уже добавленные торренты останутся в своих папках."))
            .child(section("Система"))
            .child(
                setting("Запускать при входе в систему").child(
                    Switch::new("startup")
                        .small()
                        .accessibility_label("Автозапуск")
                        .color(rgb(p.accent))
                        .checked(self.startup)
                        .on_change(cx.listener(|this, on: &bool, _, cx| {
                            this.feedback = system::set_startup(*on).err();
                            this.startup = system::startup();
                            cx.notify()
                        })),
                ),
            )
            .child(association("Magnet-ссылки", true))
            .child(association("Файлы .torrent", false))
            .child(section("Ограничения скорости"))
            .child(self.limit(false, cx))
            .child(self.limit(true, cx))
            .child(section("Сеть"))
            .child(note(
                "Изменения сетевых параметров вступят в силу после перезапуска.",
            ))
            .child(setting("Входящий порт").child(div().w(px(90.)).child(Input::new(&self.port_input).small())).child(save_port))
            .child(self.toggle("Автопроброс через NAT-PMP или UPnP", p.auto_forward,|p,v|p.auto_forward=v,cx))
            .when(port!=0,|d| {
                let udp=if self.active_utp{
                    format!("UDP   ·   {}",net.status(1))
                }else{"UDP   ·   µTP выключен".to_string()};
                d.child(setting("Сейчас").child(format!("Порт {port}")).child(probe))
                .when(port!=p.port,|d|d.child(note("Активный порт отличается от настройки. При занятом порте проброс отключён.")))
                .child(note(format!("TCP   ·   {}",net.status(0))))
                .child(note(udp))
                .children(net.check.target(port).map(|target|setting("Внешний IPv4 при проверке").child(div().font_weight(FontWeight::MEDIUM).child(target))))
                .when(net.check.different_routes,|d|d.child(note("Маршруты до ipify и Transmission различаются. Адрес проверки может быть другим.")))
                .children(net.result().map(note))
                .child(note("По кнопке ipify определяет внешний IPv4, а Transmission проверяет TCP-порт со своей стороны. При VPN адреса могут различаться."))
            })
            .child(self.toggle("Поиск пиров в DHT", p.dht, |p, v| p.dht = v, cx))
            .child(self.toggle("Обмен пирами (PEX)", p.pex, |p, v| p.pex = v, cx))
            .child(self.toggle(
                "Трекеры HTTP, HTTPS и UDP",
                p.trackers,
                |p, v| p.trackers = v,
                cx,
            ))
            .child(self.toggle("µTP в дополнение к TCP", p.utp, |p, v| p.utp = v, cx))
            .child(self.toggle(
                "Загрузка с веб-сидов",
                p.web_seeds,
                |p, v| p.web_seeds = v,
                cx,
            ))
            .child(section("О приложении"))
            .child(setting(concat!("Z-Torrent ", env!("CARGO_PKG_VERSION"))).child(
                {
                #[cfg(not(target_os="macos"))]
                let control=self.update_control(cx);
                #[cfg(target_os="macos")]
                let control=if updates::available() {
                    Button::new("check-updates").small().label("Проверить обновления")
                        .on_click(|_, _, _| updates::check()).into_any_element()
                } else {
                    note("Автообновления в этой сборке недоступны").into_any_element()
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
                            .child("Настройки"),
                    )
                    .child(
                        Button::new("done")
                            .primary()
                            .small()
                            .rounded(px(16.))
                            .label("Готово")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.preferences = false;
                                cx.notify()
                            })),
                    ),
            )
            .children(self.feedback.clone().map(note))
            .child(content)
    }
}
