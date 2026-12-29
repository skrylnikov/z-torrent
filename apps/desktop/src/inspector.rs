use super::*;
use std::sync::Arc;
use ztorrent_rust::{Activity, TorrentInfo, TrackerState, Version};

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

use diagnostics::{diagnosis, tracker_failure};
use ztorrent_app_core::diagnostics;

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
            tr!("Обзор", "Overview").to_owned(),
            if info.feed.is_some() {
                tf!("Лента · {}", "Feed · {}", info.files.len())
            } else {
                tf!("Файлы · {}", "Files · {}", info.files.len())
            },
            tf!("Трекеры · {}", "Trackers · {}", info.trackers.len()),
            tf!(
                "Соединения · {}",
                "Connections · {}",
                activity.connections.len()
            ),
            tr!("Раздача", "Seeding").to_owned(),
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
                tool(
                    "close-info",
                    IconName::Close,
                    tr!("Закрыть подробности", "Close details"),
                )
                .on_click(cx.listener(|this, _, _, _| {
                    let _ = this.tx.send(Command::Inspect(None));
                })),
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
                let tx = self.tx.clone();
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
                                    .when(
                                        done == file.length
                                            && info.feed.as_ref().is_some_and(|feed| {
                                                feed.items.binary_search(&i).is_ok()
                                            }),
                                        |row| {
                                            let tx = tx.clone();
                                            row.child(
                                                Button::new(("feed-item", i))
                                                    .small()
                                                    .label(tr!("Добавить", "Add torrent"))
                                                    .on_click(move |_, _, _| {
                                                        let _ = tx.send(Command::FeedItem(id, i));
                                                    }),
                                            )
                                        },
                                    )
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
                    d.child(tr!("В метаданных нет трекеров", "No trackers in metadata"))
                })
                .children(info.trackers.iter().enumerate().map(|(i, url)| {
                    let address = url::Url::parse(url)
                        .map(|u| {
                            u[url::Position::BeforeScheme..url::Position::AfterScheme].to_owned()
                                + "://"
                                + &u[url::Position::BeforeHost..url::Position::AfterPort]
                        })
                        .unwrap_or_else(|_| tr!("Некорректный адрес", "Invalid address").into());
                    let (label, color) = match activity.trackers[i] {
                        TrackerState::Success => {
                            (tr!("Ответ получен", "Response received"), accent)
                        }
                        TrackerState::Waiting => {
                            (tr!("Ожидание ответа", "Awaiting response"), MUTED)
                        }
                        TrackerState::Failed(_) => ("", 0xb22d29),
                        TrackerState::Disabled => (tr!("Отключён", "Disabled"), MUTED),
                        TrackerState::Paused => (tr!("На паузе", "Paused"), MUTED),
                        TrackerState::Unsupported => {
                            (tr!("Не поддерживается", "Unsupported"), MUTED)
                        }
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
                                    TrackerState::Failed(e) => tracker_failure(e, crate::russian()),
                                    _ => label.to_owned(),
                                }),
                        )
                }))
                .into_any_element(),
            3 if activity.connections.is_empty() => list
                .child(if s.paused {
                    tr!("Торрент на паузе", "Torrent paused")
                } else {
                    tr!("Нет активных соединений", "No active connections")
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
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(tr!("Адрес", "Address"))
                        .into_any_element(),
                    tr!("Направление", "Direction"),
                    tr!("Протокол", "Protocol").into(),
                    tr!("Прогресс", "Progress").into(),
                    tr!("↓ Получено", "↓ Downloaded").into(),
                    tr!("↑ Отдано", "↑ Uploaded").into(),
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
                                    tr!("Входящее", "Incoming")
                                } else if p.transport == "webrtc" {
                                    "—"
                                } else {
                                    tr!("Исходящее", "Outgoing")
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
                                    tr!("Веб-сид", "Web seed").into()
                                } else if p.pieces == pieces {
                                    tr!("Сид", "Seed").into()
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
                    net.evidence(0, crate::russian()),
                    if self.active_utp {
                        net.evidence(1, crate::russian())
                    } else {
                        tr!("µTP выключен", "µTP disabled").into()
                    }
                );
                list.child(fact(
                    tr!("Сейчас", "Now"),
                    diagnosis(s, a, crate::russian()).into(),
                ))
                .child(fact(tr!("Порт", "Port"), port))
                .children(
                    diagnostics::network_facts(a, crate::russian())
                        .into_iter()
                        .map(|(name, value)| fact(name, value)),
                )
                .into_any_element()
            }
            _ => list
                .child(fact(
                    tr!("Версия", "Version"),
                    match info.version {
                        Version::V1 => "BitTorrent v1",
                        Version::V2 => "BitTorrent v2",
                        Version::Hybrid => {
                            tr!("BitTorrent v1 + v2 (гибрид)", "BitTorrent v1 + v2 (hybrid)")
                        }
                    }
                    .into(),
                ))
                .child(fact(tr!("Папка", "Folder"), s.folder.display().to_string()))
                .child(fact(
                    tr!("Готово", "Completed"),
                    tf!(
                        "{} из {}",
                        "{} of {}",
                        bytes(s.progress_bytes as u64),
                        bytes(s.total_bytes as u64),
                    ),
                ))
                .child(fact(
                    tr!("Трафик", "Traffic"),
                    tf!(
                        "↓ {}   ↑ {}   ·   Рейтинг {}",
                        "↓ {}   ↑ {}   ·   Ratio {}",
                        bytes(s.lifetime[0]),
                        bytes(s.lifetime[1]),
                        crate::statistics::ratio(s.lifetime)
                    ),
                ))
                .child(fact(
                    tr!("Части", "Pieces"),
                    format!(
                        "{} × {}   ·   {}",
                        info.pieces,
                        bytes(info.piece_size as u64),
                        if info.private {
                            tr!("Приватный", "Private")
                        } else {
                            tr!("Публичный", "Public")
                        }
                    ),
                ))
                .child(fact(
                    tr!("Локально", "Reused"),
                    bytes(s.reused_bytes as u64),
                ))
                .child(fact("Info hash", info.hash.clone()))
                .when(
                    info.signatures.as_ref().is_some_and(Vec::is_empty),
                    |pane| {
                        pane.child(div().text_color(rgb(0xb22d29)).child(tr!(
                            "Не удалось подтвердить подписи BEP 35",
                            "No BEP 35 signature could be verified"
                        )))
                    },
                )
                .children(
                    info.signatures
                        .iter()
                        .flatten()
                        .enumerate()
                        .map(|(i, signature)| {
                            line()
                                .child(tr!("Подпись BEP 35", "BEP 35 signature"))
                                .child(text(("signature", i), signature.clone()))
                        }),
                )
                .children(info.update_host.as_ref().map(|host| {
                    Button::new("follow-updates")
                        .small()
                        .label(tf!(
                            "Следить за обновлениями на {host}",
                            "Follow updates at {host}"
                        ))
                        .on_click(cx.listener(move |this, _, _, _| {
                            let _ = this.tx.send(Command::Follow(id));
                        }))
                }))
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
