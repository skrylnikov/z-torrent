use super::*;

pub fn ratio([down, up]: [u64; 2]) -> String {
    match (down, up) {
        (0, 0) => "—".into(),
        (0, _) => "∞".into(),
        _ => format!("{:.2}", up as f64 / down as f64),
    }
}

pub fn view(state: &Snapshot, accent: u32) -> impl IntoElement {
    let (totals, samples) = &state.statistics;
    let card = || div().rounded_xl().bg(rgb(0xf5f7fa)).p_4();
    let value = |s: String| {
        div()
            .text_size(px(20.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(s)
    };
    div()
        .id("statistics")
        .flex_1()
        .h_full()
        .overflow_y_scroll()
        .bg(rgb(0xffffff))
        .rounded_xl()
        .p_5()
        .child(value("Статистика".into()))
        .child(
            line().mt_4().children(
                [
                    ("Скачано", bytes(totals[0])),
                    ("Отдано", bytes(totals[1])),
                    ("Рейтинг", ratio(*totals)),
                ]
                .into_iter()
                .map(|(label, n)| card().flex_1().child(label).child(value(n))),
            ),
        )
        .child(
            div()
                .mt_2()
                .text_color(rgb(MUTED))
                .child("За всё время · Рейтинг равен отношению отданного к скачанному"),
        )
        .children(
            [(accent, "↓ Загрузка"), (0x108469, "↑ Раздача")]
                .into_iter()
                .enumerate()
                .map(|(i, (color, label))| {
                    let peak = samples.iter().map(|v| v[i]).max().unwrap_or_default();
                    let now = samples.last().map_or(0, |v| v[i]);
                    card()
                        .mt_4()
                        .child(
                            div()
                                .text_color(rgb(color))
                                .child(label)
                                .child(value(format!("{}/с", bytes(now)))),
                        )
                        .child(
                            div()
                                .mt_3()
                                .h(px(100.))
                                .flex()
                                .items_end()
                                .justify_end()
                                .border_b_1()
                                .border_color(rgb(0xdce3ec))
                                .children(samples.iter().map(|v| {
                                    div()
                                        .w(relative(1. / 60.))
                                        .px(px(1.))
                                        .h(relative(v[i] as f32 / peak.max(1) as f32))
                                        .child(div().size_full().rounded_sm().bg(rgb(color)))
                                })),
                        )
                        .child(
                            line()
                                .mt_2()
                                .justify_between()
                                .text_color(rgb(MUTED))
                                .child("60 с назад")
                                .child(format!("Пик {}/с", bytes(peak)))
                                .child("Сейчас"),
                        )
                }),
        )
}
