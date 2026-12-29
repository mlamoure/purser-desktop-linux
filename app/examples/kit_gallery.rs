//! The kit's gallery (issue #81): every control, every kind of value and a sample table, in the
//! current desktop theme, so they can be captured and checked on each theme source (DESIGN.md
//! §7). Review-only (L68): an example, never shipped in the app.
//!
//! `cargo run --example kit_gallery`. The theme follows the desktop as the app's does;
//! `PURSER_GALLERY_DARK=1` starts dark where no desktop source says.

use gpui::{
    App, AppContext as _, Bounds, Context, FocusHandle, IntoElement, ParentElement as _, Render,
    Styled as _, TaskExt as _, Window, WindowBounds, WindowOptions, div, prelude::*, px, rems,
    size,
};
use gpui_component::Root;
use purser_desktop::appearance::{self, hsla, tokens};
use purser_desktop::commands::{self, CommandId, SelectNext, SelectPrev};
use purser_desktop::kit::controls::{self, Kind, Tone};
use purser_desktop::kit::table::{self, Column, Row, Table};
use purser_desktop::kit::{layout, values};
use purser_desktop::ui::{self, PressExt as _};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq)]
enum View {
    All,
    NotCleared,
    Upcoming,
}

#[derive(Clone, Copy, PartialEq)]
enum Status {
    All,
    Pending,
    Posted,
}

/// Settings › Agents & API's tabs, in a page as narrow as beside the docked agent panel.
const NARROW: [(u8, &str); 5] = [
    (0, "Tokens"),
    (1, "Signed-in devices"),
    (2, "Events"),
    (3, "Ask me before"),
    (4, "UI integration"),
];

#[derive(Clone, Copy, PartialEq)]
enum Series {
    Value,
    Added,
    Gain,
    Growth,
}

