use super::*;
use gpui_kit::component::Disableable;
use std::io::Write;
use ztorrent_rust::{Publisher, Version};

pub struct Editor {
    paths: [PathBuf; 3],
    id: Entity<InputState>,
    url: Entity<InputState>,
    version: Version,
    busy: bool,
    status: String,
}

impl Editor {
    pub fn new(window: &mut Window, cx: &mut Context<Desktop>) -> Self {
        Self {
            paths: Default::default(),
            id: cx.new(|cx| InputState::new(window, cx).placeholder("org.example")),
            url: cx.new(|cx| InputState::new(window, cx).placeholder("https://example.org/update")),
            version: Version::Hybrid,
            busy: false,
            status: String::new(),
        }
    }

    pub fn view(&self, cx: &Context<Desktop>) -> Div {
        let mut panel = div()
            .size_full()
            .flex()
            .flex_col()
            .p_6()
            .gap_3()
            .bg(rgb(0xf6f6f7))
            .text_color(rgb(0x202530))
            .text_sm()
            .child(tr!(
                "Создать подписанный торрент · BEP 35",
                "Create signed torrent · BEP 35"
            ));
        for (i, label) in [
            tr!("Файл или папка", "File or folder"),
            tr!("Сертификат X.509", "X.509 certificate"),
            tr!("Ключ RSA (PEM)", "RSA key (PEM)"),
        ]
        .into_iter()
        .enumerate()
        {
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        Button::new(("choose", i))
                            .label(label)
                            .disabled(self.busy)
                            .on_click(cx.listener(move |_, _, _, cx| {
                                let dialog = cx.prompt_for_paths(PathPromptOptions {
                                    files: true,
                                    directories: i == 0,
                                    multiple: false,
                                    prompt: Some(label.into()),
                                });
                                cx.spawn(async move |view, cx| {
                                    if let Ok(Ok(Some(mut paths))) = dialog.await
                                        && let Some(path) = paths.pop()
                                    {
                                        let _ = view.update(cx, |this, cx| {
                                            if let Some(editor) = &mut this.publisher {
                                                editor.paths[i] = path;
                                                editor.status.clear();
                                                cx.notify();
                                            }
                                        });
                                    }
                                })
                                .detach();
                            })),
                    )
                    .child(div().truncate().child(self.paths[i].display().to_string())),
            );
        }
        let mut formats = div().flex().gap_2();
        for (name, version) in [
            ("v1", Version::V1),
            ("Hybrid", Version::Hybrid),
            ("v2", Version::V2),
        ] {
            formats = formats.child(
                Button::new(name)
                    .label(name)
                    .disabled(self.busy)
                    .when(self.version == version, |b| b.primary())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(editor) = &mut this.publisher {
                            editor.version = version;
                            editor.status.clear();
                            cx.notify();
                        }
                    })),
            );
        }
        panel
            .child(formats)
            .child(tr!("Издатель", "Publisher ID"))
            .child(Input::new(&self.id).disabled(self.busy))
            .when(self.version != Version::V2, |panel| {
                panel
                    .child(tr!(
                        "URL обновлений BEP 39 (необязательно)",
                        "BEP 39 update URL (optional)"
                    ))
                    .child(Input::new(&self.url).disabled(self.busy))
            })
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("save-signed")
                            .primary()
                            .label(tr!("Сохранить .torrent", "Save .torrent"))
                            .disabled(
                                self.busy || self.paths.iter().any(|p| p.as_os_str().is_empty()),
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.save_signed(cx))),
                    )
                    .child(
                        Button::new("close-editor")
                            .label(tr!("Назад", "Back"))
                            .disabled(self.busy)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.publisher = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(self.status.clone())
    }
}

impl Desktop {
    fn save_signed(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.publisher else {
            return;
        };
        let [source, certificate, private_key] = editor.paths.clone();
        let version = editor.version;
        let url = editor.url.read(cx).value().trim().to_owned();
        let publisher = Publisher {
            id: editor.id.read(cx).value().trim().to_owned(),
            certificate,
            private_key,
            update_url: (version != Version::V2 && !url.is_empty()).then_some(url),
        };
        let name = format!(
            "{}.torrent",
            source.file_name().unwrap_or_default().to_string_lossy()
        );
        let dialog = cx.prompt_for_new_path(source.parent().unwrap_or(&source), Some(&name));
        editor.busy = true;
        editor.status = tr!("Создание…", "Creating…").into();
        cx.notify();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |view, cx| {
            let result = match dialog.await {
                Ok(Ok(Some(path))) => {
                    executor
                        .spawn(async move {
                            let bytes = publisher
                                .create(&source, version)
                                .map_err(|e| e.to_string())?;
                            let mut file =
                                std::fs::File::create_new(&path).map_err(|e| e.to_string())?;
                            file.write_all(&bytes).map_err(|e| e.to_string())?;
                            Ok(tf!("Сохранено в {}", "Saved to {}", path.display()))
                        })
                        .await
                }
                Ok(Ok(None)) => Ok(String::new()),
                Ok(Err(err)) => Err(err.to_string()),
                Err(err) => Err(err.to_string()),
            };
            let _ = view.update(cx, |this, cx| {
                if let Some(editor) = &mut this.publisher {
                    editor.busy = false;
                    editor.status = result.unwrap_or_else(|e| e);
                    cx.notify();
                }
            });
        })
        .detach();
    }
}
