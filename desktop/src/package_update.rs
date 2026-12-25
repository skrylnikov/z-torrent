use super::*;
use velopack::{UpdateCheck, UpdateInfo, UpdateManager, sources::HttpSource};

pub enum State {
    Disabled,
    Checking,
    Downloading,
    Restart,
    Current,
    Failed,
    Offer(Box<UpdateInfo>),
}

fn manager() -> Result<UpdateManager, velopack::Error> {
    UpdateManager::new(
        HttpSource::new(
            "https://github.com/skrylnikov/z-torrent/releases/download/desktop-updates/",
        ),
        None,
        None,
    )
}

impl State {
    pub fn label(&self) -> String {
        match self {
            Self::Disabled
                if cfg!(target_os = "linux") && std::env::var_os("APPIMAGE").is_none() =>
            {
                tr!(
                    "Обновление через менеджер пакетов",
                    "Update via package manager"
                )
                .into()
            }
            Self::Disabled => tr!(
                "Автообновления в этой сборке недоступны",
                "Automatic updates unavailable in this build"
            )
            .into(),
            Self::Checking => tr!("Проверка…", "Checking…").into(),
            Self::Downloading => tr!("Скачивание обновления…", "Downloading update…").into(),
            Self::Restart => tr!("Перезапуск…", "Restarting…").into(),
            Self::Current => tr!("Последняя версия · проверить", "Up to date · check again").into(),
            Self::Failed => tr!("Ошибка · повторить", "Error · retry").into(),
            Self::Offer(info) => tf!(
                "Установить {} и перезапустить",
                "Install {} and restart",
                info.TargetFullRelease.Version
            ),
        }
    }

    pub fn start(cx: &mut Context<Desktop>) -> Self {
        Self::run(None, cx);
        Self::Checking
    }

    pub fn run(install: Option<Box<UpdateInfo>>, cx: &mut Context<Desktop>) {
        let job = cx.background_executor().spawn(async move {
            let Ok(manager) = manager() else {
                return Self::Disabled;
            };
            if let Some(update) = install {
                if manager
                    .download_updates(&update, None)
                    .and_then(|_| {
                        manager.wait_exit_then_apply_updates(
                            update.as_ref(),
                            false,
                            true,
                            Vec::<String>::new(),
                        )
                    })
                    .is_ok()
                {
                    return Self::Restart;
                }
                return Self::Failed;
            }
            match manager.check_for_updates() {
                Ok(UpdateCheck::UpdateAvailable(info)) => Self::Offer(info),
                Ok(UpdateCheck::NoUpdateAvailable) => Self::Current,
                _ => Self::Failed,
            }
        });
        cx.spawn(async move |view, cx| {
            let state = job.await;
            let _ = view.update(cx, |this, cx| {
                if matches!(state, Self::Restart) {
                    cx.quit();
                    return;
                }
                this.package_update = state;
                cx.notify()
            });
        })
        .detach();
    }
}

impl Desktop {
    pub fn update_control(&self, cx: &Context<Self>) -> AnyElement {
        use gpui_kit::component::button::Button;
        if matches!(
            self.package_update,
            State::Disabled | State::Checking | State::Downloading | State::Restart
        ) {
            return div()
                .text_color(rgb(MUTED))
                .child(self.package_update.label())
                .into_any_element();
        }
        Button::new("check-updates")
            .small()
            .label(self.package_update.label())
            .on_click(cx.listener(|this, _, _, cx| {
                if matches!(
                    this.package_update,
                    State::Disabled | State::Checking | State::Downloading | State::Restart
                ) {
                    return;
                }
                let install = match std::mem::replace(&mut this.package_update, State::Checking) {
                    State::Offer(info) => {
                        this.package_update = State::Downloading;
                        Some(info)
                    }
                    _ => None,
                };
                State::run(install, cx);
                cx.notify();
            }))
            .into_any_element()
    }
}
