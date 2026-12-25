//! The holding page (the web's `pages/Holding.tsx`): one page read top to bottom. Where it is
//! (Investments › account › symbol), what it is (its name, its account, its price and the day
//! of it), its figures, how it has done, the lots behind it with their details beside the
//! table, its vesting when it has awards, its realized gains when it has sales, the other
//! accounts that hold it, and from its menus its positions and events.
use super::render::*;
use super::*;
use crate::kit::controls::{self, Kind as ButtonKind, Tone};
use crate::kit::menu::Item;
use crate::kit::page_header::PageHeader;
use crate::kit::table::{Column, Row, Table};
use crate::kit::values as v;
use crate::ui::{self, PressExt as _};
use gpui::{Div, ParentElement as _, SharedString, Styled as _, div, rems};
use gpui_component::Selectable as _;
use menus::Entry;
use words::{gain, money, muted, s};

/// The holding's figures, wherever they come from (the web's `HoldingDetail` and
/// `FeedHolding`): its position's lots read, else its award, else the feed's line.
pub(super) struct Figures {
    pub quantity: Value,
    pub market_value: Value,
    pub cost_basis: Value,
    pub unrealized_gain: Value,
    pub gain_pct: Value,
    pub price: Value,
    pub price_as_of: Value,
    pub name: String,
    pub crypto: bool,
    /// Where the cost comes from, for a feed account ("from your lots", "from SimpleFIN").
    pub cost_from: Option<String>,
}

impl InvestmentsPage {
    /// The holding's account in the portfolio read (its source, feed, currency, whether closed).
    pub(super) fn holding_account(&self) -> Value {
        self.data
            .as_ref()
            .map(|d| d["accounts"][0].clone())
            .unwrap_or(Value::Null)
    }

    /// The holding's award (its unvested units), if it has one.
    fn award(&self) -> Option<&Value> {
        let sym = symbol(&self.route)?;
        rows(&self.summary["unvested"])
            .iter()
            .find(|a| a["symbol"] == sym)
    }

    pub(super) fn figures(&self) -> Option<Figures> {
        let sym = symbol(&self.route)?;
        let acct = self.holding_account();
        let feed = acct["source"].is_string() && acct["source"] != "manual";
        let provider = acct["feed_provider"]
            .as_str()
            .map(crate::accounts::provider_name)
            .unwrap_or_else(|| "the feed".into());
        let position = positions::preferred(&self.history);
        let lots = self.reads.get(data::Read::Lots);
        let line =
            positions::holding(&acct, sym).or_else(|| positions::holding(&self.summary, sym));
        let held = lots.map(|l| &l["position"]).filter(|p| p.is_object());
        let source = held.or(line)?;
        let award = self.award();
        let price = if held.is_none() && position.is_none() {
            award
                .map(|a| a["price"].clone())
                .unwrap_or_else(|| source["price"].clone())
        } else {
            source["price"].clone()
        };
        let price_as_of = if held.is_none() && position.is_none() {
            award
                .map(|a| a["price_as_of"].clone())
                .unwrap_or_else(|| source["price_as_of"].clone())
        } else {
            source["price_as_of"].clone()
        };
        let cost_from = (feed && v::sign(s(source, "quantity")) > 0)
            .then(|| match s(source, "cost_source") {
                "lots" => Some("from your lots".to_string()),
                "feed" => Some(format!("from {provider}")),
                _ => None,
            })
            .flatten();
        let zero = || json!("0");
        Some(Figures {
            quantity: source
                .get("quantity")
                .cloned()
                .filter(|q| !q.is_null())
                .unwrap_or_else(zero),
            market_value: source["market_value"].clone(),
            cost_basis: source["cost_basis"].clone(),
            unrealized_gain: source["unrealized_gain"].clone(),
            gain_pct: source["gain_pct"].clone(),
            price,
            price_as_of,
            name: position
                .and_then(|p| p["name"].as_str())
                .or(line.and_then(|l| l["name"].as_str()))
                .unwrap_or_default()
                .to_string(),
            crypto: source["kind"] == "crypto",
            cost_from,
        })
    }

