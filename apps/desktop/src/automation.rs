use super::*;
use engine::{Automation, ExtensionAction as Action, ExtensionEntry, Rule};
use gpui_kit::component::{Disableable, checkbox::Checkbox};

pub struct Editor {
    saved: Rule,
    ratio: Entity<InputState>,
    hours: Entity<InputState>,
    ratio_enabled: bool,
    hours_enabled: bool,
    any: bool,
    automatic: bool,
    files: bool,
    confirm: Option<(Rule, bool)>,
}

impl Desktop {
    pub fn edit_automation(
        &mut self,
        p: &ExtensionEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cleaner = None;
        if p.automation != Some(Automation::Cleaner)
            || self.extension_details.as_ref() != Some(&p.id)
        {
            return;
        }
        let rule = p.options.rule;
        let ratio = cx.new(|cx| {
            InputState::new(window, cx).default_value(format!("{:.2}", rule.ratio as f64 / 100.))
        });
        let hours = cx.new(|cx| InputState::new(window, cx).default_value(rule.hours.to_string()));
        self.cleaner = Some(Editor {
            saved: rule,
            ratio,
            hours,
            ratio_enabled: rule.ratio_enabled,
            hours_enabled: rule.hours_enabled,
            any: rule.any,
            automatic: p.options.automatic,
            files: rule.files,
            confirm: None,
        });
    }

    fn apply_cleaner(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(form) = self.cleaner.as_mut() else {
            return;
        };
        let ratio = form.ratio.read(cx).value();
        let hours = form.hours.read(cx).value();
        let mut rule = Rule {
            ratio_enabled: form.ratio_enabled,
            hours_enabled: form.hours_enabled,
            ratio: {
                ratio
                    .trim()
                    .replace(',', ".")
                    .parse::<f64>()
                    .ok()
                    .filter(|x| x.is_finite() && (x * 100. - (x * 100.).round()).abs() < 1e-7)
                    .map_or(0, |v| (v * 100.).round() as u32)
            },
            hours: hours.trim().parse().unwrap_or(0),
            any: form.any,
            files: form.files,
        };
        if !rule.ratio_enabled && !(1..=1000000).contains(&rule.ratio) {
            rule.ratio = form.saved.ratio;
        }
        if !rule.hours_enabled && !(1..=876000).contains(&rule.hours) {
            rule.hours = form.saved.hours;
        }
        if !form.ratio_enabled && !form.hours_enabled {
            self.feedback =
                Some(tr!("Выберите хотя бы одно условие", "Select at least one rule").into());
            form.confirm = None;
            cx.notify();
            return;
        }
        if !rule.valid() {
            self.feedback = Some(
                tr!(
                    "Укажите рейтинг 0,01–10000 или часы 1–876000",
                    "Set ratio 0.01–10000 or hours 1–876000"
                )
                .into(),
            );
            form.confirm = None;
            cx.notify();
            return;
        }
        let automatic = form.automatic;
        if (rule.files || automatic) && form.confirm != Some((rule, automatic)) {
            form.confirm = Some((rule, automatic));
            cx.notify();
            return;
        }
        form.confirm = None;
        self.extension_action(
            Action::Cleaner {
                id,
                rule,
                automatic,
                confirmed: rule.files,
            },
            cx,
        );
    }

