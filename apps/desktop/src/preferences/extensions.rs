use super::*;
impl Desktop {
    pub(crate) fn extension_action(&mut self, action: Action, cx: &mut Context<Self>) {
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
            Action::Install { id }
            | Action::WatchPath { id, .. }
            | Action::WatchInbox { id, .. }
            | Action::Cleaner { id, .. } => id.as_str(),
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
                                    #[cfg(target_os = "macos")]
                                    session_id: t.session_id,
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

    pub(super) fn extension_panel(&self, cx: &Context<Self>) -> Div {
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
        let catalog = ztorrent_extension_manager::catalog();
        for (i, item) in catalog.iter().enumerate() {
            let (id, title) = (item.id, item.title);
            let description = if crate::russian() { item.ru } else { item.en };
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
                                        this.extension_action(Action::Install { id: id.into() }, cx)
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
                                            _mime,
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