    /// The holding page's header: Investments › account › symbol, its name, where it is held,
    /// its price, its menu, and Edit positions.
    pub(super) fn holding_header(&mut self, cx: &mut Context<Self>) -> PageHeader {
        let Route::Holding {
            account_id,
            symbol: sym,
        } = self.route.clone()
        else {
            return PageHeader::new("Holding");
        };
        let acct = self.holding_account();
        let name = if acct.is_object() {
            s(&acct, "name").to_string()
        } else {
            self.account_name(cx)
        };
        let currency = self.currency(cx);
        let mut header = PageHeader::new(sym.clone())
            .crumb("Investments", Route::Investments)
            .crumb(
                name.clone(),
                Route::Account {
                    id: account_id.clone(),
                    name: name.clone(),
                },
            );
        let figures = self.figures();
        if let Some(f) = &figures
            && !f.name.is_empty()
        {
            header = header.fact_el(
                div()
                    .text_color(crate::appearance::hsla(crate::appearance::tokens(cx).text))
                    .child(f.name.clone()),
            );
        }
        let feed = acct["source"].is_string() && acct["source"] != "manual";
        let held = match acct["feed_provider"].as_str() {
            Some(p) if feed => format!("{name} · from {}", crate::accounts::provider_name(p)),
            _ if feed => name.clone(),
            _ => format!("{name} · entered in Purser"),
        };
        header = header.fact(held);
        if let Some(f) = &figures
            && let (Some(_), Some(day)) = (f.price.as_str(), f.price_as_of.as_str())
        {
            header = header.fact(format!(
                "{} as of {}",
                words::price(&f.price, &currency, f.crypto),
                v::date(day)
            ));
        }
        let items = self.holding_menu_items();
        let menu_open = self.menu.as_ref().is_some_and(|m| m.id == "page-menu");
        header = header.menu(
            self.places.track(
                "holding-more",
                controls::button("holding-more", "⋯", ButtonKind::Quiet)
                    .accessibility_label(format!("More actions for {sym}"))
                    .selected(menu_open)
                    .on_press(ui::pressed(cx, move |p, w, cx| {
                        let at = p.below("holding-more", w);
                        p.open_menu(items.clone(), at, "page-menu", "More actions".into(), w, cx)
                    })),
            ),
        );
        if self.entered_in_purser() {
            let mut items = positions::preferred(&self.history)
                .map(|p| self.position_entries(p))
                .unwrap_or_default();
            items.push(
                Item::new(Entry::AddPosition, "add-position", "Add position…")
                    .key("n")
                    .group(),
            );
            let open = self.menu.as_ref().is_some_and(|m| m.id == "positions-menu");
            header = header.action(
                self.places.track(
                    "holding-edit-positions",
                    controls::button(
                        "holding-edit-positions",
                        "Edit positions ▾",
                        ButtonKind::Standard,
                    )
                    .selected(open)
                    .on_press(ui::pressed(cx, move |p, w, cx| {
                        let at = p.below("holding-edit-positions", w);
                        p.open_menu(
                            items.clone(),
                            at,
                            "positions-menu",
                            "Edit positions".into(),
                            w,
                            cx,
                        )
                    })),
                ),
            );
        }
        header
    }

    /// The holding page's ⋯: what the web's tabs and buttons did, in one place (P3).
    pub(super) fn holding_menu_items(&self) -> Vec<Item<Entry>> {
        let Some(sym) = symbol(&self.route).map(str::to_owned) else {
            return vec![];
        };
        let acct = self.holding_account();
        let mut items = Vec::new();
        if let Some(pos) = positions::preferred(&self.history).and_then(|p| p["id"].as_str()) {
            items.push(Item::new(
                Entry::Estimate(pos.to_string()),
                "estimate",
                "What if I sell…",
            ));
        }
        items.push(Item::new(
            Entry::Price(sym.clone()),
            "price",
            "Record price…",
        ));
        items.push(Item::new(
            Entry::Classify(sym.clone()),
            "classify",
            format!("Classify {sym}…"),
        ));
        if acct["closed"] != true {
            items.push(Item::new(Entry::ImportLots, "import", "Import lots…"));
        }
        if !self.view.position.is_empty() {
            items.push(
                Item::new(
                    Entry::Positions,
                    "positions",
                    if self.holding.positions {
                        "Hide positions"
                    } else {
                        "Show positions"
                    },
                )
                .group(),
            );
            items.push(Item::new(
                Entry::Events,
                "events",
                if self.holding.events {
                    "Hide events"
                } else {
                    "Show events"
                },
            ));
        }
        items.push(Item::new(Entry::Dates, "dates", "Dates and benchmarks…").group());
        items.push(Item::new(Entry::Refresh, "refresh", "Refresh"));
        items
    }

