//! A holding's lots (the web's `LotsTable`, `ClosedLots`, `Realized` and `LotDrawer`): one table
//! of its open lots with their total and the shares in no lot, "Show closed lots" for the
//! broker's closed lots, the lot's details beside the table, and its realized gains this year.
use super::render::*;
use super::*;
use crate::commands::{
    CopyRows, OpenItem, OpenMenu, SelectFirst, SelectLast, SelectNext, SelectPrev,
};
use crate::kit::controls::{self, Kind as ButtonKind, Tone};
use crate::kit::menu::{At, Item};
use crate::kit::sheet::Sheet;
use crate::kit::table::{Align, Column, Row, Table, Width};
use crate::kit::values as v;
use crate::ui::{self, PressExt as _};
use gpui::{
    AnyElement, Div, IntoElement, ParentElement as _, SharedString, Styled as _, div, rems,
};
use gpui_component::Disableable as _;
use holding::{section, tile};
use menus::Entry;
use words::{gain, money, muted, s};

/// The change request a feed holding with no lots opens (the web's `CAPTURE_REQUEST`).
pub(super) const CAPTURE_REQUEST: &str =
    "Capture this holding's lots from my broker's lot list (upsert_lots).";

impl InvestmentsPage {
    /// The lots of the holding page's position, open first.
    fn lot_rows(&self) -> &[Value] {
        self.reads
            .get(data::Read::Lots)
            .map(|p| rows(&p["lots"]))
            .unwrap_or_default()
    }

    /// The lot the agent is asked about (`lotAnchor`): a lot of an account's holding, or with
    /// no lot its shares in no lot.
    pub(super) fn lot_anchor(&self, lot: Option<&Value>, label: String) -> Option<Anchor> {
        use crate::agent::api::ApiAnchor;
        let (id, sym) = (account(&self.route)?, symbol(&self.route)?);
        let mut fields = serde_json::Map::new();
        fields.insert("account_id".into(), json!(id));
        fields.insert("symbol".into(), json!(sym));
        if let Some(lot) = lot.and_then(|l| l["id"].as_str()) {
            fields.insert("lot_id".into(), json!(lot));
        }
        if let Some(b) = self
            .view
            .benchmark
            .split(',')
            .next()
            .map(str::trim)
            .filter(|b| !b.is_empty())
        {
            fields.insert(
                "benchmark".into(),
                if b == "none" { json!([]) } else { json!([b]) },
            );
        }
        Some(Anchor {
            label: label.clone(),
            api: ApiAnchor::Lot {
                label: Some(label),
                fields,
            },
        })
    }

    fn lot_label(&self, lot: &Value) -> String {
        format!(
            "Lot · {} · {}",
            symbol(&self.route).unwrap_or_default(),
            v::date(s(lot, "acquired_on"))
        )
    }

    fn lot_entries(&self, lot: &Value) -> Vec<Item<Entry>> {
        let id = s(lot, "id").to_string();
        vec![
            Item::new(Entry::LotDetails(id.clone()), "details", "Lot details").key("Enter"),
            Item::new(
                Entry::Plan(format!("/lots/{}", segment(&id))),
                "plan",
                "Name the plan…",
            ),
            Item::new(Entry::Ask, "ask", "Ask about this lot…")
                .key("a")
                .group(),
            Item::new(Entry::Copy, "copy", "Copy").key("Ctrl+C"),
        ]
    }

    /// A lot row as text, in the table's order.
    pub(super) fn lot_text(&self, lot: &Value, cx: &App) -> String {
        let currency = self.currency(cx);
        [
            v::date(s(lot, "acquired_on")),
            words::shares(&lot["remaining"]),
            money(&lot["current_basis_per_share"], &currency),
            money(&lot["remaining_basis"], &currency),
            money(&lot["market_value"], &currency),
            money(&lot["unrealized_gain"], &currency),
            words::rate(&lot["total_return"], true),
            words::rate(&lot["benchmark_return"], true),
            words::term(s(lot, "term")).to_string(),
        ]
        .join("\t")
    }