struct Gallery {
    view: View,
    narrow: u8,
    series: Series,
    status: Status,
    review: bool,
    voided: bool,
    open: bool,
    focused: usize,
    sort: (&'static str, bool),
    focus: FocusHandle,
}

impl Gallery {
    fn heading(&self, text: &'static str) -> impl IntoElement {
        ui::heading(text, 2, text).font_weight(gpui::FontWeight::SEMIBOLD)
    }
}

impl Render for Gallery {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens(cx);
        let buttons = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(controls::command(
                "main",
                "Add transaction",
                CommandId::AddItem,
                Kind::Main,
            ))
            .child(controls::button(
                "standard",
                "Account options…",
                Kind::Standard,
            ))
            .child(controls::button("standard-2", "Detect now", Kind::Standard))
            .child(controls::button("quiet", "Refresh", Kind::Quiet))
            .child(controls::button("more", "⋯", Kind::Quiet))
            .child(controls::button(
                "destructive",
                "End schedule…",
                Kind::Destructive,
            ))
            .child(controls::link("link", "View forecast"));
        let choices = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(controls::tabs(
                "views",
                &[
                    (View::All, "All activity"),
                    (View::NotCleared, "Not cleared"),
                    (View::Upcoming, "Upcoming"),
                ],
                self.view,
                controls::chosen(cx, |g: &mut Self, v, _, cx| {
                    g.view = v;
                    cx.notify();
                }),
            ))
            // Tabs that do not fit: whole ones, and "2 more ▾" for the rest.
            .child(div().w(px(420.0)).child(controls::tabs(
                "narrow",
                &NARROW,
                self.narrow,
                controls::chosen(cx, |g: &mut Self, v, _, cx| {
                    g.narrow = v;
                    cx.notify();
                }),
            )))
            .child(
                div()
                    .flex()
                    .gap_3()
                    .items_center()
                    .child(controls::segmented(
                        "series",
                        &[
                            (Series::Value, "Value"),
                            (Series::Added, "Starting value plus money added"),
                            (Series::Gain, "Gain"),
                            (Series::Growth, "Growth"),
                        ],
                        self.series,
                        controls::chosen(cx, |g: &mut Self, v, _, cx| {
                            g.series = v;
                            cx.notify();
                        }),
                    ))
                    .child(controls::segmented(
                        "status",
                        &[
                            (Status::All, "All"),
                            (Status::Pending, "Pending"),
                            (Status::Posted, "Posted"),
                        ],
                        self.status,
                        controls::chosen(cx, |g: &mut Self, v, _, cx| {
                            g.status = v;
                            cx.notify();
                        }),
                    )),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .child(
                        controls::toggle_chip("review", "Needs review 1", self.review).on_press(
                            ui::pressed(cx, |g: &mut Self, _, cx| {
                                g.review = !g.review;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        controls::toggle_chip("voided", "Show voided", self.voided).on_press(
                            ui::pressed(cx, |g: &mut Self, _, cx| {
                                g.voided = !g.voided;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(controls::state_pill("Active", Tone::Positive, cx))
                    .child(controls::state_pill("Paused", Tone::Warning, cx))
                    .child(controls::state_pill("Late", Tone::Negative, cx))
                    .child(controls::state_pill("Ended", Tone::Neutral, cx)),
            );

        let now = 1_766_620_000;
        let names = values::Names::new([
            ("expenses.dining", "Dining"),
            ("expenses.dining.coffee", "Coffee"),
        ]);
        let samples: Vec<(&str, &str, String)> = vec![
            ("Date", "2026-12-24", values::date("2026-12-24")),
            (
                "Date, this year",
                "2026-12-24",
                values::date_in_year("2026-12-24", 2026),
            ),
            ("Month", "2026-12", values::month("2026-12")),
            (
                "Period",
                "2026-12-01 to 2026-12-24",
                values::period("2026-12-01", "2026-12-24"),
            ),
            (
                "Time",
                "2025-12-24T22:46:40Z",
                values::local_time(now - 3600, now)
                    .or_else(|| values::time_in(now - 3600, now, &chrono::Utc))
                    .unwrap_or_default(),
            ),
            (
                "Time ago",
                "3 minutes",
                values::relative_time(now - 180, now),
            ),
            (
                "Money",
                "284704.3500",
                values::money(Some("284704.3500"), "USD"),
            ),
            (
                "Money, negative",
                "-46.3",
                values::money(Some("-46.3"), "USD"),
            ),
            ("Money, euro", "-50", values::money(Some("-50"), "EUR")),
            ("Shares", "30.0000000000", values::units("30.0000000000")),
            ("Return", "23.7807", values::return_percent("23.7807")),
            (
                "Share of a whole",
                "3073.58 of 5293.16",
                values::share_percent(Some(58), "3073.58")
                    .map(|s| s.label)
                    .unwrap_or_default(),
            ),
            (
                "Choice",
                "fifo",
                values::choice(values::LOT_METHODS, Some("fifo")),
            ),
            (
                "Choice, any",
                "when_certain",
                values::humanize("when_certain"),
            ),
            (
                "Category",
                "expenses.dining.coffee",
                names.with_parents("expenses.dining.coffee"),
            ),
            ("Change", "-3116.08", values::change("-3116.08", "November")),
            ("Missing", "", values::money(None, "USD")),
        ];
        let mut value_rows = Vec::new();
        for (ix, (kind, raw, shown)) in samples.into_iter().enumerate() {
            value_rows.push(
                Row::item(format!("value-{ix}"), format!("{kind}: {shown}"))
                    .cell(kind.to_string())
                    .cell(
                        div()
                            .font_family("monospace")
                            .text_sm()
                            .text_color(hsla(t.text_secondary))
                            .child(raw.to_string()),
                    )
                    .cell(
                        div()
                            .when(shown.starts_with('-'), |d| d.text_color(hsla(t.negative)))
                            .child(shown),
                    ),
            );
        }
        let values_table = Table::new(
            "values",
            "Every kind of value",
            vec![
                Column::words("kind", "Kind", rems(12.)),
                Column::words("server", "The server sends", rems(16.)),
                Column::fill("shown", "Shown"),
            ],
        )
        .rows(value_rows)
        .end_width(rems(0.))
        .render(window, cx);

        // A sample table: a group with its subtotal, a row open in place with its children, a
        // total, the focused row, the ⋯ at each row's end, sorting by Amount.
        let open = self.open;
        let lines: Vec<(&str, usize, Option<bool>, &str, &str)> = {
            let mut l = vec![("Spending", 0, None, "", "5293.16")];
            l.push(("Housing", 0, Some(open), "58", "3073.58"));
            if open {
                l.push(("Housing (not in a sub-category)", 1, None, "43", "2300.00"));
                l.push(("Mortgage interest", 1, None, "15", "773.58"));
            }
            l.push(("Travel", 0, Some(false), "24", "1286.51"));
            l.push(("Groceries", 0, None, "5", "251.35"));
            l
        };
        let n = lines.len();
        let mut rows = Vec::new();
        for (ix, (name, depth, disclosure, share, amount)) in lines.into_iter().enumerate() {
            let row = if ix == 0 {
                Row::group(
                    "group",
                    format!("{name}, {}", values::money(Some(amount), "USD")),
                )
                .cell(name.to_string())
                .cell(div())
                .cell(div())
                .cell(values::money(Some(amount), "USD"))
            } else {
                Row::item(format!("r{ix}"), format!("{name}, {share}%"))
                    .depth(depth)
                    .open(disclosure)
                    .cell(name.to_string())
                    .cell(table::share_bar(share.parse().unwrap_or(0), cx))
                    .cell(format!("{share}%"))
                    .cell(values::money(Some(amount), "USD"))
                    .end(controls::button(format!("more-{ix}"), "⋯", Kind::Quiet))
            };
            let row = row
                .on_press(Rc::new(ui::pressed(cx, move |g: &mut Self, w, cx| {
                    w.focus(&g.focus, cx);
                    g.focused = ix;
                    cx.notify();
                })))
                .on_toggle(Rc::new(ui::pressed(cx, |g: &mut Self, _, cx| {
                    g.open = !g.open;
                    cx.notify();
                })));
            rows.push(row);
        }
        rows.push(
            Row::total("total", "Total, $5,293.16")
                .cell("Total")
                .cell(div())
                .cell(div())
                .cell(values::money(Some("5293.16"), "USD")),
        );
        let sample = Table::new(
            "sample",
            "Spending by category",
            vec![
                Column::words("category", "Category", rems(18.)),
                Column::fill("bar", ""),
                Column::number("share", "Share", rems(4.)),
                Column::amount("amount", "Amount").sortable(),
            ],
        )
        .rows(rows)
        .focused(Some(self.focused))
        .track_focus(&self.focus)
        .sort(
            Some(self.sort),
            controls::chosen(cx, |g: &mut Self, key, _, cx| {
                g.sort = (key, if g.sort.0 == key { !g.sort.1 } else { true });
                cx.notify();
            }),
        )
        .end_width(rems(2.5))
        .render(window, cx)
        .on_action(cx.listener(move |g, _: &SelectNext, _, cx| {
            g.focused = table::moved(g.focused, 1, n + 1);
            cx.notify();
        }))
        .on_action(cx.listener(move |g, _: &SelectPrev, _, cx| {
            g.focused = table::moved(g.focused, -1, n + 1);
            cx.notify();
        }));
        let empty = Table::new(
            "empty",
            "Payees",
            vec![
                Column::fill("payee", "Payee"),
                Column::amount("amount", "Amount"),
            ],
        )
        .empty("No spending in this period.")
        .end_width(rems(0.))
        .render(window, cx);

        layout::page("gallery")
            .bg(hsla(t.surface))
            .text_color(hsla(t.text))
            .overflow_y_scroll()
            .child(ui::heading("title", 1, "Kit gallery").text_xl())
            .child(
                div()
                    .text_sm()
                    .text_color(hsla(t.text_secondary))
                    .child(appearance::Appearance::global(cx).theme.summary()),
            )
            .child(self.heading("Buttons"))
            .child(buttons)
            .child(self.heading("Choices and states"))
            .child(choices)
            .child(self.heading("Values"))
            .child(layout::reading().child(values_table))
            .child(self.heading("Table"))
            .child(sample)
            .child(self.heading("An empty table"))
            .child(layout::reading().child(empty))
    }
}

fn main() {
    gpui_platform::application()
        .with_assets(gpui_kit_assets::AllAssets)
        .run(|cx: &mut App| {
            gpui_component::init(cx);
            let bindings = commands::key_bindings(cx);
            cx.bind_keys(bindings);
            let dark = std::env::var_os("PURSER_GALLERY_DARK").is_some();
            appearance::init(dark, true, cx);
            let bounds = Bounds::centered(None, size(px(1200.0), px(1000.0)), cx);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    // The app's own id, so the review tooling finds the window as it finds the app's.
                    app_id: Some(purser_desktop::APP_ID.into()),
                    ..Default::default()
                },
                |window, cx| {
                    let gallery = cx.new(|cx| Gallery {
                        view: View::All,
                        narrow: 0,
                        series: Series::Value,
                        status: Status::Pending,
                        review: true,
                        voided: false,
                        open: true,
                        focused: 2,
                        sort: ("amount", true),
                        focus: cx.focus_handle().tab_stop(true),
                    });
                    cx.new(|cx| Root::new(gallery, window, cx))
                },
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}