    /// The holding page below its header.
    pub(super) fn holding_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut body = div().flex().flex_col().gap_4();
        let Some(sym) = symbol(&self.route).map(str::to_owned) else {
            return body;
        };
        if self.data.is_none() {
            if self.error.is_none() {
                body = body.child(muted("Loading the holding…", cx));
            }
            return body;
        }
        let currency = self.currency(cx);
        let position = positions::preferred(&self.history).cloned();
        let award = self.award().cloned();
        let acct = self.holding_account();
        let figures = self.figures();
        if figures.is_none() && position.is_none() && award.is_none() {
            return body.child(muted(format!("No holding for {sym} in this account."), cx));
        }
        if let Some(also) = self.also_held_in(&sym, cx) {
            body = body.child(also);
        }
        // The figures.
        if let Some(f) = &figures {
            let mut tiles = div().id("holding-figures").flex().flex_wrap().gap_3();
            tiles = tiles
                .child(tile(
                    "Shares",
                    div().child(words::shares(&f.quantity)),
                    None,
                    cx,
                ))
                .child(tile(
                    "Value",
                    div().child(money(&f.market_value, &currency)),
                    None,
                    cx,
                ))
                .child(tile(
                    "Cost basis",
                    div().child(money(&f.cost_basis, &currency)),
                    f.cost_from.clone(),
                    cx,
                ))
                .child(tile(
                    "Unrealized gain",
                    div().child(gain(&f.unrealized_gain, Some(&f.gain_pct), &currency, cx)),
                    None,
                    cx,
                ));
            if let Some(a) = &award {
                let mut sub = vec![];
                if a["value"].is_string() {
                    sub.push(money(&a["value"], &currency));
                }
                if let (Some(d), Some(_)) =
                    (a["next_vest_date"].as_str(), a["next_vest_units"].as_str())
                {
                    sub.push(format!(
                        "next {} on {}",
                        words::shares(&a["next_vest_units"]),
                        v::date(d)
                    ));
                }
                tiles = tiles.child(tile(
                    "Unvested, not in balances",
                    div().child(words::shares(&a["units"])),
                    Some(sub.join(" · ")),
                    cx,
                ));
            }
            body = body.child(tiles);
        }
        // How it has done.
        if position.is_some() || acct["source"] != "manual" {
            body = body.child(self.performance_card(cx));
        }
        // Its lots.
        body = body.child(self.lots_section(&sym, position.as_ref(), &acct, window, cx));
        if award.is_some() {
            body = body.child(self.vesting_section(&sym, window, cx));
        }
        if self.holding.positions {
            let list: Vec<Value> = rows(&self.history).to_vec();
            body = body.child(section("Positions", None, cx).child(self.positions_table(
                &list,
                "holding-positions",
                window,
                cx,
            )));
        }
        if self.holding.events {
            body = body.child(self.events_section(window, cx));
        }
        body
    }

    /// "Also held in Rollover IRA, Brokerage" (#1343): the other open accounts holding it.
    fn also_held_in(&self, sym: &str, cx: &mut Context<Self>) -> Option<Div> {
        let d = self.reads.get(data::Read::Also)?;
        let here = account(&self.route)?;
        let mut others: Vec<(String, String)> = vec![];
        for section in rows(&d["sections"]) {
            for h in rows(&section["holdings"]) {
                if h["symbol"] != sym {
                    continue;
                }
                for id in rows(&h["account_ids"]).iter().filter_map(Value::as_str) {
                    if id == here || others.iter().any(|(o, _)| o == id) {
                        continue;
                    }
                    if let Some(a) = rows(&d["accounts"]).iter().find(|a| a["account_id"] == id) {
                        others.push((id.to_string(), s(a, "name").to_string()));
                    }
                }
            }
        }
        if others.is_empty() {
            return None;
        }
        let mut line = div()
            .id("also-held-in")
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .text_sm()
            .child(muted("Also held in", cx));
        for (i, (id, name)) in others.into_iter().enumerate() {
            let route = Route::Holding {
                account_id: id,
                symbol: sym.to_string(),
            };
            line = line.child(
                controls::link(SharedString::from(format!("also-{i}")), name)
                    .on_press(move |w, cx| shell::navigate(route.clone(), w, cx)),
            );
        }
        Some(div().child(line))
    }

    /// Performance: its period, dates and benchmarks, and the chart with its own lines.
    fn performance_card(&self, cx: &mut Context<Self>) -> Div {
        let chosen = data::PERIODS
            .iter()
            .map(|(k, _)| *k)
            .find(|k| *k == self.view.period && self.view.start.is_empty())
            .unwrap_or("custom");
        let mut head = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_3()
            .child(
                ui::heading("holding-performance", 2, "Performance")
                    .text_lg()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .flex_1(),
            )
            .child(controls::segmented(
                "holding-period",
                &data::PERIODS,
                chosen,
                controls::chosen(cx, |p: &mut Self, key: &'static str, _, cx| {
                    p.view.period = key.into();
                    p.view.start.clear();
                    p.change(cx)
                }),
            ))
            .child(ui::tagged(
                "holding-dates",
                controls::button("holding-dates", "Compare with…", ButtonKind::Standard)
                    .on_press(ui::pressed(cx, |p, w, cx| p.choose(Entry::Dates, w, cx))),
            ));
        if !self.view.benchmark.is_empty() {
            head = head.child(muted(format!("Compared with {}", self.view.benchmark), cx));
        }
        let mut card = ui::surface(cx)
            .id("holding-performance-card")
            .gap_3()
            .child(head);
        match &self.plot {
            Some(plot) => card = card.child(plot.clone()),
            None if self.reads.failed(data::Read::Hero).is_some() => {
                card = card.child(muted("Could not load the performance.", cx))
            }
            None => card = card.child(muted("Loading the performance…", cx)),
        }
        div().child(card)
    }

    /// The position's events (opened from the holding's menu): a table, each event's Reverse in
    /// its menu.
    fn events_section(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let currency = self.currency(cx);
        let mut out = section("Events", None, cx);
        let Some(list) = self.reads.get(data::Read::Events) else {
            return out.child(muted(
                if self.reads.failed(data::Read::Events).is_some() {
                    "Could not load the events."
                } else {
                    "Loading the events…"
                },
                cx,
            ));
        };
        let columns = vec![
            Column::date("date", "Date"),
            Column::fill("event", "Event"),
            Column::number("shares", "Shares", rems(7.)),
            Column::amount("price", "Price"),
            Column::amount("fees", "Fees"),
        ];
        let entered = self.entered_in_purser();
        let mut list_rows = vec![];
        for (ix, e) in rows(list).iter().enumerate() {
            let what = event_words(s(e, "kind"));
            let mut name = div().flex().gap_2().child(what.clone());
            let reversed = !e["reversed_by"].is_null();
            let reversal = !e["reverses_id"].is_null();
            if reversed {
                name = name.child(controls::state_pill("reversed", Tone::Neutral, cx));
            }
            if reversal {
                name = name.child(controls::state_pill("reversal", Tone::Neutral, cx));
            }
            let shares = if e["kind"] == "split" {
                format!("{} for {}", e["split_numerator"], e["split_denominator"])
            } else {
                words::shares(&e["quantity"])
            };
            let mut row = Row::item(
                format!("event-{ix}"),
                format!("{}, {what}, {shares}", v::date(s(e, "occurred_on"))),
            )
            .cell(v::date(s(e, "occurred_on")))
            .cell(name)
            .cell(shares)
            .cell(money(&e["price"], &currency))
            .cell(money(&e["fees"], &currency));
            if entered && !reversed && !reversal && e["in_lieu_of"].is_null() {
                let words_event = format!(
                    "the {} of {}",
                    what.to_lowercase(),
                    v::date(s(e, "occurred_on"))
                );
                let items = vec![
                    Item::new(
                        Entry::Reverse(s(e, "id").to_string(), words_event),
                        "reverse",
                        "Reverse…",
                    )
                    .destructive(),
                ];
                let key = format!("event-more-{ix}");
                let place = key.clone();
                let label = format!(
                    "More actions for the {} of {}",
                    what.to_lowercase(),
                    v::date(s(e, "occurred_on"))
                );
                row = row.end(
                    self.places.track(
                        key.clone(),
                        controls::button(SharedString::from(key), "⋯", ButtonKind::Quiet)
                            .accessibility_label(label.clone())
                            .on_press(ui::pressed(cx, move |p, w, cx| {
                                let at = p.below(&place, w);
                                p.open_menu(items.clone(), at, "row-menu", label.clone(), w, cx)
                            })),
                    ),
                );
            }
            list_rows.push(row);
        }
        out = out.child(
            Table::new("holding-events", "Events", columns)
                .rows(list_rows)
                .end_width(rems(2.5))
                .empty("No events.")
                .render(window, cx),
        );
        out
    }
}