    pub fn automation_options(&self, p: &ExtensionEntry, cx: &Context<Self>) -> Div {
        let id = p.id.clone();
        let mut content = div().flex().flex_col().gap_2().py_2().text_size(px(12.));
        if p.automation == Some(Automation::Watch) {
            let clear = id.clone();
            let folder = p
                .options
                .folder
                .as_ref()
                .map(|f| f.display().to_string())
                .unwrap_or_else(|| tr!("Папка не выбрана", "No folder selected").into());
            let picker = Button::new("watch-dir")
                .small()
                .label(tr!("Выбрать папку", "Choose folder"))
                .on_click(cx.listener(move |_, _, _, cx| {
                    let prompt = cx.prompt_for_paths(PathPromptOptions {
                        directories: true,
                        files: false,
                        multiple: false,
                        prompt: Some(tr!("Выбрать", "Choose").into()),
                    });
                    let id = id.clone();
                    cx.spawn(async move |view, cx| {
                        if let Ok(Ok(Some(mut paths))) = prompt.await
                            && let Some(path) = paths.pop()
                        {
                            let _ = view.update(cx, |this, cx| {
                                this.extension_action(
                                    Action::WatchPath {
                                        id,
                                        folder: Some(path),
                                    },
                                    cx,
                                )
                            });
                        }
                    })
                    .detach()
                }));
            let controls = line()
                .child(div().flex_1().min_w_0().truncate().child(folder))
                .when(p.options.folder.is_some(), |d| {
                    d.child(
                        Button::new("clear-watch")
                            .small()
                            .label(tr!("Сбросить", "Clear"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.extension_action(
                                    Action::WatchPath {
                                        id: clear.clone(),
                                        folder: None,
                                    },
                                    cx,
                                )
                            })),
                    )
                })
                .child(picker);
            return content.child(tr!("Файлы .torrent из этой папки автоматически запускают загрузки. Выберите доверенную папку.","Files ending in .torrent start downloads automatically. Choose a trusted folder.")).child(controls);
        }
        let Some(form) = &self.cleaner else {
            return content;
        };
        content = content.child(tr!(
            "Только полностью скачанные торренты. Выберите условия очистки.",
            "Only fully downloaded torrents. Select cleanup rules."
        ));
        for (key, label, checked, field) in [
            (
                "ratio-enabled",
                tr!("Рейтинг ≥", "Ratio ≥"),
                form.ratio_enabled,
                &form.ratio,
            ),
            (
                "hours-enabled",
                tr!("Часы раздачи ≥", "Seed hours ≥"),
                form.hours_enabled,
                &form.hours,
            ),
        ] {
            content = content.child(
                line()
                    .child(
                        div().flex_1().child(
                            Checkbox::new(key)
                                .checked(checked)
                                .label(label)
                                .on_click(cx.listener(move |this, on: &bool, _, cx| {
                                    if let Some(editor) = &mut this.cleaner {
                                        editor.confirm = None;
                                        if key == "ratio-enabled" {
                                            editor.ratio_enabled = *on;
                                        } else {
                                            editor.hours_enabled = *on;
                                        }
                                        cx.notify()
                                    }
                                })),
                        ),
                    )
                    .child(
                        div()
                            .w(px(100.))
                            .child(Input::new(field).disabled(!checked).small()),
                    ),
            );
        }
        for (key, label, checked) in [
            (
                "any-rule",
                tr!(
                    "Любое условие (по умолчанию все)",
                    "Match any rule (default: all)"
                ),
                form.any,
            ),
            (
                "delete-files",
                tr!("Удалять файлы с диска", "Delete files from disk"),
                form.files,
            ),
            (
                "automatic",
                tr!("Применять автоматически", "Apply automatically"),
                form.automatic,
            ),
        ] {
            content = content.child(
                Checkbox::new(key)
                    .checked(checked)
                    .disabled(
                        (key == "automatic" && !p.enabled)
                            || (key == "any-rule" && !(form.hours_enabled && form.ratio_enabled)),
                    )
                    .label(label)
                    .on_click(cx.listener(move |this, v: &bool, _, cx| {
                        if let Some(editor) = &mut this.cleaner {
                            editor.confirm = None;
                            match key {
                                "any-rule" => editor.any = *v,
                                "delete-files" => editor.files = *v,
                                _ => editor.automatic = *v,
                            }
                            cx.notify()
                        }
                    })),
            );
        }
        if form.confirm.is_some() {
            content=content.child(div().text_color(rgb(0xb33429)).child(if form.files{
                tr!("При автоочистке выбранные файлы будут безвозвратно удалены. Подтвердите настройку.","Automatic cleanup permanently deletes matching files. Confirm this setting.")
            }else{tr!("Подходящие торренты будут удалены из списка автоматически.","Matching torrents will be removed automatically.")}));
        }
        content.child(
            line()
                .child(div().flex_1().child(if p.options.automatic {
                    tr!("Автоочистка активна", "Automatic cleanup active")
                } else {
                    tr!("Предпросмотр", "Preview")
                }))
                .child(
                    Button::new("save-cleaner")
                        .small()
                        .primary()
                        .label(if form.confirm.is_some() {
                            tr!("Подтвердить", "Confirm")
                        } else {
                            tr!("Сохранить", "Save")
                        })
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.apply_cleaner(id.clone(), cx)),
                        ),
                ),
        )
    }
}
