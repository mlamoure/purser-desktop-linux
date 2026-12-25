//! The holdings view (the web's `components/HoldingsTable.tsx`, `pages/Investments.tsx`): every
//! account, an account group or one account. Its totals and chart, the note on stale and
//! unpriced holdings, the toolbar (grouping, column set, period, as of, find) and one table
//! through `kit::table` for every column set: account or group headings with their subtotals,
//! the cash row with its weight, a holding's lots opening under it, its tags explained.
use super::render::*;
use super::*;
use crate::commands::{
    CollapseItem, CopyRows, ExpandItem, OpenItem, OpenMenu, SelectFirst, SelectLast, SelectNext,
    SelectPageDown, SelectPageUp, SelectPrev,
};
use crate::kit::controls::{self, Kind as ButtonKind, Tone};
use crate::kit::menu::{At, Item};
use crate::kit::table::{Align, Column, Row, Table, Width};
use crate::kit::values as v;
use crate::pages::bills::widgets::text_input;
use crate::ui::{self, PressExt as _};
use gpui::{
    AnyElement, Div, IntoElement, ParentElement as _, SharedString, Styled as _, div, px, rems,
};
use gpui_component::Selectable as _;
use menus::Entry;
use words::{gain, money, muted, pct, s};

/// What a row of the holdings table is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LineKind {
    /// An account group, tax type or asset class heading with its total.
    Section,
    /// An account's heading with its figures.
    Account,
    /// A holding: one account's line, or the security across accounts.
    Holding,
    /// One account's part of a holding held in several.
    Part,
    Lot,
    NotInLot,
    MoreLots,
    Cash,
    Unvested,
    Note,
}

/// One row of the holdings table, with the server's row it draws.
#[derive(Clone, Debug)]
pub(super) struct Line {
    pub kind: LineKind,
    pub row: Value,
    /// The account the row belongs to (a holding of one account, its lots, its cash).
    pub account: Value,
    /// Its key in the rows opened or folded.
    pub key: String,
    pub symbol: String,
    pub currency: String,
    pub depth: usize,
    pub open: Option<bool>,
    /// The section a holding across accounts is in (its tax type, for the agent's anchor).
    pub section: String,
    pub words: String,
}

impl Line {
    fn new(kind: LineKind, row: &Value, account: &Value) -> Line {
        Line {
            kind,
            row: row.clone(),
            account: account.clone(),
            key: String::new(),
            symbol: s(row, "symbol").to_string(),
            currency: s(account, "currency").to_string(),
            depth: 0,
            open: None,
            section: String::new(),
            words: String::new(),
        }
    }

    pub fn account_id(&self) -> &str {
        s(&self.account, "account_id")
    }

    /// A holding of one account, or its part: the account's holding page.
    pub fn holding_route(&self) -> Option<Route> {
        let id = match self.kind {
            LineKind::Holding | LineKind::Part | LineKind::Lot | LineKind::Unvested => {
                if self.account.is_object() {
                    self.account_id().to_string()
                } else {
                    // Across accounts: the first account that holds it, as the web links.
                    self.row["account_ids"][0].as_str()?.to_string()
                }
            }
            _ => return None,
        };
        (!self.symbol.is_empty() && self.row["unpriceable"] != true).then(|| Route::Holding {
            account_id: id,
            symbol: self.symbol.clone(),
        })
    }
}

/// The rows in the order the person sorted them by, the server's otherwise. A holding with no
/// figure in the column goes last; amounts compare as decimals, never as floats.
pub(super) fn sorted<'a>(
    lines: &'a [Value],
    sort: Option<(&str, bool)>,
) -> Vec<(usize, &'a Value)> {
    let mut out: Vec<(usize, &Value)> = lines.iter().enumerate().collect();
    let Some((key, descending)) = sort else {
        return out;
    };
    let figure = |row: &Value| -> Option<rust_decimal::Decimal> {
        let v = if model::period_column(key) {
            let k = if key == "period_gain" { "gain" } else { key };
            &row["performance"][k]
        } else {
            &row[key]
        };
        match v {
            Value::String(s) => s.parse().ok(),
            Value::Number(n) => n.to_string().parse().ok(),
            _ => None,
        }
    };
    out.sort_by(|(_, a), (_, b)| {
        if key == "symbol" {
            let o = s(a, "symbol").cmp(s(b, "symbol"));
            return if descending { o.reverse() } else { o };
        }
        match (figure(a), figure(b)) {
            (Some(x), Some(y)) => {
                if descending {
                    y.cmp(&x)
                } else {
                    x.cmp(&y)
                }
            }
            (x, y) => y.is_some().cmp(&x.is_some()),
        }
    });
    out
}

/// A holding's lots opened in the table, as the web's `lotCount`: "2 lots".
fn lot_count(line: &Value) -> Option<String> {
    let n = line["open_lots"].as_i64().filter(|n| *n > 0)?;
    Some(v::plural(n, "lot", "lots"))
}

impl InvestmentsPage {
    /// The column set in use.
    pub(super) fn columns(&self) -> Vec<String> {
        self.column_sets
            .get(&self.active_columns)
            .cloned()
            .unwrap_or_else(|| model::preset_columns()["Simple"].clone())
    }

