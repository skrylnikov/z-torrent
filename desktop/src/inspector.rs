use super::*;
use std::sync::Arc;
use ztorrent_rust::{Activity, TorrentInfo, TrackerFailure, TrackerState, Version};

fn text(id: impl Into<ElementId>, value: String) -> impl IntoElement {
    div()
        .flex_1()
        .min_w_0()
        .truncate()
        .child(value.clone())
        .id(id)
        .tooltip(move |w, c| Tooltip::new(value.clone()).build(w, c))
}

fn fact(label: &'static str, value: String) -> Div {
    line()
        .h(px(26.))
        .child(div().w(px(100.)).text_color(rgb(MUTED)).child(label))
        .child(text(label, value))
}

fn tracker_failure(error: TrackerFailure) -> String {
    match error {
        TrackerFailure::Timeout => "Истекло время ожидания",
        TrackerFailure::Resolve => "Не удалось найти хост",
        TrackerFailure::Connect => "Нет соединения с сервером",
        TrackerFailure::Http(code) => return format!("HTTP {code}"),
        TrackerFailure::Rejected => "Трекер отклонил запрос",
        TrackerFailure::Html => "Сервер вернул веб-страницу",
        TrackerFailure::InvalidResponse => "Некорректный ответ",
        TrackerFailure::Udp => "Ошибка обмена по UDP",
    }
    .into()
}

fn diagnosis(s: &Status, a: &Activity) -> &'static str {
    if s.paused {
        return "Раздача на паузе";
    }
    if s.error.is_some() {
        return "Ошибка торрента — см. строку в списке";
    }
    if s.upload_bps > 0 {
        return "Идёт отдача данных";
    }
    if s.progress_bytes == 0 {
        return "Нет проверенных данных для отдачи";
    }
    if a.read_errors > 0 && s.uploaded_bytes == 0 {
        return "Ошибка чтения блоков. Проверьте доступ к файлам";
    }
    if s.peers == 0 {
        if a.candidates == 0 {
            if a.trackers
                .iter()
                .any(|t| matches!(t, TrackerState::Failed(_)))
            {
                return "Пиры не найдены. Проверьте ошибки во вкладке «Трекеры»";
            }
            return "Пиры пока не найдены";
        }
        if a.incoming + a.outgoing == 0 {
            if a.handshake_failures > 0 {
                return "Не удалось согласовать соединение BitTorrent";
            }
            if a.dial_failures > 0 {
                return "Адреса есть, но подключиться к пирам пока не удалось";
            }
            return "Подключаемся к найденным пирам";
        }
        if a.requests == 0 {
            if a.disconnected_seeds == a.incoming + a.outgoing {
                return "Подключались только сиды. Им не нужны данные";
            }
            if a.interested == 0 {
                return "Пиры отключились, не проявив интереса к данным";
            }
            return "Пиры проявили интерес, но не запросили блоки";
        }
        return "Пиры подключались, сейчас соединений нет";
    }
    if s.peers == s.seeds {
        return "Подключены только сиды. У них уже есть все части";
    }
    if a.demand == 0 {
        return "Подключённые пиры не запрашивают данные";
    }
    if a.unchoked == 0 {
        return "Пиры ждут свободного слота отдачи";
    }
    if a.requests > 0 && a.rejected == a.requests {
        return "Все запросы отклонены. Проверьте доступность частей и слотов";
    }
    "Слот открыт. Ожидаем запросы блоков"
}