    fn lot_menu(&mut self, ix: usize, at: Option<At>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(lot) = self.lot_rows().get(ix).cloned() else {
            return;
        };
        self.holding.lot_row = ix;
        let at = at.unwrap_or_else(|| self.below(&format!("lot-more-{ix}"), window));
        let label = format!(
            "More actions for the lot of {}",
            v::date(s(&lot, "acquired_on"))
        );
        let items = self.lot_entries(&lot);
        self.open_menu(items, at, "row-menu", label, window, cx);
    }

    fn open_focused_lot(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(lot) = self.lot_rows().get(self.holding.lot_row).cloned() else {
            return;
        };
        if let Some(kind) = agent_panel::take_pick(cx) {
            if let Some(anchor) = self.lot_anchor(Some(&lot), self.lot_label(&lot)) {
                agent_panel::ask(kind, vec![anchor], window, cx);
            }
            return;
        }
        self.open_lot(s(&lot, "id").to_string(), window, cx);
    }

    fn move_lot(&mut self, by: isize, to: Option<bool>, cx: &mut Context<Self>) {
        let n = self.lot_rows().len();
        self.holding.lot_row = match to {
            Some(false) => 0,
            Some(true) => n.saturating_sub(1),
            None => crate::kit::table::moved(self.holding.lot_row, by, n),
        };
        cx.notify();
    }