    /// The table's rows, in order, from the portfolio read and what is open.
    pub(super) fn lines(&self, cx: &App) -> Vec<Line> {
        let Some(d) = &self.data else { return vec![] };
        let q = self.find.read(cx).value().trim().to_lowercase();
        let matches = |row: &Value| {
            q.is_empty()
                || s(row, "symbol").to_lowercase().contains(&q)
                || s(row, "name").to_lowercase().contains(&q)
        };
        let account_page = account(&self.route).is_some();
        let group_by = d["group_by"].as_str().unwrap_or("account");
        let mut out = Vec::new();
        let account_rows = |acct: &Value, out: &mut Vec<Line>| {
            let lines = rows(&acct["lines"]);
            if !q.is_empty() && !lines.iter().any(matches) {
                return;
            }
            let id = s(acct, "account_id").to_string();
            let shut = !account_page && self.presentation.collapsed.contains(&id);
            if !account_page {
                let mut head = Line::new(LineKind::Account, acct, acct);
                head.key = id.clone();
                head.open = Some(!shut);
                head.words = format!(
                    "{}, {}",
                    s(acct, "name"),
                    money(&acct["total"], s(acct, "currency"))
                );
                out.push(head);
            }
            if shut {
                return;
            }
            if lines.is_empty() && q.is_empty() {
                let mut note = Line::new(LineKind::Note, &Value::Null, acct);
                note.words = "No holdings reported for this account yet.".into();
                out.push(note);
            }
            for (ix, line) in sorted(lines, self.table.sort) {
                if !matches(line) {
                    continue;
                }
                let mut row = Line::new(LineKind::Holding, line, acct);
                row.key = format!("{id}:{ix}:{}", row.symbol);
                let expandable = line["open_lots"].as_i64().unwrap_or_default() > 0
                    && line["position_id"].is_string();
                let open = expandable && self.table.open.contains(&row.key);
                row.open = expandable.then_some(open);
                row.words = format!(
                    "{}, {}, {}",
                    row.symbol,
                    s(line, "name"),
                    money(&line["market_value"], &row.currency)
                );
                out.push(row);
                if open {
                    let position = s(line, "position_id").to_string();
                    self.lot_lines(&position, line, acct, out);
                }
            }
            if q.is_empty() {
                let mut cash = Line::new(LineKind::Cash, acct, acct);
                cash.words = format!("Cash, {}", money(&acct["cash"], s(acct, "currency")));
                out.push(cash);
                for award in rows(&acct["unvested"]) {
                    let mut u = Line::new(LineKind::Unvested, award, acct);
                    u.words = format!(
                        "{}, {} units unvested",
                        u.symbol,
                        words::shares(&award["units"])
                    );
                    out.push(u);
                }
            }
        };
        let section_head = |section: &Value, out: &mut Vec<Line>| {
            let key = s(section, "key");
            let label = match group_by {
                "tax_treatment" => words::tax(key),
                "asset_class" => crate::charts::investments::class_label(key),
                _ => words::group(key),
            };
            let sub = if group_by == "tax_treatment" {
                words::tax_note(key).to_string()
            } else {
                let n = rows(&section["account_ids"]).len() as i64;
                v::plural(n, "account", "accounts")
            };
            let mut head = Line::new(LineKind::Section, section, &Value::Null);
            head.currency = s(section, "currency").to_string();
            head.key = format!("section:{key}");
            head.words = format!("{label} · {sub}");
            head.section = key.to_string();
            out.push(head);
        };
        if account_page {
            for acct in rows(&d["accounts"]) {
                account_rows(acct, &mut out);
            }
        } else if group_by == "account" {
            let sections = rows(&d["sections"]);
            for section in sections {
                if sections.len() > 1 {
                    section_head(section, &mut out);
                }
                for id in rows(&section["account_ids"]) {
                    if let Some(acct) = rows(&d["accounts"]).iter().find(|a| &a["account_id"] == id)
                    {
                        account_rows(acct, &mut out);
                    }
                }
            }
        } else {
            for section in rows(&d["sections"]) {
                if group_by != "holding" {
                    section_head(section, &mut out);
                }
                let skey = s(section, "key").to_string();
                for (_, h) in sorted(rows(&section["holdings"]), self.table.sort) {
                    if !matches(h) {
                        continue;
                    }
                    let mut row = Line::new(LineKind::Holding, h, &Value::Null);
                    row.currency = s(h, "currency").to_string();
                    row.key = format!("{skey}:{}:{}", row.symbol, row.currency);
                    row.section = if group_by == "tax_treatment" {
                        skey.clone()
                    } else {
                        String::new()
                    };
                    let open = self.table.open.contains(&row.key);
                    row.open = Some(open);
                    row.words = format!(
                        "{}, {}, {}",
                        row.symbol,
                        s(h, "name"),
                        money(&h["market_value"], &row.currency)
                    );
                    let parent = row.key.clone();
                    out.push(row);
                    if open {
                        for part in rows(&h["parts"]) {
                            let Some(acct) = rows(&d["accounts"])
                                .iter()
                                .find(|a| a["account_id"] == part["account_id"])
                            else {
                                continue;
                            };
                            let Some(line) = model::part_line(acct, part) else {
                                continue;
                            };
                            let mut line = line.clone();
                            line["weight_pct"] = part["weight_pct"].clone();
                            let mut p = Line::new(LineKind::Part, &line, acct);
                            p.depth = 1;
                            p.key = format!("{parent}:{}", s(acct, "account_id"));
                            p.words = format!(
                                "{} in {}, {}",
                                p.symbol,
                                s(acct, "name"),
                                money(&line["market_value"], &p.currency)
                            );
                            out.push(p);
                        }
                    }
                }
                if q.is_empty() && section["cash"].as_str().is_some_and(|c| v::sign(c) != 0) {
                    let mut cash = Line::new(LineKind::Cash, section, &Value::Null);
                    cash.currency = s(section, "currency").to_string();
                    cash.words = format!(
                        "Cash in your accounts, {}",
                        money(&section["cash"], &cash.currency)
                    );
                    out.push(cash);
                }
            }
        }
        out
    }

    /// A holding's open lots in the same columns, then its shares outside any lot (the web's
    /// `LotRows`).
    fn lot_lines(&self, position: &str, line: &Value, acct: &Value, out: &mut Vec<Line>) {
        let symbol = s(line, "symbol");
        let mut note = Line::new(LineKind::Note, &Value::Null, acct);
        note.depth = 1;
        match self.reads.row_lots.get(position).and_then(|e| e.1.as_ref()) {
            None => {
                note.words = "Loading lots…".into();
                out.push(note);
            }
            Some(Err(e)) => {
                note.words = format!("Could not load the lots: {e}");
                out.push(note);
            }
            Some(Ok(page)) => {
                for lot in rows(&page["lots"]) {
                    let mut l = Line::new(LineKind::Lot, lot, acct);
                    l.symbol = symbol.to_string();
                    l.depth = 1;
                    l.words = format!(
                        "Lot of {}, {} shares, {}",
                        v::date(s(lot, "acquired_on")),
                        words::shares(&lot["remaining"]),
                        money(&lot["market_value"], &l.currency)
                    );
                    out.push(l);
                }
                let unallocated = page["summary"]["unallocated_quantity"]
                    .as_str()
                    .unwrap_or("0");
                if v::sign(unallocated) > 0 {
                    let mut l = Line::new(LineKind::NotInLot, page, acct);
                    l.symbol = symbol.to_string();
                    l.depth = 1;
                    l.words = format!("{symbol} not in a lot, {} shares", v::units(unallocated));
                    out.push(l);
                }
                if page["next_cursor"].is_string() {
                    let mut l = Line::new(LineKind::MoreLots, line, acct);
                    l.depth = 1;
                    l.words = format!("Every lot of {symbol}");
                    out.push(l);
                }
            }
        }
    }

