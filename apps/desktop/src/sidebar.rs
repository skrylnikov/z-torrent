use super::*;

impl Desktop {
    pub(super) fn search_box(&self, cx: &Context<Self>) -> Div {
        div()
            .bg(rgba(0xffffff99))
            .rounded_full()
            .px_2()
            .h(px(30.))
            .flex()
            .items_center()
            .border_1()
            .border_color(rgba(0x24375418))
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                if this.search.read(cx).focus_handle(cx).is_focused(window) {
                    window.blur(cx);
                }
            }))
            .child(
                Input::new(&self.search)
                    .small()
                    .appearance(false)
                    .flex_1()
                    .min_w_0()
                    .prefix(icon(IconName::Search, MUTED))
                    .cleanable(true),
            )
    }
    pub(super) fn sidebar(&self, state: &Snapshot, expanded: f32, cx: &Context<Self>) -> Div {
        let slots = &state.extensions.sidebar;
        let labels = ((expanded - 0.74) / 0.26).clamp(0., 1.);
        let compact = expanded < 0.5;
        let inset = px(12.5 - 0.5 * expanded);
        div()
            .w(px(88. + 98. * expanded))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .px(px(23. - 11. * expanded))
            .pb_4()
            .gap_1()
            .child(drag().h(px(39.)))
            .when(expanded > 0., |d| {
                d.child(
                    div()
                        .flex_none()
                        .h(px(68. * expanded))
                        .overflow_hidden()
                        .opacity(labels)
                        .when(!compact, |d| {
                            d.child(div().w(px(162.)).child(self.search_box(cx)))
                        })
                        .child(
                            div()
                                .mt_3()
                                .px_3()
                                .whitespace_nowrap()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(MUTED))
                                .child("Z-Torrent"),
                        ),
                )
            })
            .children(filters().into_iter().enumerate().map(|(i, label)| {
                let count = state.counts.get(i).copied();
                let selected = !self.preferences && self.slot.is_none() && self.filter == i;
                line()
                    .id(("filter", i))
                    .when(self.collapsed, |d| {
                        d.tooltip(move |window, cx| {
                            Tooltip::new(
                                count.map_or_else(
                                    || label.to_string(),
                                    |n| format!("{label} · {n}"),
                                ),
                            )
                            .build(window, cx)
                        })
                    })
                    .px(inset)
                    .h(px(40. - 6. * expanded))
                    .overflow_hidden()
                    .gap_2()
                    .rounded_lg()
                    .cursor_pointer()
                    .when(selected, |d| {
                        d.bg(rgba((self.prefs.accent << 8) | 0x32))
                            .hover(|d| d.bg(rgba((self.prefs.accent << 8) | 0x4a)))
                    })
                    .when(!selected, |d| d.hover(|d| d.bg(rgba(0x18233821))))
                    .when(i == 4, |d| {
                        d.child(div().flex().items_end().w(px(17.)).gap(px(2.)).children(
                            [6., 11., 16.].map(|h| {
                                div()
                                    .w(px(4.))
                                    .h(px(h))
                                    .rounded_sm()
                                    .bg(rgb(self.prefs.accent))
                            }),
                        ))
                    })
                    .when(i == 5, |d| {
                        d.child(icon(IconName::Search, self.prefs.accent))
                    })
                    .when(i < 4, |d| {
                        d.child(icon(
                            [
                                IconName::Inbox,
                                IconName::ArrowDown,
                                IconName::ArrowUp,
                                IconName::Pause,
                            ][i]
                                .clone(),
                            self.prefs.accent,
                        ))
                    })
                    .when(labels > 0., |d| {
                        d.child(
                            line()
                                .flex_1()
                                .min_w_0()
                                .gap_1()
                                .opacity(labels)
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .flex_1()
                                        .whitespace_nowrap()
                                        .child(label),
                                )
                                .child(
                                    div()
                                        .text_color(rgb(MUTED))
                                        .opacity(labels * labels)
                                        .child(count.map(|n| n.to_string()).unwrap_or_default()),
                                ),
                        )
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.slot = None;
                        this.cards.clear();
                        this.section_panel = None;
                        this.preferences = false;
                        this.filter = i;
                        let query = this.search.read(cx).value().trim().to_lowercase();
                        let _ = this.tx.send(Command::SearchCatalog(query, i == 5));
                        cx.notify()
                    }))
            }))
            .child(
                div()
                    .id("extension-slots")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(slots.iter().cloned().enumerate().map(|(i, slot)| {
                        let selected = !self.preferences && self.slot.as_ref() == Some(&slot);
                        let title = slot.title().to_string();
                        let hint = title.clone();
                        line()
                            .id(("section", i))
                            .px(inset)
                            .h(px(40. - 6. * expanded))
                            .gap_2()
                            .rounded_lg()
                            .cursor_pointer()
                            .tooltip(move |w, c| Tooltip::new(hint.clone()).build(w, c))
                            .when(selected, |d| d.bg(rgba((self.prefs.accent << 8) | 0x32)))
                            .hover(|d| d.bg(rgba(0x18233821)))
                            .child(
                                Icon::new(slot.glyph())
                                    .with_size(px(17.))
                                    .text_color(rgb(self.prefs.accent)),
                            )
                            .when(labels > 0., |d| {
                                d.child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .opacity(labels)
                                        .child(title),
                                )
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_section(slot.clone(), 0, cx)
                            }))
                    })),
            )
            .child(
                line()
                    .id("preferences")
                    .px(inset)
                    .h(px(40. - 8. * expanded))
                    .overflow_hidden()
                    .rounded_lg()
                    .gap_2()
                    .cursor_pointer()
                    .when(self.preferences, |d| {
                        d.bg(rgba((self.prefs.accent << 8) | 0x32))
                    })
                    .hover(|d| d.bg(rgba(0x18233821)))
                    .tooltip(|w, c| Tooltip::new(tr!("Настройки", "Settings")).build(w, c))
                    .child(icon(IconName::Settings, self.prefs.accent))
                    .when(labels > 0., |d| {
                        d.child(
                            div()
                                .opacity(labels)
                                .whitespace_nowrap()
                                .child(tr!("Настройки", "Settings")),
                        )
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.preferences = !this.preferences;
                        if this.preferences {
                            this.startup = system::startup();
                        }
                        cx.notify()
                    })),
            )
            .child(
                line()
                    .id("folder")
                    .when(self.collapsed, |d| {
                        d.tooltip(|window, cx| {
                            Tooltip::new(tr!("Папка загрузок", "Download folder")).build(window, cx)
                        })
                    })
                    .px(inset)
                    .h(px(40. - 8. * expanded))
                    .overflow_hidden()
                    .rounded_lg()
                    .gap_2()
                    .cursor_pointer()
                    .hover(|d| d.bg(rgba(0x18233821)))
                    .child(icon(IconName::Folder, self.prefs.accent))
                    .when(labels > 0., |d| {
                        d.child(
                            div()
                                .opacity(labels)
                                .whitespace_nowrap()
                                .child(tr!("Папка загрузок", "Download folder")),
                        )
                    })
                    .on_click(
                        cx.listener(|this, _, _, cx| cx.open_with_system(&this.prefs.downloads)),
                    ),
            )
    }
}