    /// The Lots section of the holding page.
    pub(super) fn lots_section(
        &mut self,
        sym: &str,
        position: Option<&Value>,
        acct: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let currency = self.currency(cx);
        let Some(_) = position else {
            // A feed holding before any lot is captured: one line, the broker's lot file to
            // import, and a change request to the agent naming the capture.
            let mut actions = div().flex().gap_2();
            if acct["closed"] != true {
                actions = actions.child(ui::tagged(
                    "lots-import",
                    controls::button("lots-import", "Import lots…", ButtonKind::Standard).on_press(
                        ui::pressed(cx, |p, w, cx| p.choose(Entry::ImportLots, w, cx)),
                    ),
                ));
            }
            let sym = sym.to_string();
            actions = actions.child(ui::tagged(
                "lots-ask",
                controls::button("lots-ask", "Ask the agent…", ButtonKind::Standard).on_press(
                    ui::pressed(cx, move |p, w, cx| {
                        if let Some(anchor) = p.holding_anchor(&sym) {
                            crate::shell::compose_with_text(
                                crate::agent::api::Mode::Change,
                                vec![anchor],
                                CAPTURE_REQUEST.into(),
                                w,
                                cx,
                            );
                        }
                    }),
                ),
            ));
            return section("Lots", Some("No lots yet.".into()), cx).child(actions);
        };
        let page = self.reads.get(data::Read::Lots).cloned();
        let Some(page) = page else {
            let words = if self.reads.failed(data::Read::Lots).is_some() {
                "Could not load the lots."
            } else {
                "Loading the lots…"
            };
            return section("Lots", None, cx).child(muted(words, cx));
        };
        let summary = &page["summary"];
        let open = summary["open_lots"].as_i64().unwrap_or_default();
        let mut sub = format!(
            "{} open {}, oldest first",
            open,
            if open == 1 { "lot" } else { "lots" }
        );
        if let Some(day) = summary["capture"]["as_of"].as_str() {
            sub.push_str(&format!(
                " · broker's lot list captured {} ({})",
                v::date(day),
                s(&summary["capture"], "completeness")
            ));
        }
        let show = self.holding.show_closed;
        let mut head = section("Lots", Some(sub), cx);
        head = head.child(div().flex().justify_end().mt(rems(-2.25)).child(ui::tagged(
            "lots-show-closed",
            controls::toggle_chip("lots-show-closed", "Show closed lots", show).on_press(
                ui::pressed(cx, |p, _, cx| {
                    p.holding.show_closed = !p.holding.show_closed;
                    p.holding.lot_cursor.clear();
                    p.watch_lots(cx);
                    cx.notify();
                }),
            ),
        )));
        let bench = page["benchmark"]["symbol"]
            .as_str()
            .or(page["benchmark"].as_str())
            .map(|b| b.to_string())
            .unwrap_or_else(|| "Benchmark".into());
        // A narrow page drops the benchmark, then the return and the cost a share; nothing is
        // cut off (§17.4 "Layout").
        let width = self.page_width(window);
        let wide = width >= 76.;
        let middle = width >= 66.;
        let roomy = width >= 52.;
        // Below 46 rem the term rides under the date instead of a column of its own.
        let termed = width >= 46.;
        let mut columns = vec![
            Column::fill("acquired", "Acquired"),
            Column::number("shares", "Shares", rems(5.)),
        ];
        if middle {
            columns.push(Column::amount("cost", "Cost / share"));
        }
        if roomy {
            columns.push(Column::balance("basis", "Cost basis"));
        }
        columns.extend([
            Column::balance("value", "Value"),
            Column::balance("gain", "Unrealized gain"),
        ]);
        if middle {
            columns.push(Column::number("return", "Total return", rems(6.5)));
        }
        if wide {
            columns.push(Column::number("benchmark", bench, rems(6.5)));
        }
        if termed {
            columns.push(Column::new(
                "term",
                "Term",
                Width::Fixed(rems(6.5)),
                Align::Start,
            ));
        }
        let crypto = page["position"]["kind"] == "crypto";
        let lots = rows(&page["lots"]).to_vec();
        let focused = self.holding.lot_row.min(lots.len().saturating_sub(1));
        let mut list = Vec::new();
        for (ix, lot) in lots.iter().enumerate() {
            let mut first = div()
                .flex()
                .flex_col()
                .child(v::date(s(lot, "acquired_on")));
            let mut origin = vec![];
            if s(lot, "acquisition") != "unknown" && !s(lot, "acquisition").is_empty() {
                origin.push(words::acquisition(s(lot, "acquisition")).to_string());
            }
            if let Some(p) = lot["plan"].as_str() {
                origin.push(p.to_string());
            }
            if !termed {
                origin.insert(
                    0,
                    match lot["long_on"].as_str() {
                        Some(d) => format!("{}, long {}", words::term(s(lot, "term")), v::date(d)),
                        None => words::term(s(lot, "term")).to_string(),
                    },
                );
            }
            if !origin.is_empty() {
                first = first.child(
                    div()
                        .text_xs()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(muted(origin.join(" · "), cx)),
                );
            }
            let mut shares = div()
                .flex()
                .flex_col()
                .items_end()
                .child(words::shares(&lot["remaining"]));
            if let Some(opened) = lot["opened_quantity"].as_str()
                && v::units(opened) != words::shares(&lot["remaining"])
            {
                shares = shares.child(
                    div()
                        .text_xs()
                        .child(muted(format!("of {} acquired", v::units(opened)), cx)),
                );
            }
            let mut term = div()
                .flex()
                .flex_col()
                .items_start()
                .child(controls::state_pill(
                    words::term(s(lot, "term")),
                    Tone::Neutral,
                    cx,
                ));
            if let Some(d) = lot["long_on"].as_str() {
                term = term.child(
                    div()
                        .text_xs()
                        .child(muted(format!("long {}", v::date(d)), cx)),
                );
            }
            let rate = |r: &Value, cx: &App| match r["value"].as_str() {
                Some(x) => words::toned(words::rate(r, true), Some(x), cx),
                None => muted(v::MISSING, cx),
            };
            let label = format!(
                "Lot of {}, {} shares, {}",
                v::date(s(lot, "acquired_on")),
                words::shares(&lot["remaining"]),
                money(&lot["market_value"], &currency)
            );
            let mut row = Row::item(format!("lot-{ix}"), label)
                .cell(first)
                .cell(shares)
                .when(middle, |r| {
                    r.cell(words::price(
                        &lot["current_basis_per_share"],
                        &currency,
                        crypto,
                    ))
                })
                .when(roomy, |r| r.cell(money(&lot["remaining_basis"], &currency)))
                .cell(money(&lot["market_value"], &currency))
                .cell(gain(&lot["unrealized_gain"], None, &currency, cx))
                .when(middle, |r| r.cell(rate(&lot["total_return"], cx)))
                .when(wide, |r| r.cell(rate(&lot["benchmark_return"], cx)))
                .when(termed, |r| r.cell(term))
                .on_press(Rc::new(ui::pressed(cx, move |p, w, cx| {
                    w.focus(&p.lots_focus, cx);
                    p.holding.lot_row = ix;
                    cx.notify();
                })));
            let label = format!(
                "More actions for the lot of {}",
                v::date(s(lot, "acquired_on"))
            );
            let place = format!("lot-more-{ix}");
            row = row.end(
                self.places.track(
                    place.clone(),
                    controls::button(SharedString::from(place.clone()), "⋯", ButtonKind::Quiet)
                        .accessibility_label(label)
                        .on_press(ui::pressed(cx, move |p, w, cx| {
                            let at = p.below(&place, w);
                            p.lot_menu(ix, Some(at), w, cx)
                        })),
                ),
            );
            list.push(row);
        }
        let unallocated = summary["unallocated_quantity"].as_str().unwrap_or("0");
        if v::sign(unallocated) > 0 {
            list.push(
                Row::item(
                    "not-in-lot",
                    format!("{sym} not in a lot, {} shares", v::units(unallocated)),
                )
                .cell(muted("Not in a lot", cx))
                .cell(v::units(unallocated))
                .when(middle, |r| r.cell(muted(v::MISSING, cx)))
                .when(roomy, |r| r.cell(muted(v::MISSING, cx)))
                .cell(money(&page["unallocated_value"], &currency))
                .cell(muted(v::MISSING, cx))
                .when(middle, |r| r.cell(muted(v::MISSING, cx)))
                .when(wide, |r| r.cell(muted(v::MISSING, cx)))
                .when(termed, |r| r.cell(div())),
            );
        }
        // The Total adds up the rows above: the holding's figures, which the shares not in a lot
        // complete; beyond the feed's count, the lots' own (#1324).
        let over = summary["over_count"]
            .as_str()
            .is_some_and(|o| v::sign(o) > 0);
        let total = if over {
            &page["lots_total"]
        } else {
            &page["position"]
        };
        list.push(
            Row::total(
                "lots-total",
                format!(
                    "Total, {} shares, {}",
                    words::shares(&total["quantity"]),
                    money(&total["market_value"], &currency)
                ),
            )
            .cell("Total")
            .cell(words::shares(&total["quantity"]))
            .when(middle, |r| r.cell(div()))
            .when(roomy, |r| r.cell(money(&total["cost_basis"], &currency)))
            .cell(money(&total["market_value"], &currency))
            .cell(gain(&total["unrealized_gain"], None, &currency, cx))
            .when(middle, |r| r.cell(div()))
            .when(wide, |r| r.cell(div()))
            .when(termed, |r| r.cell(div())),
        );
        let table = Table::new("holding-lots", "Lots", columns)
            .rows(list)
            .focused((!lots.is_empty()).then_some(focused))
            .track_focus(&self.lots_focus)
            .end_width(rems(2.5))
            .row_selector("lots-row")
            .empty("No open lots.")
            .render(window, cx)
            .on_action(cx.listener(|p, _: &SelectNext, _, cx| p.move_lot(1, None, cx)))
            .on_action(cx.listener(|p, _: &SelectPrev, _, cx| p.move_lot(-1, None, cx)))
            .on_action(cx.listener(|p, _: &SelectFirst, _, cx| p.move_lot(0, Some(false), cx)))
            .on_action(cx.listener(|p, _: &SelectLast, _, cx| p.move_lot(0, Some(true), cx)))
            .on_action(cx.listener(|p, _: &OpenItem, w, cx| p.open_focused_lot(w, cx)))
            .on_action(cx.listener(|p, _: &OpenMenu, w, cx| {
                let ix = p.holding.lot_row;
                p.lot_menu(ix, None, w, cx)
            }))
            .on_action(cx.listener(|p, _: &CopyRows, w, cx| {
                if let Some(text) = p.focused_text(w, cx) {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                }
            }))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(|p, e: &gpui::MouseDownEvent, w, cx| {
                    w.focus(&p.lots_focus, cx);
                    let ix = p.holding.lot_row;
                    p.lot_menu(ix, Some(At::Pointer(e.position)), w, cx);
                    cx.stop_propagation();
                }),
            );
        let mut out = head.child(table);
        if over {
            let provider = acct["feed_provider"]
                .as_str()
                .map(crate::accounts::provider_name)
                .unwrap_or_else(|| "the feed".into());
            out = out.child(div().text_sm().child(format!(
                "Lots hold {} more shares than {provider} reports: a sale not yet captured.",
                words::shares(&summary["over_count"])
            )));
        }
        if show && !rows(&page["closed"]).is_empty() {
            out = out.child(self.closed_lots(
                rows(&page["closed"]),
                acct["closed"] == true,
                window,
                cx,
            ));
        }
        let more = page["next_cursor"].is_string();
        if more || !self.holding.lot_cursor.is_empty() {
            let next = page["next_cursor"].as_str().map(str::to_owned);
            out = out.child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(ui::tagged(
                        "lots-previous",
                        controls::button("lots-previous", "Previous lots", ButtonKind::Standard)
                            .disabled(self.holding.lot_cursor.is_empty())
                            .on_press(ui::pressed(cx, |p, _, cx| {
                                if p.holding.lot_cursor.pop().is_some() {
                                    p.watch_lots(cx);
                                }
                            })),
                    ))
                    .child(ui::tagged(
                        "lots-next",
                        controls::button("lots-next", "Next lots", ButtonKind::Standard)
                            .disabled(!more)
                            .on_press(ui::pressed(cx, move |p, _, cx| {
                                if let Some(c) = &next {
                                    p.holding.lot_cursor.push(c.clone());
                                    p.watch_lots(cx);
                                }
                            })),
                    )),
            );
        }
        if let Some(r) = self.reads.get(data::Read::Realized)
            && r["sales"].as_i64().unwrap_or_default() > 0
        {
            out = out.child(realized_line(r, &currency, cx));
        }
        out
    }

    /// The broker's closed lots with no lot of Purser's (#1324): Void behind a question; a
    /// voided one stays, read-only; nothing is voided on a closed account.
    fn closed_lots(
        &self,
        closed: &[Value],
        read_only: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let currency = self.currency(cx);
        let columns = vec![
            Column::date("acquired", "Acquired"),
            Column::date("sold", "Sold"),
            Column::number("shares", "Shares", rems(7.)),
            Column::balance("basis", "Cost basis"),
            Column::balance("proceeds", "Proceeds"),
            Column::balance("gain", "Realized gain"),
            Column::number("term", "Term", rems(4.5)),
            Column::amount("wash", "Wash sale"),
        ];
        let mut list = vec![];
        for (ix, row) in closed.iter().enumerate() {
            let acquired = v::date(row["acquired_on"].as_str().unwrap_or(s(row, "disposed_on")));
            let mut r = Row::item(
                format!("closed-{ix}"),
                format!(
                    "Closed lot acquired {acquired}, sold {}, {} shares",
                    v::date(s(row, "disposed_on")),
                    words::shares(&row["quantity"])
                ),
            )
            .cell(acquired.clone())
            .cell(v::date(s(row, "disposed_on")))
            .cell(words::shares(&row["quantity"]))
            .cell(money(&row["cost_basis"], &currency))
            .cell(if row["proceeds"].is_null() {
                muted("no sale", cx)
            } else {
                div()
                    .child(money(&row["proceeds"], &currency))
                    .into_any_element()
            })
            .cell(gain(&row["realized_gain"], None, &currency, cx))
            .cell(match row["term"].as_str() {
                Some(t) => {
                    controls::state_pill(words::term(t), Tone::Neutral, cx).into_any_element()
                }
                None => muted(v::MISSING, cx),
            })
            .cell(money(&row["wash_sale_adjustment"], &currency));
            if row["voided"] == true {
                r = r.end(controls::state_pill("Voided", Tone::Neutral, cx));
            } else if !read_only {
                let what = format!("acquired {acquired}");
                let items = vec![
                    Item::new(Entry::Void(s(row, "id").to_string(), what), "void", "Void…")
                        .destructive(),
                ];
                let place = format!("closed-more-{ix}");
                let label = format!("More actions for the closed lot acquired {acquired}");
                r = r.end(
                    self.places.track(
                        place.clone(),
                        controls::button(SharedString::from(place.clone()), "⋯", ButtonKind::Quiet)
                            .accessibility_label(label.clone())
                            .on_press(ui::pressed(cx, move |p, w, cx| {
                                let at = p.below(&place, w);
                                p.open_menu(items.clone(), at, "row-menu", label.clone(), w, cx)
                            })),
                    ),
                );
            }
            list.push(r);
        }
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("Closed lots from your broker"),
            )
            .child(
                Table::new("closed-lots", "Closed lots", columns)
                    .rows(list)
                    .end_width(rems(4.5))
                    .render(window, cx),
            )
    }

    /// The lot's details beside the table (the web's `LotDrawer`).
    pub(super) fn lot_sheet(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.holding.lot_open.as_ref()?;
        let currency = self.currency(cx);
        let sym = symbol(&self.route).unwrap_or_default().to_string();
        let acct_name = self.account_name(cx);
        let lot = self.reads.get(data::Read::Lot).cloned();
        let title = lot
            .as_ref()
            .map(|l| format!("Lot acquired {}", v::date(s(l, "acquired_on"))))
            .unwrap_or_else(|| "Lot details".into());
        let mut sheet = Sheet::new("lot-details", title)
            .context(format!("{sym} · {acct_name}"))
            .focus(&self.sheet_focus)
            .cancel_label("Close")
            .on_cancel(ui::pressed(cx, |p, w, cx| p.close_lot(w, cx)))
            .over_page();
        let Some(lot) = lot else {
            let words = if self.reads.failed(data::Read::Lot).is_some() {
                "Could not load the lot."
            } else {
                "Loading the lot…"
            };
            return Some(sheet.child(muted(words, cx)).render(cx).into_any_element());
        };
        let mut origin = vec![];
        if s(&lot, "acquisition") != "unknown" && !s(&lot, "acquisition").is_empty() {
            origin.push(words::acquisition(s(&lot, "acquisition")).to_string());
        }
        if let Some(p) = lot["plan"].as_str() {
            origin.push(p.to_string());
        }
        origin.push(match lot["long_on"].as_str() {
            Some(d) => format!("{} · long {}", words::term(s(&lot, "term")), v::date(d)),
            None => words::term(s(&lot, "term")).to_string(),
        });
        sheet = sheet.subtitle(origin.join(" · "));
        let mut tiles = div().flex().flex_wrap().gap_2();
        tiles = tiles
            .child(tile(
                "Shares left",
                div().child(words::shares(&lot["remaining"])),
                lot["opened_quantity"]
                    .as_str()
                    .map(|q| format!("of {} acquired", v::units(q))),
                cx,
            ))
            .child(tile(
                "Cost basis left",
                div().child(money(&lot["remaining_basis"], &currency)),
                lot["current_basis_per_share"].as_str().map(|_| {
                    format!(
                        "{} a share",
                        money(&lot["current_basis_per_share"], &currency)
                    )
                }),
                cx,
            ))
            .child(tile(
                "Value",
                div().child(money(&lot["market_value"], &currency)),
                None,
                cx,
            ))
            .child(tile(
                "Unrealized gain",
                div().child(gain(
                    &lot["unrealized_gain"],
                    Some(&lot["gain_pct"]),
                    &currency,
                    cx,
                )),
                None,
                cx,
            ));
        sheet = sheet.child(tiles);
        // How it opened.
        let fact = |label: &str, value: String, cx: &App| {
            div()
                .flex()
                .justify_between()
                .gap_3()
                .py_1()
                .border_b_1()
                .border_color(crate::appearance::hsla(
                    crate::appearance::tokens(cx).border,
                ))
                .text_sm()
                .child(muted(label.to_string(), cx))
                .child(value)
        };
        let mut opened = div().flex().flex_col();
        let opening = &lot["opening"];
        let vest = &lot["vest"];
        if opening["kind"] == "buy" {
            opened = opened
                .child(fact("Shares", words::shares(&opening["quantity"]), cx))
                .child(fact("Price", money(&opening["price"], &currency), cx))
                .child(fact("Fees", money(&opening["fees"], &currency), cx));
        }
        if vest.is_object() {
            opened = opened
                .child(fact(
                    "Vested",
                    format!("{} units", words::shares(&vest["gross"])),
                    cx,
                ))
                .child(fact(
                    "Withheld for tax",
                    format!("{} shares", words::shares(&vest["withheld"])),
                    cx,
                ))
                .child(fact(
                    "Delivered into this lot",
                    format!("{} shares", words::shares(&vest["delivered"])),
                    cx,
                ))
                .child(fact(
                    "Price at vest (fair market value)",
                    money(&vest["price"], &currency),
                    cx,
                ));
        }
        if !opening.is_object() && !vest.is_object() {
            opened = opened.child(fact(
                "Shares in the broker’s capture",
                words::shares(&lot["quantity"]),
                cx,
            ));
        }
        opened = opened.child(fact("Cost basis", money(&lot["cost_basis"], &currency), cx));
        if lot["external_ref_withheld"] == true {
            opened = opened.child(fact("Broker's lot reference", "••••".into(), cx));
        } else if let Some(r) = lot["external_ref"].as_str() {
            opened = opened.child(fact("Broker's lot reference", r.to_string(), cx));
        }
        sheet = sheet.child(section("How it opened", None, cx).child(opened));
        // Its history.
        let opened_on = opening["occurred_on"]
            .as_str()
            .or(vest["date"].as_str())
            .unwrap_or(s(&lot, "acquired_on"));
        let price = opening["price"].as_str().or(vest["price"].as_str());
        let mut history = div()
            .flex()
            .flex_col()
            .gap_2()
            .pl_3()
            .border_l_1()
            .border_color(crate::appearance::hsla(
                crate::appearance::tokens(cx).border,
            ));
        let how = if opening["kind"] == "buy" {
            "Opened by the buy"
        } else if vest.is_object() {
            "Opened by the vest"
        } else {
            "Opened"
        };
        let mut first = div().child(
            div()
                .text_sm()
                .font_weight(gpui::FontWeight::MEDIUM)
                .child(format!("{} · {how}", v::date(opened_on))),
        );
        if let Some(q) = lot["opened_quantity"].as_str() {
            let at = price
                .map(|p| format!(" at {}", v::money(Some(p), &currency)))
                .unwrap_or_default();
            first = first.child(div().text_xs().child(muted(
                format!(
                    "+{} shares{at} · basis {}",
                    v::units(q),
                    money(&lot["cost_basis"], &currency)
                ),
                cx,
            )));
        }
        history = history.child(first);
        let read_only = self.holding_account()["closed"] == true;
        for (ix, row) in rows(&lot["disposition_rows"])
            .iter()
            .enumerate()
            .filter(|(_, r)| r["live"] == true)
        {
            let capture = row["origin"] == "capture";
            let sold = if capture {
                !row["proceeds"].is_null()
            } else {
                row["event_kind"] == "sell"
            };
            let mut item = div().child(
                div()
                    .text_sm()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(format!(
                        "{} · {} {} shares",
                        v::date(s(row, "disposed_on")),
                        if sold { "Sold" } else { "Transferred out" },
                        words::shares(&row["quantity"])
                    )),
            );
            let term = row["term"]
                .as_str()
                .map(|t| {
                    if t == "long" {
                        ", long-term"
                    } else {
                        ", short-term"
                    }
                })
                .unwrap_or_default();
            if capture {
                let as_of =
                    positions::capture(&self.captures, row).and_then(|c| c["as_of"].as_str());
                item = item.child(div().text_xs().child(muted(
                    match as_of {
                        Some(d) => format!("Closed lot from the capture of {}", v::date(d)),
                        None => "Closed lot from a capture".into(),
                    },
                    cx,
                )));
                let proceeds = if row["proceeds"].is_null() {
                    "No sale".to_string()
                } else {
                    format!("Proceeds {}", money(&row["proceeds"], &currency))
                };
                let mut figures = format!(
                    "{proceeds} · basis {} · gain {}{term}",
                    money(&row["cost_basis"], &currency),
                    v::money_signed(s(row, "realized_gain"), &currency)
                );
                if row["wash_sale_adjustment"].is_string() {
                    figures.push_str(&format!(
                        " · wash sale {}",
                        money(&row["wash_sale_adjustment"], &currency)
                    ));
                }
                item = item.child(div().text_xs().child(muted(figures, cx)));
                if !read_only {
                    let entry = Entry::Void(
                        s(row, "id").to_string(),
                        format!("sold {}", v::date(s(row, "disposed_on"))),
                    );
                    item = item.child(crate::kit::field::tag(
                        format!("lot-void-{ix}"),
                        controls::button(
                            SharedString::from(format!("lot-void-{ix}")),
                            "Void…",
                            ButtonKind::Quiet,
                        )
                        .on_press(ui::pressed(cx, move |p, w, cx| {
                            p.choose(entry.clone(), w, cx)
                        })),
                    ));
                }
            } else {
                let mut how = words::selection(s(row, "method"));
                if row["price"].is_string() {
                    how.push_str(&format!(" · {} a share", money(&row["price"], &currency)));
                }
                item =
                    item.child(div().text_xs().child(muted(how, cx)))
                        .child(div().text_xs().child(muted(
                            format!(
                                "Proceeds {} · basis {} · gain {}{term}",
                                money(&row["proceeds"], &currency),
                                money(&row["cost_basis"], &currency),
                                v::money_signed(s(row, "realized_gain"), &currency)
                            ),
                            cx,
                        )));
                if let (Some(tx), Some(id)) = (row["transaction_id"].as_str(), account(&self.route))
                {
                    let route = Route::Account {
                        id: id.to_string(),
                        name: self.account_name(cx),
                    };
                    let tx = tx.to_string();
                    item = item.child(
                        controls::link(
                            SharedString::from(format!("lot-sale-{ix}")),
                            "Open the sale in the register",
                        )
                        .on_press(move |w, cx| shell::open_transaction(route.clone(), &tx, w, cx)),
                    );
                }
            }
            history = history.child(item);
        }
        sheet = sheet.child(section("History", None, cx).child(history));
        let mut buttons = div().flex().gap_2();
        if lot["status"] != "voided" {
            let path = format!("/lots/{}", segment(s(&lot, "id")));
            buttons = buttons.child(ui::tagged(
                "lot-plan",
                controls::button("lot-plan", "Name the plan…", ButtonKind::Standard).on_press(
                    ui::pressed(cx, move |p, w, cx| {
                        p.choose(Entry::Plan(path.clone()), w, cx)
                    }),
                ),
            ));
        }
        let label = self.lot_label(&lot);
        let ask = self.lot_anchor(Some(&lot), label);
        buttons = buttons.child(ui::tagged(
            "lot-ask",
            controls::button("lot-ask", "Ask the agent…", ButtonKind::Standard).on_press(
                ui::pressed(cx, move |p, w, cx| {
                    if let Some(a) = ask.clone() {
                        p.close_lot(w, cx);
                        agent_panel::ask(agent_panel::AskKind::Ask, vec![a], w, cx);
                    }
                }),
            ),
        ));
        sheet = sheet
            .child(buttons)
            .note(note_text("Lots come from your broker's lot list and from the buys, vests and sales recorded for this account.", cx));
        Some(sheet.render(cx).into_any_element())
    }

    pub(super) fn close_lot(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.holding.lot_open = None;
        self.reads.stop(data::Read::Lot);
        self.sheet_return.restore(&self.lots_focus, window, cx);
        cx.notify();
    }
}

