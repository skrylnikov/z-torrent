use super::*;
use crate::{library::Card, player::Sound};
use std::{cell::Cell, rc::Rc, time::Duration};

pub struct Audio {
    pub package: String,
    queue: Vec<Card>,
    index: usize,
    player: Sound,
    paused: bool,
    failed: bool,
    volume: f32,
    time: f64,
    duration: f64,
}

impl Desktop {
    pub fn start_audio(&mut self, queue: Vec<Card>, index: usize, cx: &mut Context<Self>) {
        let Some(slot) = self.slot.as_ref() else {
            return;
        };
        let Some(player) = Sound::new(&queue[index].url) else {
            return;
        };
        let volume = self.audio.as_ref().map_or(1., |a| a.volume);
        player.volume(volume);
        player.pause(false);

        self.audio = Some(Audio {
            package: slot.package.clone(),
            queue,
            index,
            player,
            paused: false,
            failed: false,
            volume,
            time: 0.,
            duration: 0.,
        });
        if !self.audio_timer {
            self.audio_timer = true;
            let executor = cx.background_executor().clone();
            cx.spawn(async move |view, cx| {
                loop {
                    executor.timer(Duration::from_millis(300)).await;
                    if !view
                        .update(cx, |this, cx| {
                            let Some(a) = &mut this.audio else {
                                this.audio_timer = false;
                                return false;
                            };
                            if !a.paused {
                                let previous = a.duration;
                                a.tick();
                                if a.duration > 0.
                                    && a.duration.is_finite()
                                    && previous != a.duration
                                {
                                    let _ = this.tx.send(Command::MediaDuration(
                                        a.queue[a.index].url.clone(),
                                        a.duration,
                                    ));
                                }
                                cx.notify();
                            }
                            true
                        })
                        .unwrap_or(false)
                    {
                        break;
                    }
                }
            })
            .detach();
        }
        cx.notify();
    }
}

fn clock(seconds: f64) -> String {
    let t = seconds as u64;
    format!("{}:{:02}", t / 60, t % 60)
}

impl Audio {
    pub fn cover(&mut self, card: &Card) {
        if let Some(item) = self.queue.iter_mut().find(|c| c.url == card.url) {
            item.cover.clone_from(&card.cover);
        }
    }

    pub fn extend(&mut self, cards: &[Card]) {
        let Some(index) = cards
            .iter()
            .position(|c| c.url == self.queue[self.index].url)
        else {
            return;
        };
        if cards.len() < self.queue.len() {
            return;
        }
        self.queue = cards.to_vec();
        self.index = index;
    }
    fn select(&mut self, index: usize) {
        let Some(card) = self.queue.get(index) else {
            return;
        };
        if let Some(player) = Sound::new(&card.url) {
            self.player = player;
            self.index = index;
            self.time = 0.;
            self.duration = 0.;
            self.failed = false;
            self.paused = false;
            self.player.volume(self.volume);
            self.player.pause(false);
        }
    }
    fn tick(&mut self) {
        match self.player.progress() {
            Err(()) => {
                self.failed = true;
                self.paused = true;
            }
            Ok(None) if self.index + 1 < self.queue.len() => self.select(self.index + 1),
            Ok(None) => {
                self.paused = true;
                self.time = self.duration;
            }
            Ok(Some((at, total))) => {
                self.time = at;
                self.duration = total;
            }
        }
    }
    fn toggle(&mut self) {
        if self.failed || (self.paused && self.player.progress().ok().flatten().is_none()) {
            self.select(self.index);
            return;
        }
        self.paused = !self.paused;
        self.player.pause(self.paused);
    }
    pub fn bar(&self, cx: &Context<Desktop>) -> Div {
        let card = &self.queue[self.index];
        let slider = |id: &'static str, value: f32, width: f32, volume: bool| {
            let bounds = Rc::new(Cell::new(Bounds::<Pixels>::default()));
            let saved = bounds.clone();
            div()
                .h(px(24.))
                .w(px(width))
                .when(!volume, |d| d.flex_1().min_w_0())
                .cursor_pointer()
                .flex()
                .items_center()
                .child(
                    div()
                        .w_full()
                        .h(px(5.))
                        .rounded_full()
                        .bg(rgb(0xd8dfe8))
                        .child(
                            div()
                                .rounded_full()
                                .h_full()
                                .bg(rgb(0x0876e2))
                                .w(relative(value.clamp(0., 1.))),
                        ),
                )
                .on_children_prepainted(move |children, _, _| {
                    if let Some(first) = children.first() {
                        saved.set(*first)
                    }
                })
                .id(id)
                .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                    let b = bounds.get();
                    if b.size.width <= px(0.) {
                        return;
                    }
                    let ratio = ((event.position().x - b.origin.x) / b.size.width).clamp(0., 1.);
                    if let Some(a) = &mut this.audio {
                        if volume {
                            a.volume = ratio;
                            a.player.volume(ratio)
                        } else if a.duration > 0. {
                            a.time = a.duration * ratio as f64;
                            a.player.seek(a.time);
                        }
                        cx.notify();
                    }
                }))
        };
        let button = |id: &'static str, label: &'static str, action: fn(&mut Audio)| {
            Button::new(id)
                .ghost()
                .small()
                .label(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(a) = &mut this.audio {
                        action(a);
                        cx.notify()
                    }
                }))
        };
        line()
            .h(px(74.))
            .w_full()
            .px_4()
            .flex_none()
            .bg(rgb(0xffffff))
            .border_t_1()
            .border_color(rgb(0xdde3ea))
            .text_color(rgb(0x202530))
            .text_size(px(12.))
            .child(
                div()
                    .size(px(44.))
                    .rounded_lg()
                    .overflow_hidden()
                    .bg(rgb(0x30536b))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when_some(card.cover.clone(), |d, c| {
                        d.child(img(c).size_full().object_fit(ObjectFit::Cover))
                    })
                    .when(card.cover.is_none(), |d| {
                        d.text_color(rgb(0xffffff)).child("♫")
                    }),
            )
            .child(
                div()
                    .w(relative(0.22))
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(card.label.clone()),
                    )
                    .child(div().text_color(rgb(MUTED)).child(if self.failed {
                        tr!("Ошибка воспроизведения", "Playback failed").into()
                    } else {
                        format!("{} / {}", self.index + 1, self.queue.len())
                    })),
            )
            .child(button("prev-audio", "|◀", |a| {
                a.select(a.index.saturating_sub(1))
            }))
            .child(button(
                "toggle-audio",
                if self.paused { "▶" } else { "Ⅱ" },
                Audio::toggle,
            ))
            .child(button("next-audio", "▶|", |a| a.select(a.index + 1)))
            .child(clock(self.time))
            .child(slider(
                "seek",
                if self.duration > 0. {
                    (self.time / self.duration) as f32
                } else {
                    0.
                },
                90.,
                false,
            ))
            .child(clock(self.duration))
            .child(
                div()
                    .text_color(rgb(MUTED))
                    .child(format!("{:.0}%", self.volume * 100.)),
            )
            .child(slider("volume", self.volume, 74., true))
            .child(
                tool(
                    "close-audio",
                    IconName::Close,
                    tr!("Закрыть плеер", "Close player"),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.audio = None;
                    cx.notify()
                })),
            )
    }
}