impl Desktop {
    pub fn inspector(
        &self,
        id: usize,
        s: &Status,
        info: &Arc<TorrentInfo>,
        activity: &Arc<Activity>,
        cx: &Context<Self>,
    ) -> Div {
        let accent = self.prefs.accent;
        let tabs = [
            "Обзор".to_owned(),
            format!("Файлы · {}", info.files.len()),
            format!("Трекеры · {}", info.trackers.len()),
            format!("Соединения · {}", activity.connections.len()),
            "Раздача".to_owned(),
        ];
        let header = line()
            .h(px(40.))
            .flex_none()
            .gap_1()
            .children(tabs.into_iter().enumerate().map(|(i, label)| {
                let active = self.tab == i;
                div()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .text_color(rgb(if active { accent } else { MUTED }))
                    .when(active, |d| d.bg(rgba((accent << 8) | 22)))
                    .child(label)
                    .id(("tab", i))
                    .hover(|d| d.bg(rgba((accent << 8) | 30)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.tab = i;
                        cx.notify()
                    }))
            }))
            .child(div().flex_1())
            .child(
                tool("close-info", IconName::Close, "Закрыть подробности").on_click(cx.listener(
                    |this, _, _, _| {
                        let _ = this.tx.send(Command::Inspect(None));
                    },
                )),
            );
        let list = div()
            .flex_1()
            .min_h_0()
            .id(("inspector", id))
            .overflow_y_scroll();
        let body = match self.tab {
            1 => {
                let info = info.clone();
                let activity = activity.clone();
                uniform_list(
                    ("files", id),
                    info.files.len(),
                    cx.processor(move |_, range: std::ops::Range<usize>, _, _| {
                        range
                            .map(|i| {
                                let file = &info.files[i];
                                let done = activity.verified_bytes[i];
                                let percent = if file.length == 0 {
                                    100.
                                } else {
                                    done as f32 / file.length as f32 * 100.
                                };
                                let path = file.path.display().to_string();
                                let name = file
                                    .path
                                    .file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy()
                                    .into_owned();
                                line()
                                    .w_full()
                                    .h(px(32.))
                                    .gap_2()
                                    .px_1()
                                    .hover(|d| d.bg(rgba(0x2639540a)))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .flex_1()
                                            .truncate()
                                            .child(name)
                                            .id(("path", i))
                                            .tooltip(move |w, c| {
                                                Tooltip::new(path.clone()).build(w, c)
                                            }),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .w(px(90.))
                                            .text_right()
                                            .text_color(rgb(MUTED))
                                            .child(bytes(file.length as u64)),
                                    )
                                    .child(
                                        div().flex_none().w(px(72.)).child(
                                            Progress::new(("file-progress", i))
                                                .value(percent)
                                                .color(rgb(accent))
                                                .h(px(3.)),
                                        ),
                                    )
                                    .child(div().flex_none().w(px(48.)).text_right().child(
                                        if done == file.length {
                                            "100%".to_string()
                                        } else {
                                            format!("{percent:.1}%")
                                        },
                                    ))
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .flex_1()
                .min_h_0()
                .w_full()
                .into_any_element()
            }
            2 => list
                .when(info.trackers.is_empty(), |d| {
                    d.child("В метаданных нет трекеров")
                })
                .children(info.trackers.iter().enumerate().map(|(i, url)| {
                    let address = url::Url::parse(url)
                        .map(|u| {
                            u[url::Position::BeforeScheme..url::Position::AfterScheme].to_owned()
                                + "://"
                                + &u[url::Position::BeforeHost..url::Position::AfterPort]
                        })
                        .unwrap_or_else(|_| "Некорректный адрес".into());
                    let (label, color) = match activity.trackers[i] {
                        TrackerState::Success => ("Ответ получен", accent),
                        TrackerState::Waiting => ("Ожидание ответа", MUTED),
                        TrackerState::Failed(_) => ("", 0xb22d29),
                        TrackerState::Disabled => ("Отключён", MUTED),
                        TrackerState::Paused => ("На паузе", MUTED),
                        TrackerState::Unsupported => ("Не поддерживается", MUTED),
                    };
                    line()
                        .w_full()
                        .h(px(30.))
                        .child(div().text_color(rgb(MUTED)).child(format!("{:02}", i + 1)))
                        .child(div().flex_1().min_w_0().truncate().child(address))
                        .child(div().rounded_full().size(px(6.)).bg(rgb(color)))
                        .child(
                            div()
                                .text_color(rgb(color))
                                .child(match activity.trackers[i] {
                                    TrackerState::Failed(e) => tracker_failure(e),
                                    _ => label.to_owned(),
                                }),
                        )
                }))
                .into_any_element(),
            3 if activity.connections.is_empty() => list
                .child(if s.paused {
                    "Торрент на паузе"
                } else {
                    "Нет активных соединений"
                })
                .into_any_element(),
            3 => {
                let activity = activity.clone();
                let pieces = info.pieces;
                let columns = |address: AnyElement,
                               direction: &'static str,
                               protocol: String,
                               role: String,
                               down: String,
                               up: String| {
                    line()
                        .w_full()
                        .gap_2()
                        .px_2()
                        .child(address)
                        .child(
                            div()
                                .flex_none()
                                .min_w(px(78.))
                                .w(relative(0.15))
                                .child(direction),
                        )
                        .child(
                            div()
                                .flex_none()
                                .min_w(px(74.))
                                .w(relative(0.135))
                                .child(protocol),
                        )
                        .child(
                            div()
                                .flex_none()
                                .min_w(px(58.))
                                .w(relative(0.1))
                                .child(role),
                        )
                        .child(
                            div()
                                .flex_none()
                                .min_w(px(84.))
                                .w(relative(0.145))
                                .text_right()
                                .child(down),
                        )
                        .child(
                            div()
                                .flex_none()
                                .min_w(px(84.))
                                .w(relative(0.145))
                                .text_right()
                                .child(up),
                        )
                };
                let header = columns(
                    div().flex_1().min_w_0().child("Адрес").into_any_element(),
                    "Направление",
                    "Протокол".into(),
                    "Прогресс".into(),
                    "↓ Получено".into(),
                    "↑ Отдано".into(),
                )
                .h(px(24.))
                .flex_none()
                .rounded_md()
                .bg(rgba(0x24375409))
                .text_color(rgb(MUTED))
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM);
                let peers = uniform_list(
                    ("connections", id),
                    activity.connections.len(),
                    cx.processor(move |_, range: std::ops::Range<usize>, _, _| {
                        range
                            .map(|i| {
                                let p = &activity.connections[i];
                                let direction = if p.incoming {
                                    "Входящее"
                                } else if p.transport == "webrtc" {
                                    "—"
                                } else {
                                    "Исходящее"
                                };
                                let mut protocol = match p.transport {
                                    "tcp" => "TCP",
                                    "utp" => "µTP",
                                    "webseed" => "Web",
                                    other => other,
                                }
                                .to_string();
                                if p.mse {
                                    protocol.push_str(" · MSE");
                                }
                                let role = if p.transport == "webseed" {
                                    "Веб-сид".into()
                                } else if p.pieces == pieces {
                                    "Сид".into()
                                } else {
                                    format!("{:.1}%", 100. * p.pieces as f64 / pieces.max(1) as f64)
                                };
                                let amount = |n| if n == 0 { "—".to_string() } else { bytes(n) };
                                columns(
                                    text(("endpoint", i), p.endpoint.clone()).into_any_element(),
                                    direction,
                                    protocol,
                                    role,
                                    amount(p.downloaded),
                                    amount(p.uploaded),
                                )
                                .h(px(28.))
                                .border_b_1()
                                .border_color(rgba(0x2437540d))
                                .hover(|d| d.bg(rgba((accent << 8) | 14)))
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .flex_1()
                .min_h_0()
                .w_full();
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(header)
                    .child(peers)
                    .into_any_element()
            }
            4 => {
                let a = activity;
                let net = self.state.borrow().network;
                let port = format!(
                    "{} · TCP {} · UDP {}",
                    a.port,
                    net.evidence(0),
                    if self.active_utp {
                        net.evidence(1)
                    } else {
                        "µTP выключен".into()
                    }
                );
                list.child(fact("Сейчас",diagnosis(s,a).into()))
                .child(fact("Порт",port))
                .child(fact("За сеанс",format!("Входящих {}   ·   Исходящих {}   ·   Адресов сейчас {}",a.incoming,a.outgoing,a.candidates)))
                .child(fact("Неудачи",format!("Подключение {}   ·   BitTorrent {}   ·   Чтение {}",a.dial_failures,a.handshake_failures,a.read_errors)))
                .child(fact("Запросы",format!("Ждут данные {}   ·   Слотов открыто {}   ·   Блоков запрошено {}   ·   Отклонено {}",a.demand,a.unchoked,a.requests,a.rejected)))
                .into_any_element()
            }
            _ => list
                .child(fact(
                    "Версия",
                    match info.version {
                        Version::V1 => "BitTorrent v1",
                        Version::V2 => "BitTorrent v2",
                        Version::Hybrid => "BitTorrent v1 + v2 (гибрид)",
                    }
                    .into(),
                ))
                .child(fact("Папка", s.folder.display().to_string()))
                .child(fact(
                    "Получено",
                    format!(
                        "{} из {}   ·   Отдано {}",
                        bytes(s.progress_bytes as u64),
                        bytes(s.total_bytes as u64),
                        bytes(s.uploaded_bytes)
                    ),
                ))
                .child(fact(
                    "Части",
                    format!(
                        "{} × {}   ·   {}",
                        info.pieces,
                        bytes(info.piece_size as u64),
                        if info.private {
                            "Приватный"
                        } else {
                            "Публичный"
                        }
                    ),
                ))
                .child(fact("Info hash", info.hash.clone()))
                .into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .h(px(208.))
            .flex_none()
            .border_t_1()
            .border_color(rgba(0x26395422))
            .pt_2()
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .child(s.name.clone()),
            )
            .child(header)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .flex_1()
                    .overflow_hidden()
                    .border_t_1()
                    .border_color(rgba(0x26395414))
                    .pt_1()
                    .child(body),
            )
    }
}