/// "Realized in 2026 · Long-term +$120.00 · Short-term — · From 2 sales".
fn realized_line(r: &Value, currency: &str, cx: &App) -> gpui::Stateful<Div> {
    let part = |sales: &Value, cx: &App| -> AnyElement {
        let mut d = div()
            .flex()
            .gap_1()
            .child(gain(&sales["gain"], None, currency, cx));
        if sales["gain"].is_string() && sales["incomplete"] == true {
            d = d.child("(partial)");
        }
        d.into_any_element()
    };
    let n = r["sales"].as_i64().unwrap_or_default();
    let mut from = format!("From {}", v::plural(n, "sale", "sales"));
    if n == 1
        && let Some(d) = r["last_sale_on"].as_str()
    {
        from.push_str(&format!(" ({})", v::date(d)));
    }
    div()
        .id("holding-realized")
        .flex()
        .flex_wrap()
        .items_center()
        .gap_3()
        .text_sm()
        .child(
            div()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(format!("Realized in {}", r["year"])),
        )
        .child(
            div()
                .flex()
                .gap_1()
                .child("Long-term")
                .child(part(&r["long_sales"], cx)),
        )
        .child(
            div()
                .flex()
                .gap_1()
                .child("Short-term")
                .child(part(&r["short_sales"], cx)),
        )
        .child(muted(from, cx))
}

fn note_text(words: &str, cx: &App) -> Div {
    div().text_xs().child(muted(words.to_string(), cx))
}

use std::rc::Rc;