impl InvestmentsPage {
    /// The account's Realized gains tab (an analysis view, drawn as it was).
    pub(super) fn realized_items(&self, d: &Value, a: &mut Actions, items: &mut Vec<Div>) {
        let unit = self.currency(a.cx);
        items.push(
            card(format!("Realized gains · {}", d["year"]), a.cx)
                .child(summary(
                    d,
                    "symbol sales last_sale_on unallocated_quantity",
                    &unit,
                    a.cx,
                ))
                .child(crate::pages::bills::widgets::note(
                    text(d, "note").to_string(),
                    a.cx,
                )),
        );
        for (term, sales, title) in [
            ("long", "long_sales", "Long-term"),
            ("short", "short_sales", "Short-term"),
        ] {
            let mut item=card(title,a.cx).child(summary(&d[sales],"gain incomplete", &unit, a.cx))
             .child(summary(&d[term],"disposals quantity proceeds cost_basis unknown_basis_quantity unknown_proceeds_quantity", &unit, a.cx));
            if d[sales]["incomplete"] == true {
                item = item.child(crate::pages::bills::widgets::note(
                    "Partial gain. Some sales lack proceeds or cost basis.",
                    a.cx,
                ))
            }
            items.push(item);
        }
    }
}

/// A figure in its tile: the label, the value, and a line under it.
pub(super) fn tile(label: &str, value: Div, sub: Option<String>, cx: &App) -> Div {
    let t = crate::appearance::tokens(cx);
    div()
        .flex()
        .flex_col()
        .gap_1()
        .min_w(rems(9.))
        .flex_1()
        .px_3()
        .py_2()
        .rounded_lg()
        .bg(crate::appearance::hsla(t.raised))
        .child(div().text_xs().child(muted(label.to_string(), cx)))
        .child(value.text_lg().font_weight(gpui::FontWeight::SEMIBOLD))
        .children(
            sub.filter(|s| !s.is_empty())
                .map(|s| div().text_xs().child(muted(s, cx))),
        )
}

/// A section of the holding page: its heading and a line under it.
pub(super) fn section(title: &str, sub: Option<String>, cx: &App) -> Div {
    div().flex().flex_col().gap_2().child(
        div()
            .flex()
            .flex_wrap()
            .items_baseline()
            .gap_x_3()
            .child(
                ui::heading(
                    SharedString::from(format!("section-{title}")),
                    2,
                    title.to_string(),
                )
                .text_lg()
                .font_weight(gpui::FontWeight::SEMIBOLD),
            )
            .children(sub.map(|s| {
                div()
                    .flex_1()
                    .min_w(rems(12.))
                    .text_sm()
                    .child(muted(s, cx))
            })),
    )
}

/// A position event in words.
fn event_words(kind: &str) -> String {
    match kind {
        "set_quantity" => "Share count".into(),
        "buy" => "Buy".into(),
        "sell" => "Sale".into(),
        "vest" => "Vest".into(),
        "transfer_out" => "Transfer out".into(),
        "transfer_in" => "Transfer in".into(),
        "split" => "Split".into(),
        "opening" => "Opening".into(),
        other => v::humanize(other),
    }
}
