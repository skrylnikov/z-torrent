use super::*;
impl Desktop {
    pub(super) fn pick(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn paste(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn row(&self, id: usize, s: &Status, known: usize, cx: &Context<Self>) -> Div {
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
