use super::*;
use gpui_kit::component::Disableable;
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
        let compact = expanded < 0.5;
        let state = self.state.borrow().clone();
        #[cfg(target_os = "macos")]
        if let Some(video) = &self.video {
            if state
                .extensions
                .packages
                .iter()
                .any(|p| p.running && p.id == video.package)
            {
                let mut detail = video.title.clone();
                if matches!(
                    video.state,
                    player::State::Seeking(..)
                        | player::State::Buffering(_)
                        | player::State::Failed
                ) && let Some(card) = self.cards.iter().find(|c| c.url == video.source)
                    && let Some((_, torrent, _)) =
                        state.rows.iter().find(|r| r.0 == card.session_id)
                    && !torrent.finished
                {
                    detail = if torrent.paused {
                        tr!("Торрент на паузе", "Torrent paused").into()
                    } else if torrent.queued {
                        tr!("Торрент в очереди", "Torrent queued").into()
                    } else if torrent.error.is_some() {
                        tr!("Ошибка загрузки торрента", "Torrent download failed").into()
                    } else {
                        tf!(
                            "Торрент ↓ {}/с · Подключений {}",
                            "Torrent ↓ {}/s · Peers {}",
                            bytes(torrent.download_bps),
                            torrent.peers
                        )
                    };
                }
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
                            .child(div().flex_none().text_sm().child(match video.state {
                                player::State::Failed => {
                                    tr!("Ошибка воспроизведения", "Playback failed").to_owned()
                                }
                                player::State::Buffering(s) => format!(
                                    "{} · {}:{:02}",
                                    tr!("Буферизация", "Buffering"),
                                    s / 60,
                                    s % 60
                                ),
                                player::State::Seeking(t, s) => format!(
                                    "{} {:02}:{:02}:{:02} · {}:{:02}",
                                    tr!("Загрузка с", "Loading from"),
                                    t / 3600,
                                    t / 60 % 60,
                                    t % 60,
                                    s / 60,
                                    s % 60
                                ),
                                player::State::Paused => tr!("Пауза", "Paused").to_owned(),
                                player::State::Ready => {
                                    tr!("Воспроизведение", "Playing").to_owned()
                                }
                            }))
                            .child(
                                Button::new("retry-video")
                                    .label(tr!("Повторить", "Retry"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(video) = &mut this.video
                                            && video.retry().is_err()
                                        {
                                            video.state = player::State::Failed;
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(div().min_w_0().flex_1().truncate().child(detail)),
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
        let sidebar = self.sidebar(&state, expanded, cx);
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
        if let Some(editor) = &self.publisher {
            return wrap(editor.view(cx));
        }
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
        let browsing = self.filter == 5;
        let catalog = &state.catalog.1;
        let show_catalog = (browsing || (self.filter == 0 && !query.is_empty()))
            && query == state.catalog.0
            && !catalog.entries.is_empty();
        let empty = indices.is_empty() && !show_catalog;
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
                        .child(self.search_box(cx)),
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
                Button::new("rss")
                    .ghost()
                    .label("RSS")
                    .tooltip(tr!(
                        "Подписаться на RSS по ссылке из буфера",
                        "Subscribe to RSS from clipboard"
                    ))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let url = cx
                            .read_from_clipboard()
                            .and_then(|v| v.text())
                            .unwrap_or_default();
                        let _ = this.tx.send(Command::SubscribeRss(url.trim().to_owned()));
                    })),
            )
            .child(
                Button::new("create")
                    .ghost()
                    .label(tr!("Создать", "Create"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.publisher = Some(publisher::Editor::new(window, cx));
                        cx.notify();
                    })),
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
            .when(browsing, |pane| {
                let info = if query.len() > 1024 {
                    tr!("Слишком длинный запрос","Search query too long").to_string()
                } else if query != state.catalog.0 {
                    tr!("Поиск…","Searching…").to_string()
                } else if catalog.limit == 0 {
                    tr!("Включите каталог DHT в настройках и перезапустите приложение.","Enable the DHT catalog in settings and restart the app.").to_string()
                } else {
                    format!("{} {}   ·   {} +{}   ·   {} / {}   ·   {} {} / 50",
                        tr!("В каталоге","Indexed"),catalog.total,tr!("За последний час","Last hour"),catalog.last_hour,
                        bytes(catalog.bytes),bytes(catalog.limit),tr!("Показано","Shown"),catalog.entries.len())
                };
                pane.child(div().py_2().text_color(rgb(MUTED)).child(info))
                    .when(!show_catalog && catalog.limit>0 && query == state.catalog.0, |p| p.child(div().py_5().child(if catalog.total==0 {
                        tr!("Каталог пока пуст","Catalog is empty")
                    } else { tr!("Ничего не найдено","No matches") })))
            })
            .when(show_catalog, |pane| {
                pane.child(
                    div()
                        .id("catalog")
                        .when(browsing,|d| d.flex_1().min_h_0())
                        .when(!browsing, |d| d.max_h(px(180.)))
                        .overflow_y_scroll()
                        .children(catalog.entries.iter().take(if browsing {50} else {10}).enumerate().map(|(i, item)| {
                            let uri = format!("magnet:?xt=urn:btih:{}", item.hash);
                            line().py_1()
                                .child(div().flex_1().min_w_0()
                                    .child(div().truncate().child(format!("DHT · {}",item.name)))
                                    .when(browsing,|d|d.child(div().text_size(px(12.)).text_color(rgb(MUTED)).child(
                                        match (item.seeds,item.peers) {
                                            (Some(seeds),Some(peers))=>tf!("Сиды ≈{seeds} · Пиры ≈{peers}","Seeds ≈{seeds} · Peers ≈{peers}"),
                                            _=>tr!("Нет данных о пирах","Peers unknown").to_string(),
                                        }
                                    ))))
                                .child(format!(
                                    "{} · {} {}",
                                    bytes(item.size as u64),
                                    tr!("Файлов", "Files"),
                                    item.files
                                ))
                                .child(
                                    Button::new(("catalog-add", i))
                                        .small()
                                        .label(tr!("Добавить", "Add"))
                                        .tooltip(item.hash.clone())
                                        .on_click(cx.listener(move |this, _, _, _| {
                                            let _ = this.tx.send(Command::Magnet(uri.clone()));
                                        })),
                                )
                        })),
                )
            })
            .when(!browsing && !state.subscriptions.is_empty(), |pane| {
                pane.child(
                    div()
                        .id("subscriptions")
                        .max_h(px(144.))
                        .overflow_y_scroll()
                        .children(state.subscriptions.iter().enumerate().map(|(i, s)| {
                            let mut row = line().flex_wrap().child(
                                div().flex_1().min_w_0().truncate().child(if s.items.is_some() {s.name.clone()} else {format!(
                                    "{} · {} · v{}",
                                    tr!("Подписка", "Subscription"),
                                    s.name,
                                    s.seq
                                )}),
                            );
                            for (action, label) in [
                                ("check", tr!("Проверить", "Check")),
                                ("download", tr!("Скачать", "Download")),
                                if s.automatic {
                                    ("manual", tr!("Выключить авто", "Disable auto-download"))
                                } else {
                                    ("auto", tr!("Автозагрузка", "Enable auto-download"))
                                },
                                ("unsubscribe", tr!("Отписаться", "Unsubscribe")),
                            ] {
                                if s.items.is_some() && ((matches!(action,"auto"|"manual") && s.publisher.is_none()) || action=="download" || action=="check" && !s.hash.is_empty() && s.pending) {continue}
                                if action == "download" && !s.pending {
                                    continue;
                                }
                                let id = s.id.clone();
                                row = row.child(
                                    Button::new((action, i))
                                        .ghost()
                                        .small()
                                        .disabled(s.busy)
                                        .label(label)
                                        .on_click(cx.listener(move |this, _, _, _| {
                                            let _ = this
                                                .tx
                                                .send(Command::Subscription(id.clone(), action.into()));
                                        })),
                                );
                            }
                            div().child(row).children(s.publisher.as_ref().map(|fingerprint| {
                                div().text_size(px(12.)).child(format!("{} · SHA-256 {fingerprint}",
                                    tr!("Сверьте отпечаток перед автозагрузкой","Check the fingerprint before enabling auto-download")))
                            })).children(s.items.iter().flatten().enumerate().map(|(n,(token,title))|{
                                let action = format!("take-{token}");
                                let id=s.id.clone();
                                line().child(div().min_w_0().flex_1().truncate().child(title.clone()))
                                    .child(Button::new(("feed-download", i*50+n)).small().disabled(s.busy)
                                    .label(tr!("Скачать","Download")).on_click(cx.listener(move|this,_,_,_|{
                                        let _=this.tx.send(Command::Subscription(id.clone(),action.clone()));
                                    })))
                            })).children(
                                s.error
                                    .clone()
                                    .map(|e| div().text_color(rgb(0xb22d29)).child(e)),
                            )
                        })),
                )
            })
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
            .when(!browsing, |pane| pane.child(queue).children(inspector).child(footer));
        wrap(frame.child(pane))
    }
}