    /// A cell of a holding (or a part) row in column `key` (the web's `CATALOG[key].holding`).
    fn holding_cell(
        &self,
        key: &str,
        row: &Value,
        currency: &str,
        set: &[String],
        id: &str,
        cx: &App,
    ) -> AnyElement {
        let perf = &row["performance"];
        let crypto = row["kind"] == "crypto";
        let beside = (!set.iter().any(|k| k == "gain_pct")).then_some(&row["gain_pct"]);
        match key {
            "quantity" => div()
                .child(words::shares(&row["quantity"]))
                .into_any_element(),
            "price" => div()
                .child(words::price(&row["price"], currency, crypto))
                .into_any_element(),
            "price_as_of" => match row["price_as_of"].as_str() {
                Some(d) => div().child(v::date(d)).into_any_element(),
                None => muted(v::MISSING, cx),
            },
            "market_value" => div()
                .child(money(&row["market_value"], currency))
                .into_any_element(),
            "cost_basis" => match row["cost_basis"].as_str() {
                Some(_) => div()
                    .child(money(&row["cost_basis"], currency))
                    .into_any_element(),
                None => muted(v::MISSING, cx),
            },
            "unrealized_gain" => gain(&row["unrealized_gain"], beside, currency, cx),
            "gain_pct" => match row["gain_pct"].as_str() {
                Some(p) => words::toned(pct(&row["gain_pct"], true), Some(p), cx),
                None => muted(v::MISSING, cx),
            },
            "weight_pct" => muted(pct(&row["weight_pct"], false), cx),
            "short_term_gain" | "long_term_gain" => gain(&row[key], None, currency, cx),
            "open_lots" => match row["open_lots"].as_i64().filter(|n| *n > 0) {
                Some(n) => div().child(n.to_string()).into_any_element(),
                None => muted(v::MISSING, cx),
            },
            _ => self.period_cell(key, perf, currency, id, cx),
        }
    }

    /// A period column's cell from a row's `performance` (the web's `PERIOD`).
    fn period_cell(
        &self,
        key: &str,
        perf: &Value,
        currency: &str,
        id: &str,
        cx: &App,
    ) -> AnyElement {
        if !perf.is_object() {
            return muted(v::MISSING, cx);
        }
        // A figure the server could not work out: a dash, and why on hover and focus (the web's
        // `Unknown`).
        let why = words::reason(perf["reason"].as_str());
        let cell_id = SharedString::from(format!("unknown-{id}-{key}"));
        let unknown = move |cx: &App| -> AnyElement {
            div()
                .id(cell_id.clone())
                .child(muted(v::MISSING, cx))
                .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(why).build(w, cx))
                .aria_description(why)
                .into_any_element()
        };
        match key {
            "added" => match perf["added"].as_str() {
                Some(a) if v::sign(a) != 0 => muted(v::money_signed(a, currency), cx),
                _ => unknown(cx),
            },
            "period_gain" => match perf["gain"].as_str() {
                Some(_) => gain(&perf["gain"], None, currency, cx),
                None => unknown(cx),
            },
            "paid_out" => match perf["paid_out"].as_str() {
                Some(a) if v::sign(a) != 0 => muted(money(&perf["paid_out"], currency), cx),
                _ => unknown(cx),
            },
            "return" => match perf["return"]["value"].as_str() {
                Some(r) => words::toned(words::rate(&perf["return"], true), Some(r), cx),
                None => unknown(cx),
            },
            "vs_benchmark_points" => {
                let has_benchmark = self
                    .data
                    .as_ref()
                    .is_some_and(|d| d["benchmark"].is_object());
                match perf["vs_benchmark_points"].as_str() {
                    Some(p) if has_benchmark => {
                        words::toned(words::points(&perf["vs_benchmark_points"]), Some(p), cx)
                    }
                    _ => unknown(cx),
                }
            }
            _ => unknown(cx),
        }
    }

    /// A lot row's cell (the web's `lotCells`, with the Simple set's own price and weight).
    fn lot_cell(
        &self,
        key: &str,
        lot: &Value,
        currency: &str,
        set: &[String],
        cx: &App,
    ) -> AnyElement {
        let simple = self.active_columns == "Simple";
        let beside = (!set.iter().any(|k| k == "gain_pct")).then_some(&lot["gain_pct"]);
        match key {
            "quantity" => div()
                .child(words::shares(&lot["remaining"]))
                .into_any_element(),
            "price" if simple => muted(
                format!("{} cost", money(&lot["current_basis_per_share"], currency)),
                cx,
            ),
            "weight_pct" if simple => muted(words::term(s(lot, "term")), cx),
            "market_value" => div()
                .child(money(&lot["market_value"], currency))
                .into_any_element(),
            "cost_basis" => div()
                .child(money(&lot["remaining_basis"], currency))
                .into_any_element(),
            "unrealized_gain" => gain(&lot["unrealized_gain"], beside, currency, cx),
            "gain_pct" => match lot["gain_pct"].as_str() {
                Some(p) => words::toned(pct(&lot["gain_pct"], true), Some(p), cx),
                None => muted(v::MISSING, cx),
            },
            "short_term_gain" if lot["term"] != "long" => {
                gain(&lot["unrealized_gain"], None, currency, cx)
            }
            "long_term_gain" if lot["term"] == "long" => {
                gain(&lot["unrealized_gain"], None, currency, cx)
            }
            "return" => match lot["total_return"]["value"].as_str() {
                Some(r) => words::toned(
                    format!("{} since bought", words::rate(&lot["total_return"], true)),
                    Some(r),
                    cx,
                ),
                None => muted(v::MISSING, cx),
            },
            _ => muted(v::MISSING, cx),
        }
    }

    /// An account heading's cell (the web's `accountCells`): its total, basis, gain and period.
    fn account_cell(
        &self,
        key: &str,
        acct: &Value,
        set: &[String],
        id: &str,
        cx: &App,
    ) -> AnyElement {
        let currency = s(acct, "currency");
        let beside = (!set.iter().any(|k| k == "gain_pct")).then_some(&acct["gain_pct"]);
        match key {
            "market_value" => div()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(money(&acct["total"], currency))
                .into_any_element(),
            "cost_basis" => match acct["cost_basis"].as_str() {
                Some(_) => div()
                    .child(money(&acct["cost_basis"], currency))
                    .into_any_element(),
                None => muted(v::MISSING, cx),
            },
            "unrealized_gain" => gain(&acct["unrealized_gain"], beside, currency, cx),
            "gain_pct" => match acct["gain_pct"].as_str() {
                Some(p) => words::toned(pct(&acct["gain_pct"], true), Some(p), cx),
                None => muted(v::MISSING, cx),
            },
            k if model::period_column(k) => {
                self.period_cell(k, &acct["performance"], currency, id, cx)
            }
            _ => div().into_any_element(),
        }
    }

    /// The first cell of a row: the holding with its tags, an account with its kind, a lot.
    fn head_cell(&self, line: &Line, cx: &App) -> AnyElement {
        let t = crate::appearance::tokens(cx);
        match line.kind {
            LineKind::Section => div()
                .flex()
                .gap_2()
                .items_baseline()
                .child(
                    line.words
                        .split(" · ")
                        .next()
                        .unwrap_or_default()
                        .to_string(),
                )
                .child(muted(
                    line.words
                        .split(" · ")
                        .nth(1)
                        .unwrap_or_default()
                        .to_string(),
                    cx,
                ))
                .into_any_element(),
            LineKind::Account => {
                let acct = &line.row;
                let source = if acct["source"] == "manual" {
                    Some("Entered in Purser".to_string())
                } else {
                    acct["feed_provider"]
                        .as_str()
                        .map(|p| format!("From {}", crate::accounts::provider_name(p)))
                };
                let facts = [
                    source,
                    acct["as_of"]
                        .as_str()
                        .map(|d| format!("as of {}", v::date(d))),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · ");
                let kinds = format!(
                    "{} · {}",
                    words::kind(s(acct, "investment_kind")),
                    words::tax(s(acct, "tax_treatment"))
                );
                let facts = if facts.is_empty() {
                    kinds
                } else {
                    format!("{kinds} · {facts}")
                };
                div()
                    .flex()
                    .items_baseline()
                    .gap_2()
                    .min_w_0()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(s(acct, "name").to_string()),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .font_weight(gpui::FontWeight::NORMAL)
                            .text_xs()
                            .child(muted(facts, cx)),
                    )
                    .into_any_element()
            }
            LineKind::Holding | LineKind::Part => {
                let row = &line.row;
                let mut cell = div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .overflow_hidden();
                if let Some(thread) = self.pin(line, cx) {
                    cell = cell.child(crate::pages::register_row::pin_icon(
                        format!("pin-{}", line.key),
                        &line.symbol,
                        thread,
                        cx,
                    ));
                }
                if line.kind == LineKind::Part {
                    cell = cell
                        .child(
                            div()
                                .text_color(crate::appearance::hsla(t.accent))
                                .child(s(&line.account, "name").to_string()),
                        )
                        .child(muted(
                            format!("· {}", words::kind(s(&line.account, "investment_kind"))),
                            cx,
                        ));
                    return cell.into_any_element();
                }
                cell = cell.child(
                    div()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(line.symbol.clone()),
                );
                let mut sub = vec![];
                if let Some(n) = row["name"].as_str() {
                    sub.push(n.to_string());
                }
                if line.account.is_object() {
                    if let Some(n) = lot_count(row) {
                        sub.push(n);
                    }
                } else {
                    let n = rows(&row["account_ids"]).len() as i64;
                    sub.push(v::plural(n, "account", "accounts"));
                }
                // The tags lead the second line, so a long name gives way to them.
                let mut second = div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .min_w_0()
                    .overflow_hidden();
                for (word, hint, warn) in words::flags(row) {
                    let pill = controls::state_pill(
                        word,
                        if warn { Tone::Warning } else { Tone::Neutral },
                        cx,
                    )
                    .flex_shrink_0();
                    second = second.child(match hint {
                        Some(h) => div()
                            .id(SharedString::from(format!("flag-{}-{word}", line.key)))
                            .flex_shrink_0()
                            .child(pill)
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(h).build(w, cx)
                            })
                            .aria_description(h)
                            .into_any_element(),
                        None => pill.into_any_element(),
                    });
                }
                if let Some(t) = row["in_transit"].as_str().filter(|t| v::sign(t) != 0) {
                    second = second.child(
                        controls::state_pill(
                            format!("{} in transit", v::money(Some(t), &line.currency)),
                            Tone::Neutral,
                            cx,
                        )
                        .flex_shrink_0(),
                    );
                }
                second = second.child(
                    div()
                        .text_xs()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(muted(sub.join(" · "), cx)),
                );
                // The symbol and its tags, then its name under it.
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .overflow_hidden()
                    .child(cell)
                    .child(second)
                    .into_any_element()
            }
            LineKind::Lot => {
                let lot = &line.row;
                let mut parts = vec![];
                if let Some(p) = lot["plan"].as_str() {
                    parts.push(p.to_string());
                } else if s(lot, "acquisition") != "unknown" && !s(lot, "acquisition").is_empty() {
                    parts.push(words::acquisition(s(lot, "acquisition")).to_string());
                }
                if self.active_columns == "Tax"
                    && let Some(d) = lot["long_on"].as_str()
                {
                    parts.push(format!("long {}", v::date(d)));
                }
                div()
                    .flex()
                    .gap_2()
                    .child(v::date(s(lot, "acquired_on")))
                    .child(div().text_xs().child(muted(parts.join(" · "), cx)))
                    .into_any_element()
            }
            LineKind::NotInLot => muted("Not in a lot", cx),
            LineKind::MoreLots => controls::link(
                SharedString::from(format!("more-lots-{}", line.key)),
                line.words.clone(),
            )
            .into_any_element(),
            LineKind::Cash => muted(
                if line.account.is_object() {
                    "Cash"
                } else {
                    "Cash in your accounts"
                },
                cx,
            ),
            LineKind::Unvested => {
                let award = &line.row;
                let mut words_line = format!(
                    "{} unvested, not in balances",
                    words::shares(&award["units"])
                );
                if let (Some(d), Some(_)) = (
                    award["next_vest_date"].as_str(),
                    award["next_vest_units"].as_str(),
                ) {
                    words_line.push_str(&format!(
                        " · next {} on {}",
                        words::shares(&award["next_vest_units"]),
                        v::date(d)
                    ));
                }
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(line.symbol.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(muted(words_line, cx)),
                    )
                    .into_any_element()
            }
            LineKind::Note => muted(line.words.clone(), cx),
        }
    }

    /// The row's cells in the set's columns.
    fn cells(&self, line: &Line, set: &[String], cx: &App) -> Vec<AnyElement> {
        set.iter()
            .map(|key| match line.kind {
                LineKind::Holding | LineKind::Part => {
                    self.holding_cell(key, &line.row, &line.currency, set, &line.key, cx)
                }
                LineKind::Account => self.account_cell(key, &line.row, set, &line.key, cx),
                LineKind::Lot => self.lot_cell(key, &line.row, &line.currency, set, cx),
                LineKind::Section if key == "market_value" => match line.row["total"].as_str() {
                    Some(_) => div()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(money(&line.row["total"], &line.currency))
                        .into_any_element(),
                    None => muted("Mixed currencies", cx),
                },
                LineKind::NotInLot => match key.as_str() {
                    "quantity" => div()
                        .child(words::shares(&line.row["summary"]["unallocated_quantity"]))
                        .into_any_element(),
                    "market_value" => div()
                        .child(money(&line.row["unallocated_value"], &line.currency))
                        .into_any_element(),
                    "cost_basis" => muted("unknown", cx),
                    "unrealized_gain" => muted("basis unknown", cx),
                    _ => muted(v::MISSING, cx),
                },
                LineKind::Cash => match key.as_str() {
                    "market_value" => muted(money(&line.row["cash"], &line.currency), cx),
                    "weight_pct" if line.account.is_object() => {
                        muted(pct(&line.row["cash_weight_pct"], false), cx)
                    }
                    _ => div().into_any_element(),
                },
                LineKind::Unvested if key == "market_value" => {
                    muted(money(&line.row["value"], &line.currency), cx)
                }
                _ => div().into_any_element(),
            })
            .collect()
    }

    /// The thread pinned to a holding (#1341 2c), if the agent has one.
    fn pin(&self, line: &Line, cx: &App) -> Option<String> {
        let store = crate::agent::store::global(cx)?;
        let key = if line.account.is_object() {
            format!("{}|{}", line.account_id(), line.symbol)
        } else {
            format!("*|{}", line.symbol)
        };
        store.read(cx).holding_pins.get(&key).cloned()
    }

    /// The items of a row's menu: the same as its ⋯, right-click and the Menu key.
    pub(super) fn line_entries(&self, line: &Line) -> Vec<Item<Entry>> {
        let mut items = Vec::new();
        if let Some(route) = line.holding_route()
            && matches!(
                line.kind,
                LineKind::Holding | LineKind::Part | LineKind::Unvested
            )
        {
            items.push(Item::new(Entry::Open(route), "open", "Open holding").key("Enter"));
        }
        if line.kind == LineKind::Holding && line.open.is_some() {
            let opens = if line.account.is_object() {
                "lots"
            } else {
                "accounts"
            };
            let word = if line.open == Some(true) {
                "Hide"
            } else {
                "Show"
            };
            items.push(
                Item::new(
                    Entry::ToggleLots(line.key.clone()),
                    "toggle",
                    format!("{word} {opens}"),
                )
                .key(if line.open == Some(true) {
                    "←"
                } else {
                    "→"
                }),
            );
        }
        if matches!(line.kind, LineKind::Holding | LineKind::Part) {
            if let Some(pos) = line.row["position_id"].as_str() {
                items.push(
                    Item::new(
                        Entry::Estimate(pos.to_string()),
                        "estimate",
                        "What if I sell…",
                    )
                    .group(),
                );
            }
            if !line.symbol.is_empty() {
                items.push(Item::new(
                    Entry::Classify(line.symbol.clone()),
                    "classify",
                    format!("Classify {}…", line.symbol),
                ));
                items.push(Item::new(
                    Entry::Price(line.symbol.clone()),
                    "price",
                    "Record price…",
                ));
            }
        }
        if !matches!(line.kind, LineKind::Note | LineKind::MoreLots) {
            items.push(
                Item::new(Entry::Ask, "ask", "Ask about this…")
                    .key("a")
                    .group(),
            );
            items.push(Item::new(Entry::Copy, "copy", "Copy").key("Ctrl+C"));
        }
        items
    }

    /// The row as text, its cells separated by tabs in the order the table shows them.
    pub(super) fn line_text(&self, line: &Line, cx: &App) -> String {
        let set = self.columns();
        let mut cells = vec![match line.kind {
            LineKind::Holding => format!("{} {}", line.symbol, s(&line.row, "name"))
                .trim()
                .to_string(),
            LineKind::Account => s(&line.row, "name").to_string(),
            _ => line
                .words
                .split(", ")
                .next()
                .unwrap_or_default()
                .to_string(),
        }];
        for key in &set {
            let value = match (line.kind, key.as_str()) {
                (LineKind::Holding | LineKind::Part, "quantity") => {
                    words::shares(&line.row["quantity"])
                }
                (LineKind::Holding | LineKind::Part, "price") => {
                    words::price(&line.row["price"], &line.currency, false)
                }
                (LineKind::Holding | LineKind::Part, "weight_pct") => {
                    pct(&line.row["weight_pct"], false)
                }
                (
                    LineKind::Holding | LineKind::Part,
                    k @ ("market_value" | "cost_basis" | "unrealized_gain" | "short_term_gain"
                    | "long_term_gain"),
                ) => money(&line.row[k], &line.currency),
                (LineKind::Account, "market_value") => money(&line.row["total"], &line.currency),
                (LineKind::Lot, "quantity") => words::shares(&line.row["remaining"]),
                (LineKind::Lot, "market_value") => money(&line.row["market_value"], &line.currency),
                (LineKind::Cash, "market_value") => money(&line.row["cash"], &line.currency),
                _ => String::new(),
            };
            cells.push(value);
        }
        let _ = cx;
        cells.join("\t")
    }

    /// Open or close a row in place: a holding's lots or its accounts, an account's holdings.
    pub(super) fn toggle_row(&mut self, key: &str, cx: &mut Context<Self>) {
        let lines = self.lines(cx);
        let Some(line) = lines.iter().find(|l| l.key == key).cloned() else {
            return;
        };
        self.set_open(&line, line.open != Some(true), cx);
    }

    fn set_open(&mut self, line: &Line, open: bool, cx: &mut Context<Self>) {
        match line.kind {
            LineKind::Account => {
                if open {
                    self.presentation.collapsed.remove(&line.key);
                } else {
                    self.presentation.collapsed.insert(line.key.clone());
                }
            }
            LineKind::Holding if line.open.is_some() => {
                if open {
                    self.table.open.insert(line.key.clone());
                    if let Some(pos) = line.row["position_id"].as_str()
                        && line.account.is_object()
                        && !self.reads.row_lots.contains_key(pos)
                    {
                        self.watch_row_lots(pos.to_string(), cx);
                    }
                } else {
                    self.table.open.remove(&line.key);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    fn move_row(&mut self, by: isize, to: Option<bool>, cx: &mut Context<Self>) {
        let n = self.lines(cx).len();
        self.table.focused = match to {
            Some(false) => 0,
            Some(true) => n.saturating_sub(1),
            None => crate::kit::table::moved(self.table.focused, by, n),
        };
        cx.notify();
    }

    /// → opens the focused row, or steps into it; ← closes it, or goes to its parent.
    fn expand_row(&mut self, open: bool, cx: &mut Context<Self>) {
        let lines = self.lines(cx);
        let Some(line) = lines.get(self.table.focused).cloned() else {
            return;
        };
        match (open, line.open) {
            (true, Some(false)) | (false, Some(true)) => self.set_open(&line, open, cx),
            (true, Some(true)) => self.move_row(1, None, cx),
            (false, _)
                if line.depth > 0 || matches!(line.kind, LineKind::Holding | LineKind::Cash) =>
            {
                let depth = line.depth;
                if let Some(parent) = (0..self.table.focused).rev().find(|i| {
                    let l = &lines[*i];
                    l.depth < depth
                        || (depth == 0 && matches!(l.kind, LineKind::Account | LineKind::Section))
                }) {
                    self.table.focused = parent;
                    cx.notify();
                }
            }
            _ => {}
        }
    }

    /// Enter: open the focused holding, or fold an account.
    fn open_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lines = self.lines(cx);
        let Some(line) = lines.get(self.table.focused).cloned() else {
            return;
        };
        if let Some(kind) = agent_panel::take_pick(cx) {
            if let Some(anchor) = self.line_anchor(&line) {
                agent_panel::ask(kind, vec![anchor], window, cx);
            }
            return;
        }
        match line.kind {
            LineKind::Account => self.set_open(&line, line.open != Some(true), cx),
            LineKind::MoreLots => {
                if let Some(route) = line.holding_route().or_else(|| {
                    Some(Route::Holding {
                        account_id: line.account_id().into(),
                        symbol: s(&line.row, "symbol").into(),
                    })
                }) {
                    shell::navigate(route, window, cx)
                }
            }
            _ => {
                if let Some(route) = line.holding_route() {
                    shell::navigate(route, window, cx)
                }
            }
        }
    }

    /// The focused row's menu, under its ⋯ (or at the pointer).
    fn row_menu(&mut self, ix: usize, at: Option<At>, window: &mut Window, cx: &mut Context<Self>) {
        let lines = self.lines(cx);
        let Some(line) = lines.get(ix) else { return };
        let items = self.line_entries(line);
        let at = at.unwrap_or_else(|| self.below(&format!("holdings-row-{ix}"), window));
        let label = format!(
            "More actions for {}",
            line.words.split(", ").next().unwrap_or_default()
        );
        self.open_menu(items, at, "row-menu", label, window, cx);
    }

    /// The holdings view below the page header.
    pub(super) fn holdings_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut body = div().flex().flex_col().gap_3();
        let Some(d) = self.data.clone() else {
            if self.error.is_none() {
                body = body.child(muted("Loading holdings…", cx));
            }
            return body;
        };
        if rows(&d["accounts"]).is_empty() && rows(&d["groups"]).is_empty() {
            return body.child(muted("No brokerage accounts yet.", cx));
        }
        // Inside a brokerage account's page its balance and chart are above: no figures or
        // portfolio chart again here, only the toolbar and the table.
        if !self.embedded {
            body = body.child(self.totals(&d, cx));
        }
        // The note on prices that need attention (the web's, with Market data one step away).
        let stale = d["stale_price"].as_u64().unwrap_or_default();
        let none = d["no_price"].as_u64().unwrap_or_default();
        if stale > 0 || none > 0 {
            let mut words_line = String::new();
            if stale > 0 {
                words_line.push_str(&format!("{stale} holding(s) with a stale price. "));
            }
            if none > 0 {
                words_line.push_str(&format!("{none} holding(s) with no price. "));
            }
            words_line.push_str(
                "Prices come from the provider in Settings, Market data, or are entered by hand.",
            );
            body = body.child(
                crate::kit::notice::Notice::warning("investment-prices", words_line).action(
                    "Open Market data",
                    |w, cx| {
                        shell::navigate(
                            Route::Settings {
                                section: "market-data".into(),
                            },
                            w,
                            cx,
                        )
                    },
                ),
            );
        }
        body = body.child(self.toolbar(window, cx));
        if self.stale {
            body = body.child(muted("Loading the period's figures…", cx));
        }
        let lines = self.lines(cx);
        let set = visible_columns(&self.columns(), self.page_width(window));
        let mut columns = vec![Column::fill("symbol", "Holding").sortable()];
        let benchmark = d["benchmark"]["symbol"].as_str().map(str::to_owned);
        for key in &set {
            let title = if key == "vs_benchmark_points"
                && let Some(b) = &benchmark
            {
                format!("vs {b}")
            } else {
                model::column_title(key).to_string()
            };
            columns.push(
                match key.as_str() {
                    "market_value" | "cost_basis" => Column::balance(static_key(key), title),
                    // A gain carries its percent beside it: wide enough for both on one line.
                    "unrealized_gain" | "short_term_gain" | "long_term_gain" | "period_gain" => {
                        Column::new(static_key(key), title, Width::Fixed(rems(11.)), Align::End)
                    }
                    "added" | "paid_out" => Column::balance(static_key(key), title),
                    "price" => Column::amount(static_key(key), title),
                    "price_as_of" => Column::date(static_key(key), title),
                    "weight_pct" | "open_lots" => Column::number(static_key(key), title, rems(4.5)),
                    _ => Column::number(static_key(key), title, rems(5.5)),
                }
                .sortable(),
            );
        }
        let focused = self.table.focused.min(lines.len().saturating_sub(1));
        let mut list = Vec::new();
        for (ix, line) in lines.iter().enumerate() {
            let mut row = match line.kind {
                LineKind::Section | LineKind::Account => {
                    Row::group(format!("line-{ix}"), line.words.clone())
                }
                _ => Row::item(format!("line-{ix}"), line.words.clone()),
            }
            .depth(line.depth)
            .open(line.open)
            .cell(self.head_cell(line, cx));
            for c in self.cells(line, &set, cx) {
                row = row.cell(c);
            }
            let key = line.key.clone();
            if line.open.is_some() {
                row = row.on_toggle(Rc::new(ui::pressed(cx, move |p, _, cx| {
                    p.toggle_row(&key, cx)
                })));
            }
            row = row.on_press(Rc::new(ui::pressed(cx, move |p, w, cx| {
                w.focus(&p.table_focus, cx);
                p.table.focused = ix;
                cx.notify();
            })));
            if !self.line_entries(line).is_empty()
                && matches!(
                    line.kind,
                    LineKind::Holding | LineKind::Part | LineKind::Unvested
                )
            {
                let label = format!(
                    "More actions for {}",
                    line.words.split(", ").next().unwrap_or_default()
                );
                let place = format!("holdings-row-{ix}");
                row = row.end(
                    self.places.track(
                        place.clone(),
                        controls::button(
                            SharedString::from(format!("holdings-more-{ix}")),
                            "⋯",
                            ButtonKind::Quiet,
                        )
                        .accessibility_label(label)
                        .on_press(ui::pressed(cx, move |p, w, cx| {
                            p.table.focused = ix;
                            let at = p.below(&place, w);
                            p.row_menu(ix, Some(at), w, cx)
                        })),
                    ),
                );
            }
            list.push(row);
        }
        let nothing = !self.find.read(cx).value().trim().is_empty()
            && !lines.iter().any(|l| matches!(l.kind, LineKind::Holding));
        let table = Table::new("holdings", "Holdings", columns)
            .rows(list)
            .focused(Some(focused))
            .track_focus(&self.table_focus)
            .end_width(rems(2.5))
            .empty(if nothing {
                "No holding matches."
            } else {
                "No holdings for this selection."
            })
            .row_selector("holdings-row")
            .sort(self.table.sort, {
                let this = cx.entity().downgrade();
                Rc::new(move |key, _, cx| {
                    this.update(cx, |p, cx| {
                        // A second click turns the order round; words sort A to Z first,
                        // figures largest first.
                        p.table.sort = match p.table.sort {
                            Some((k, desc)) if k == key => Some((key, !desc)),
                            _ => Some((key, key != "symbol")),
                        };
                        cx.notify();
                    })
                    .ok();
                })
            })
            .render(window, cx)
            .on_action(cx.listener(|p, _: &SelectNext, _, cx| p.move_row(1, None, cx)))
            .on_action(cx.listener(|p, _: &SelectPrev, _, cx| p.move_row(-1, None, cx)))
            .on_action(cx.listener(|p, _: &SelectPageDown, _, cx| p.move_row(10, None, cx)))
            .on_action(cx.listener(|p, _: &SelectPageUp, _, cx| p.move_row(-10, None, cx)))
            .on_action(cx.listener(|p, _: &SelectFirst, _, cx| p.move_row(0, Some(false), cx)))
            .on_action(cx.listener(|p, _: &SelectLast, _, cx| p.move_row(0, Some(true), cx)))
            .on_action(cx.listener(|p, _: &ExpandItem, _, cx| p.expand_row(true, cx)))
            .on_action(cx.listener(|p, _: &CollapseItem, _, cx| p.expand_row(false, cx)))
            .on_action(cx.listener(|p, _: &OpenItem, w, cx| p.open_row(w, cx)))
            .on_action(cx.listener(|p, _: &OpenMenu, w, cx| {
                let ix = p.table.focused;
                p.row_menu(ix, None, w, cx)
            }))
            .on_action(cx.listener(|p, _: &CopyRows, w, cx| {
                if let Some(text) = p.focused_text(w, cx) {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                }
            }))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(|p, e: &gpui::MouseDownEvent, w, cx| {
                    w.focus(&p.table_focus, cx);
                    let ix = p.table.focused;
                    p.row_menu(ix, Some(At::Pointer(e.position)), w, cx);
                    cx.stop_propagation();
                }),
            );
        body.child(table)
    }

    /// The totals over the table: Securities, Cash and Total per currency; one account's
    /// securities, total gain and cash; then the chart.
    fn totals(&self, d: &Value, cx: &App) -> Div {
        use holding::tile;
        let mut tiles = div().flex().flex_wrap().gap_3();
        if account(&self.route).is_some() {
            if let Some(acct) = rows(&d["accounts"]).first() {
                let currency = s(acct, "currency");
                tiles = tiles
                    .child(tile(
                        "Securities",
                        div().child(money(&acct["market_value"], currency)),
                        None,
                        cx,
                    ))
                    .child(tile(
                        "Total gain",
                        div().child(gain(
                            &acct["unrealized_gain"],
                            Some(&acct["gain_pct"]),
                            currency,
                            cx,
                        )),
                        Some("on shares with a known cost".into()),
                        cx,
                    ))
                    .child(tile(
                        "Cash",
                        div().child(money(&acct["cash"], currency)),
                        None,
                        cx,
                    ));
            }
        } else {
            let totals = rows(&d["totals"]);
            for total in totals {
                let currency = s(total, "currency");
                let suffix = if totals.len() > 1 {
                    format!(" ({currency})")
                } else {
                    String::new()
                };
                tiles = tiles
                    .child(tile(
                        &format!("Securities{suffix}"),
                        div().child(money(&total["market_value"], currency)),
                        None,
                        cx,
                    ))
                    .child(tile(
                        &format!("Cash{suffix}"),
                        div().child(money(&total["cash"], currency)),
                        None,
                        cx,
                    ))
                    .child(tile(
                        &format!("Total{suffix}"),
                        div().child(money(&total["total"], currency)),
                        None,
                        cx,
                    ));
            }
        }
        let mut out = div().flex().flex_col().gap_3().child(tiles);
        if let Some(plot) = &self.plot {
            out = out.child(ui::surface(cx).child(plot.clone()));
        }
        out
    }

    /// Group by, the column set, the period, as of, and Find a holding.
    fn toolbar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let _ = window;
        let mut bar = div().flex().flex_wrap().items_center().gap_x_4().gap_y_2();
        let label = |words: &str, cx: &App| div().text_xs().child(muted(words.to_string(), cx));
        if account(&self.route).is_none() {
            let options: [(&'static str, &str); 4] = [
                ("account", "Account"),
                ("holding", "Holding"),
                ("tax_treatment", "Tax type"),
                ("asset_class", "Asset class"),
            ];
            let chosen = options
                .iter()
                .map(|(k, _)| *k)
                .find(|k| *k == self.view.grouping)
                .unwrap_or("account");
            bar = bar.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(label("Group by", cx))
                    .child(controls::segmented(
                        "investment-group-by",
                        &options,
                        chosen,
                        controls::chosen(cx, |p: &mut Self, key: &'static str, _, cx| {
                            p.view.grouping = key.into();
                            p.table.open.clear();
                            p.table.focused = 0;
                            p.change(cx)
                        }),
                    )),
            );
        }
        let presets: [(&'static str, &str); 3] = [
            ("Simple", "Simple"),
            ("Performance", "Performance"),
            ("Tax", "Tax"),
        ];
        let preset = presets
            .iter()
            .map(|(k, _)| *k)
            .find(|k| *k == self.active_columns);
        let mut columns = div()
            .flex()
            .items_center()
            .gap_2()
            .child(label("Columns", cx))
            .child(controls::segmented(
                "investment-columns",
                &presets,
                preset.unwrap_or("custom"),
                controls::chosen(cx, |p: &mut Self, key: &'static str, w, cx| {
                    p.choose(Entry::UseSet(key.into()), w, cx)
                }),
            ));
        let mine: Vec<String> = self
            .column_sets
            .keys()
            .filter(|k| !model::PRESETS.contains(&k.as_str()))
            .cloned()
            .collect();
        let sets_label = match preset {
            None => format!("{} ▾", self.active_columns),
            Some(_) => "Your sets ▾".to_string(),
        };
        let mut items: Vec<Item<Entry>> = mine
            .iter()
            .map(|name| {
                Item::new(
                    Entry::UseSet(name.clone()),
                    format!("set-{name}"),
                    name.clone(),
                )
            })
            .collect();
        items.push(Item::new(Entry::NewSet, "new-set", "New column set…").group());
        if preset.is_none() {
            items.push(Item::new(Entry::DeleteSet, "delete-set", "Delete this set…").destructive());
        }
        columns = columns.child(
            self.places.track(
                "investment-sets",
                controls::button("investment-sets", sets_label, ButtonKind::Standard)
                    .selected(self.menu.as_ref().is_some_and(|m| m.id == "sets-menu"))
                    .on_press(ui::pressed(cx, move |p, w, cx| {
                        let at = p.below("investment-sets", w);
                        p.open_menu(items.clone(), at, "sets-menu", "Column sets".into(), w, cx)
                    })),
            ),
        );
        bar = bar.child(columns);
        if self.columns().iter().any(|k| model::period_column(k)) {
            let chosen = data::PERIODS
                .iter()
                .map(|(k, _)| *k)
                .find(|k| *k == self.view.period && self.view.start.is_empty())
                .unwrap_or("custom");
            bar = bar.child(controls::segmented(
                "investment-period",
                &data::PERIODS,
                chosen,
                controls::chosen(cx, |p: &mut Self, key: &'static str, _, cx| {
                    p.view.period = key.into();
                    p.view.start.clear();
                    p.change(cx)
                }),
            ));
        }
        bar = bar.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(label("As of", cx))
                .child(div().w(rems(10.)).child(self.as_of.clone())),
        );
        let mut end = div()
            .flex()
            .flex_1()
            .justify_end()
            .items_center()
            .gap_2()
            .child(div().w(rems(12.)).child(text_input(
                "investment-find",
                "Find a holding",
                &self.find,
            )));
        if account(&self.route).is_some() {
            end = end.child(ui::tagged(
                "investment-import",
                controls::button("investment-import", "Import lots…", ButtonKind::Standard)
                    .on_press(ui::pressed(cx, |p, w, cx| {
                        p.choose(Entry::ImportLots, w, cx)
                    })),
            ));
            if self.entered_in_purser() {
                let items =
                    vec![Item::new(Entry::AddPosition, "add-position", "Add position…").key("n")];
                end = end.child(
                    self.places.track(
                        "investment-edit-positions",
                        controls::button(
                            "investment-edit-positions",
                            "Edit positions ▾",
                            ButtonKind::Standard,
                        )
                        .on_press(ui::pressed(cx, move |p, w, cx| {
                            let at = p.below("investment-edit-positions", w);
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
        }
        bar.child(end).child(div().w(px(0.)))
    }
}

/// The columns a page this wide shows: all of them, and below 52 rem the value and two of the
/// set's narrow columns, as the web keeps at phone width (`phoneHidden`).
pub(super) fn visible_columns(set: &[String], width: f32) -> Vec<String> {
    if width >= 52. {
        return set.to_vec();
    }
    let narrow = |k: &str| {
        matches!(
            k,
            "unrealized_gain" | "short_term_gain" | "long_term_gain" | "return"
        )
    };
    let mut kept = 0;
    set.iter()
        .filter(|k| {
            if k.as_str() == "market_value" {
                return true;
            }
            if narrow(k) && kept < 2 {
                kept += 1;
                return true;
            }
            false
        })
        .cloned()
        .collect()
}

/// A column key as the table's `&'static str`.
fn static_key(key: &str) -> &'static str {
    model::COLUMNS
        .iter()
        .find(|(k, _)| *k == key)
        .map_or("value", |(k, _)| k)
}

use std::rc::Rc;
