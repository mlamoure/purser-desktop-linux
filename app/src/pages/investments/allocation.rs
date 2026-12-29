//! Allocation (design P6; the web's `pages/investments/Allocation.tsx`, `ClassifyDialog.tsx`,
//! `TargetDialog.tsx`, decisions 349 and 373): the asset mix on the "as of" day with its target
//! bar and who set it, each class opening to the holdings behind it (each a link), drift, what is
//! unclassified with Classify and "Have ⟨agent⟩ classify them", where each class sits, and the
//! mix over time as one stacked chart. Classify and the target mix are side sheets with a running
//! total. Every figure is `GET /investments/allocation` and its history's; the running total is
//! the sum of what the person typed, and whether it is 100 is the server's to say.
use super::render::{rows, text};
use super::tax::{ListFocus, card_heading, list_keys, money_cell, toolbar};
use super::*;
use crate::{
    appearance::{hsla, tokens},
    charts::{draw::Palette, investments::class_label},
    commands::{CollapseItem, ExpandItem, OpenItem},
    kit::{
        controls::{self, Kind},
        date_field::{DateField, DateFieldEvent},
        notice,
        sheet::{Return, Sheet},
        table::{Column, Row, Table},
        values as v,
    },
    pages::bills::widgets::note,
    shell::agent_panel::{self, AskKind},
    ui::{self, PressExt as _},
};
use gpui::{AnyElement, Div, div, px, relative, rems};
use gpui_component::Disableable as _;
use gpui_component::input::{Input, InputEvent, InputState};
use rust_decimal::{Decimal, prelude::ToPrimitive};
use std::{collections::HashSet, rc::Rc};

/// The change request "Have ⟨agent⟩ classify them" opens with (the web's `CLASSIFY_REQUEST`).
pub(super) const CLASSIFY_REQUEST: &str = "Classify these from each fund's fact sheet.";
/// How many "Classify ⟨symbol⟩" buttons the unclassified card shows (`CLASSIFY_BUTTONS`).
const CLASSIFY_BUTTONS: usize = 6;
/// The one-click answers of Classify: all of one class (the web's `WHOLE`).
const WHOLE: [&str; 4] = ["us_stocks", "international_stocks", "bonds", "cash"];
/// The most anchors one request carries; past it, one anchor for what is unclassified.
const MAX_ANCHORS: usize = 20;

/// "54.0" → "54.0%"; none → "—" (the web's `shareText`).
pub(super) fn share_text(share: Option<&str>) -> String {
    share.map_or(v::MISSING.into(), |s| format!("{s}%"))
}

/// "+3.2 pts · +$12,400.00": a class's drift from the target, neutral (the web's `driftText`).
pub(super) fn drift_text(c: &Value, currency: &str) -> String {
    let points = c["drift_points"].as_str().map(|p| {
        let zero = p
            .trim_start_matches('-')
            .chars()
            .all(|c| c == '0' || c == '.');
        if p.starts_with('-') || zero {
            format!("{p} pts")
        } else {
            format!("+{p} pts")
        }
    });
    let dollars = c["drift_value"]
        .as_str()
        .map(|d| v::money_signed(d, currency));
    let parts: Vec<String> = points.into_iter().chain(dollars).collect();
    if parts.is_empty() {
        v::MISSING.into()
    } else {
        parts.join(" · ")
    }
}

/// "All US stocks", "All bonds" (Classify's one-click answers).
fn whole_label(class: &str) -> String {
    if class == "us_stocks" {
        "All US stocks".into()
    } else {
        format!("All {}", class_label(class).to_lowercase())
    }
}

/// A share as typed: digits with at most one decimal point, or nothing (the web's `parses`).
pub(super) fn parses(value: &str) -> bool {
    let s = value.trim();
    s.is_empty()
        || (s.parse::<Decimal>().is_ok()
            && !s.starts_with(['-', '+'])
            && s.matches('.').count() <= 1)
}

/// The running total of the shares typed, exactly, without trailing zeros (at least one place
/// with `one_place`, as the target's "100.0%").
pub(super) fn running_total(values: &[String], one_place: bool) -> Option<String> {
    let typed: Vec<&str> = values
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if typed.is_empty() {
        return None;
    }
    let sum = typed
        .iter()
        .filter_map(|s| s.parse::<Decimal>().ok())
        .fold(Decimal::ZERO, |a, b| a + b)
        .normalize();
    let mut text = sum.to_string();
    if one_place && !text.contains('.') {
        text.push_str(".0");
    }
    Some(text)
}

/// "Total 98.5%, not 100%": the line under the shares.
pub(super) fn total_line(total: &str) -> (String, bool) {
    let off = total.parse::<Decimal>().ok() != Some(Decimal::ONE_HUNDRED);
    (
        format!("{total}%{}", if off { ", not 100%" } else { "" }),
        off,
    )
}

/// What a sheet of the Allocation tab changes.
#[derive(Clone)]
enum MixKind {
    Classify {
        symbol: String,
        name: Option<String>,
    },
    Target {
        scope: String,
    },
}

pub(super) struct MixSheet {
    kind: MixKind,
    stored: Option<serde_json::Map<String, Value>>,
    blend: bool,
    inputs: Vec<(&'static str, Entity<InputState>)>,
    error: Option<(String, String)>,
    saving: bool,
    focus: FocusHandle,
    back: Return,
}

pub(super) struct AllocState {
    history: Value,
    history_sub: Option<live::Subscription>,
    plot: Option<Entity<crate::charts::investments::InvestmentPlot>>,
    /// Kept by Back and Forward (`Page::save_view`).
    pub(super) open: HashSet<String>,
    pub(super) by_group: bool,
    as_of: Option<Entity<DateField>>,
    today: String,
    mix: ListFocus,
    location: ListFocus,
    pub sheet: Option<MixSheet>,
}

impl AllocState {
    pub fn new(cx: &mut App) -> Self {
        AllocState {
            history: Value::Null,
            history_sub: None,
            plot: None,
            open: HashSet::new(),
            by_group: false,
            as_of: None,
            today: String::new(),
            mix: ListFocus::new(cx),
            location: ListFocus::new(cx),
            sheet: None,
        }
    }
}

/// One line of the mix table: a class, or a holding under its open class.
#[derive(Clone)]
enum MixLine {
    Class(Value),
    Part(Value, String),
}

impl InvestmentsPage {
    pub(super) fn alloc_load(&mut self, cx: &mut Context<Self>) {
        self.alloc.history = Value::Null;
        self.alloc.history_sub = None;
        self.alloc.plot = None;
        if !matches!(self.view.tab, Tab::Allocation | Tab::History) {
            return;
        }
        if self.view.tab == Tab::History {
            // The mix over time is on the Allocation tab itself now.
            self.view.tab = Tab::Allocation;
        }
        let mut history = self.view.clone();
        history.tab = Tab::History;
        history.cursor.clear();
        let (path, pairs) = history.query(&self.route);
        let query = live::protocol::query(
            &pairs
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect::<Vec<_>>(),
        );
        self.alloc.history_sub = Some(live::subscribe(cx, "allocation-history", &path, query));
    }

    pub(super) fn alloc_answer(&mut self, id: &str, body: &Value, cx: &mut Context<Self>) -> bool {
        if !self
            .alloc
            .history_sub
            .as_ref()
            .is_some_and(|s| s.id() == id)
        {
            return false;
        }
        self.alloc.history = body.clone();
        self.alloc.plot =
            crate::charts::investments::InvestmentPlot::new(body, self.currency(cx), false)
                .map(|plot| cx.new(|_| plot));
        true
    }

    fn mix_lines(&self) -> Vec<MixLine> {
        let Some(d) = self.data.as_ref() else {
            return vec![];
        };
        let mut out = vec![];
        for c in rows(&d["classes"]) {
            let key = text(c, "class").to_owned();
            out.push(MixLine::Class(c.clone()));
            if self.alloc.open.contains(&key) {
                for part in rows(&c["parts"]) {
                    out.push(MixLine::Part(part.clone(), key.clone()));
                }
            }
        }
        out
    }

    fn alloc_anchor(&self, pick: &[(&str, Value)], label: String) -> Anchor {
        use crate::agent::api::ApiAnchor;
        let mut fields = self.scope_fields();
        if !self.view.end.is_empty() {
            fields.insert("as_of".into(), json!(self.view.end));
        }
        for (k, v) in pick {
            fields.insert((*k).into(), v.clone());
        }
        Anchor {
            label: label.clone(),
            api: ApiAnchor::Allocation {
                label: Some(label),
                fields,
            },
        }
    }

    /// The focused class's or holding's anchor (§6).
    pub(super) fn alloc_anchor_focused(&self, window: &Window) -> Option<Anchor> {
        if !self.alloc.mix.handle.is_focused(window) {
            return None;
        }
        let lines = self.mix_lines();
        let ix = self.alloc.mix.shown(lines.len(), window)?;
        Some(match lines.get(ix)? {
            MixLine::Class(c) => self.alloc_anchor(
                &[("view", json!("mix")), ("asset_class", c["class"].clone())],
                format!("{} · Asset mix", class_label(text(c, "class"))),
            ),
            MixLine::Part(p, class) => self.alloc_anchor(
                &[
                    (
                        "view",
                        json!(if class == "unclassified" {
                            "unclassified"
                        } else {
                            "mix"
                        }),
                    ),
                    ("asset_class", json!(class)),
                    ("symbol", p["symbol"].clone()),
                ],
                format!(
                    "{} in {}",
                    p["symbol"].as_str().unwrap_or("Cash"),
                    class_label(class)
                ),
            ),
        })
    }

    fn toggle_class(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.alloc.open.remove(key) {
            self.alloc.open.insert(key.to_owned());
        }
        cx.notify();
    }

    fn mix_tree(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        let lines = self.mix_lines();
        let Some(ix) = self.alloc.mix.shown(lines.len(), window) else {
            return;
        };
        match &lines[ix] {
            MixLine::Class(c) => {
                let key = text(c, "class").to_owned();
                let has = !rows(&c["parts"]).is_empty();
                let is_open = self.alloc.open.contains(&key);
                if open && has && is_open {
                    self.alloc.mix.row = Some((ix + 1).min(lines.len() - 1));
                } else if has && open != is_open {
                    self.toggle_class(&key, cx);
                }
            }
            MixLine::Part(..) if !open => {
                if let Some(parent) = lines[..ix]
                    .iter()
                    .rposition(|l| matches!(l, MixLine::Class(_)))
                {
                    self.alloc.mix.row = Some(parent);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    /// Enter: a class opens or closes; a holding opens its page.
    fn open_mix_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lines = self.mix_lines();
        let Some(ix) = self.alloc.mix.shown(lines.len(), window) else {
            return;
        };
        match &lines[ix] {
            MixLine::Class(c) => {
                if !rows(&c["parts"]).is_empty() {
                    let key = text(c, "class").to_owned();
                    self.toggle_class(&key, cx)
                }
            }
            MixLine::Part(p, _) => {
                if let (Some(acct), Some(sym)) = (p["account_id"].as_str(), p["symbol"].as_str()) {
                    self.open_holding(acct.into(), sym.into(), window, cx)
                } else if let Some(sym) = p["symbol"].as_str() {
                    self.open_classify(sym.into(), window, cx)
                }
            }
        }
    }

    fn have_agent_classify(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.data.as_ref() else { return };
        let symbols: Vec<String> = rows(&d["unclassified"]["symbols"])
            .iter()
            .map(|s| text(s, "symbol").to_owned())
            .collect();
        let anchors = if symbols.len() > MAX_ANCHORS {
            vec![self.alloc_anchor(
                &[("view", json!("unclassified"))],
                "Unclassified holdings".into(),
            )]
        } else {
            symbols
                .iter()
                .map(|s| {
                    self.alloc_anchor(
                        &[("view", json!("unclassified")), ("symbol", json!(s))],
                        format!("{s} (unclassified)"),
                    )
                })
                .collect()
        };
        crate::shell::compose_with_text(
            AskKind::Change.mode(),
            anchors,
            CLASSIFY_REQUEST.into(),
            window,
            cx,
        );
        let _ = agent_panel::take_pick(cx);
    }

    /// The Allocation tab.
    pub(super) fn alloc_body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let unit = self.currency(cx);
        // Target and drift are what a target is for: they keep their columns down to the narrow line.
        let wide = self.body_rems(window) >= super::tax::NARROW;
        let mut body = div().flex().flex_col().gap_4();
        // The as-of day: the view's end, else the answer's (today).
        if let Some(d) = &self.data
            && self.view.end.is_empty()
            && let Some(day) = d["as_of"].as_str()
        {
            self.alloc.today = day.to_owned();
        }
        if self.alloc.as_of.is_none() && !self.alloc.today.is_empty() {
            let today = self.alloc.today.clone();
            let value = if self.view.end.is_empty() {
                today.clone()
            } else {
                self.view.end.clone()
            };
            let field = cx.new(|cx| {
                let mut f = DateField::new("As of", Some(value), &today, window, cx);
                f.bounds(None, Some(today.clone()), window, cx);
                f
            });
            cx.subscribe(&field, |p, _, DateFieldEvent::Changed(day), cx| {
                let day = day.clone().unwrap_or_default();
                p.view.end = if day == p.alloc.today {
                    String::new()
                } else {
                    day
                };
                p.change(cx)
            })
            .detach();
            self.alloc.as_of = Some(field);
        }
        let period = self.period_bar(false, window, cx);
        let mut bar = toolbar().child(period);
        if let Some(f) = &self.alloc.as_of {
            bar = bar
                .child(note("As of", cx))
                .child(div().w(rems(10.)).child(f.clone()));
        }
        body = body.child(bar);
        let Some(d) = self.data.clone() else {
            return body
                .children(self.loading("Loading the asset mix…", cx))
                .into_any_element();
        };
        if rows(&d["classes"]).is_empty() {
            body = body.child(note("Nothing is held on this day.", cx));
        } else {
            body = body.child(self.mix_card(&d, &unit, wide, window, cx));
            if !rows(&d["unclassified"]["symbols"]).is_empty() {
                body = body.child(self.unclassified_card(&d, &unit, cx));
            }
            if account(&self.route).is_none() {
                body = body.child(self.location_card(&d, &unit, window, cx));
            }
        }
        let mut over_time = ui::surface(cx).child(card_heading("mix-over-time", "Mix over time"));
        over_time = match &self.alloc.plot {
            Some(plot) => over_time.child(plot.clone()),
            None if self.alloc.history.is_null() => over_time.child(note(
                live::waiting_words(
                    self.alloc.history_sub.as_ref(),
                    "Loading the mix over time…",
                    cx,
                ),
                cx,
            )),
            None => over_time.child(note("No mix for this period.", cx)),
        };
        body.child(over_time).into_any_element()
    }

    fn mix_card(
        &mut self,
        d: &Value,
        unit: &str,
        wide: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let palette = Palette::new(&tokens(cx));
        let muted = hsla(tokens(cx).text_secondary);
        let target = d["target"].is_object().then(|| d["target"].clone());
        let can_target = self.view.end.is_empty();
        let mut header = toolbar()
            .justify_between()
            .child(card_heading("asset-mix", "Your asset mix"));
        if can_target {
            header = header.child(
                controls::button(
                    "mix-target",
                    if target.as_ref().is_some_and(|t| t["mix"].is_object()) {
                        "Edit target…"
                    } else {
                        "Set a target…"
                    },
                    Kind::Standard,
                )
                .on_press(ui::pressed(cx, |p, w, cx| p.edit(Form::Target, w, cx))),
            );
        }
        let mut card = ui::surface(cx)
            .child(header)
            .child(crate::charts::allocation_bar(rows(&d["classes"]), cx));
        let target_mix = target.as_ref().and_then(|t| t["mix"].as_object().cloned());
        if let (Some(t), Some(mix)) = (&target, &target_mix) {
            let who = if t["origin"] == "agent" {
                "your agent"
            } else {
                "you"
            };
            let mut strip = div()
                .flex()
                .w_full()
                .h(px(10.))
                .rounded_sm()
                .overflow_hidden()
                .bg(palette.border);
            for class in model::CLASSES {
                let Some(share) = mix.get(class).and_then(Value::as_str) else {
                    continue;
                };
                let width = share
                    .parse::<Decimal>()
                    .ok()
                    .filter(|s| *s > Decimal::ZERO)
                    .and_then(|s| (s / Decimal::ONE_HUNDRED).to_f32());
                if let Some(w) = width {
                    strip =
                        strip.child(div().h_full().w(relative(w)).bg(palette.asset_class(class)));
                }
            }
            card = card
                .child(note(format!("Target · set by {who}"), cx).text_xs())
                .child(
                    div()
                        .id("target-bar")
                        .role(gpui::Role::Group)
                        .aria_label(format!(
                            "Target: {}",
                            model::CLASSES
                                .iter()
                                .filter_map(|c| mix
                                    .get(*c)
                                    .and_then(Value::as_str)
                                    .map(|s| format!("{} {s}%", class_label(c))))
                                .collect::<Vec<_>>()
                                .join(", ")
                        ))
                        .child(strip),
                );
            if rows(&d["classes"])
                .iter()
                .any(|c| c["class"] == "unclassified")
            {
                card = card.child(note("Unclassified has no target", cx).text_xs());
            }
        }
        let has_target = target_mix.is_some();
        let mut columns = vec![
            Column::words("class", "Asset class", rems(24.)),
            Column::amount("value", "Value"),
            Column::number("share", "Share", rems(5.)),
        ];
        if has_target && wide {
            columns.push(Column::number("target", "Target", rems(5.)));
            columns.push(super::tax::fixed("drift", "Drift", 13.));
        }
        columns.push(Column::words("from", "From", rems(12.)));
        let lines = self.mix_lines();
        let mut list = vec![];
        for (ix, line) in lines.iter().enumerate() {
            let press = Rc::new(ui::pressed(cx, move |p: &mut Self, w, cx| {
                p.alloc.mix.row = Some(ix);
                w.focus(&p.alloc.mix.handle, cx);
                cx.notify()
            }));
            let row = match line {
                MixLine::Class(c) => {
                    let key = text(c, "class").to_owned();
                    let label = class_label(&key);
                    let parts = rows(&c["parts"]).len();
                    let open = self.alloc.open.contains(&key);
                    let mut name = div().flex().flex_col().child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(
                                div()
                                    .size(px(10.))
                                    .rounded_sm()
                                    .bg(palette.asset_class(&key)),
                            )
                            .child(label.clone()),
                    );
                    if has_target && !wide && c["target_share"].is_string() {
                        name = name.child(div().text_xs().text_color(muted).child(format!(
                            "Target {} · {}",
                            share_text(c["target_share"].as_str()),
                            drift_text(c, unit)
                        )));
                    }
                    let holdings = c["holdings"].as_i64().unwrap_or(0);
                    let mut row = Row::item(
                        format!("mix-{ix}"),
                        format!(
                            "{label}, {}, {}",
                            v::money(c["value"].as_str(), unit),
                            share_text(c["share"].as_str())
                        ),
                    )
                    .open((parts > 0).then_some(open))
                    .cell(name)
                    .cell(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(v::money(c["value"].as_str(), unit)),
                    )
                    .cell(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(share_text(c["share"].as_str())),
                    )
                    .when(has_target && wide, |r| {
                        r.cell(div().child(share_text(c["target_share"].as_str())))
                            .cell(div().child(drift_text(c, unit)))
                    })
                    .cell(note(v::plural(holdings, "holding", "holdings"), cx))
                    .on_press(press);
                    if parts > 0 {
                        let k = key.clone();
                        row = row.on_toggle(Rc::new(ui::pressed(cx, move |p, _, cx| {
                            p.alloc.mix.row = Some(ix);
                            p.toggle_class(&k, cx)
                        })));
                    }
                    row
                }
                MixLine::Part(part, class) => {
                    let symbol = part["symbol"].as_str();
                    let mut detail = vec![];
                    if symbol.is_none() {
                        detail.push("in your accounts".to_string());
                    } else {
                        let name = text(part, "name");
                        if !name.is_empty() && Some(name) != symbol {
                            detail.push(name.to_owned());
                        }
                        let weight = text(part, "weight");
                        if weight
                            .parse::<Decimal>()
                            .is_ok_and(|w| w < Decimal::ONE_HUNDRED)
                        {
                            detail.push(format!("{} of it", v::percent(weight, 0)));
                        }
                    }
                    let symbol_el: AnyElement = match (symbol, part["account_id"].as_str()) {
                        (None, _) => div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Cash")
                            .into_any_element(),
                        (Some(s), Some(acct)) => self
                            .holding_link(format!("mix-{ix}-link"), acct, s, cx)
                            .into_any_element(),
                        (Some(s), None) => div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(s.to_owned())
                            .into_any_element(),
                    };
                    let from: AnyElement = match (symbol, part["source"].as_str()) {
                        (None, _) | (_, Some("cash")) => {
                            note("account cash", cx).into_any_element()
                        }
                        (Some(s), source) => {
                            let words = match (source, part["origin"].as_str()) {
                                (Some("set"), Some("agent")) => Some("set by your agent"),
                                (Some("set"), _) => Some("set by you"),
                                (Some("crypto"), _) => Some("crypto"),
                                _ => None,
                            };
                            let sym = s.to_owned();
                            controls::link(
                                format!("mix-{ix}-classify"),
                                words.unwrap_or("Classify…"),
                            )
                            .accessibility_label(match words {
                                Some(w) => format!("{w}: classify {s}"),
                                None => format!("Classify {s}"),
                            })
                            .on_press(ui::pressed(cx, move |p, w, cx| {
                                p.open_classify(sym.clone(), w, cx)
                            }))
                            .into_any_element()
                        }
                    };
                    Row::item(
                        format!("mix-{ix}"),
                        format!(
                            "{} in {}, {}",
                            symbol.unwrap_or("Cash"),
                            class_label(class),
                            v::money(part["value"].as_str(), unit)
                        ),
                    )
                    .depth(1)
                    .cell(
                        div()
                            .flex()
                            .items_baseline()
                            .gap_2()
                            .min_w_0()
                            .child(symbol_el)
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .truncate()
                                    .child(detail.join(" · ")),
                            ),
                    )
                    .cell(money_cell(part["value"].as_str(), unit, cx))
                    .cell(div().child(share_text(part["share"].as_str())))
                    .when(has_target && wide, |r| r.cell(div()).cell(div()))
                    .cell(from)
                    .on_press(press)
                }
            };
            list.push(row);
        }
        list.push(
            Row::total("mix-total", "Total")
                .cell(div().font_weight(gpui::FontWeight::SEMIBOLD).child("Total"))
                .cell(
                    div()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(v::money(d["total"].as_str(), unit)),
                )
                .cell(div().child("100.0%"))
                .when(has_target && wide, |r| {
                    r.cell(div().child("100.0%")).cell(div())
                })
                .cell(div()),
        );
        let n = lines.len();
        let focused = self.alloc.mix.shown(n, window);
        let here = self.alloc.mix.handle.is_focused(window);
        let table = Table::new("mix-table", "Asset mix", columns)
            .rows(list)
            .focused(focused)
            .track_focus(&self.alloc.mix.handle)
            .end_width(rems(0.))
            .render(window, cx)
            .rounded_md()
            .border_2()
            .border_color(ui::focus_border(here, cx));
        let table = list_keys(table, n, cx, |p| &mut p.alloc.mix)
            .on_action(cx.listener(|p, _: &OpenItem, w, cx| p.open_mix_line(w, cx)))
            .on_action(cx.listener(|p, _: &ExpandItem, w, cx| p.mix_tree(true, w, cx)))
            .on_action(cx.listener(|p, _: &CollapseItem, w, cx| p.mix_tree(false, w, cx)));
        card.child(table)
            .child(note(format!("As of {}", v::date(text(d, "as_of"))), cx).text_xs())
    }

    fn unclassified_card(&mut self, d: &Value, unit: &str, cx: &mut Context<Self>) -> Div {
        let un = &d["unclassified"];
        let symbols = rows(&un["symbols"]);
        let agent = agent_panel::agent_name(cx);
        let mut buttons = toolbar();
        for (i, s) in symbols.iter().take(CLASSIFY_BUTTONS).enumerate() {
            let sym = text(s, "symbol").to_owned();
            buttons = buttons.child(
                controls::button(
                    format!("unclassified-{i}"),
                    format!("Classify {sym}…"),
                    Kind::Standard,
                )
                .on_press(ui::pressed(cx, move |p, w, cx| {
                    p.open_classify(sym.clone(), w, cx)
                })),
            );
        }
        let more = symbols.len().saturating_sub(CLASSIFY_BUTTONS);
        if more > 0 {
            buttons = buttons.child(
                controls::button("unclassified-more", format!("{more} more"), Kind::Quiet)
                    .accessibility_label(format!("Show the other {more} unclassified holdings"))
                    .on_press(ui::pressed(cx, |p, w, cx| {
                        p.alloc.open.insert("unclassified".into());
                        let lines = p.mix_lines();
                        p.alloc.mix.row = lines.iter().position(
                            |l| matches!(l, MixLine::Class(c) if c["class"] == "unclassified"),
                        );
                        w.focus(&p.alloc.mix.handle, cx);
                        cx.notify()
                    })),
            );
        }
        buttons = buttons.child(
            controls::button(
                "unclassified-agent",
                format!("Have {agent} classify them"),
                Kind::Standard,
            )
            .on_press(ui::pressed(cx, |p, w, cx| p.have_agent_classify(w, cx))),
        );
        ui::surface(cx)
            .border_dashed()
            .child(
                card_heading(
                    "unclassified",
                    format!(
                        "{} ({}) is unclassified",
                        v::money(un["value"].as_str(), unit),
                        share_text(un["share"].as_str())
                    ),
                )
                .text_sm(),
            )
            .child(buttons)
    }

    fn location_card(
        &mut self,
        d: &Value,
        unit: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let by = if self.alloc.by_group {
            "group"
        } else {
            "tax_treatment"
        };
        let totals = rows(&d["location"]["totals"][by]).to_vec();
        let head = |key: &str| {
            if by == "tax_treatment" {
                v::choice(v::TAX_TREATMENTS, Some(key))
            } else {
                v::humanize(key)
            }
        };
        let palette = Palette::new(&tokens(cx));
        let muted = hsla(tokens(cx).text_secondary);
        let titles: Vec<String> = totals.iter().map(|t| head(text(t, "key"))).collect();
        let narrow = self.body_rems(window) < super::tax::NARROW;
        let mut columns = vec![Column::fill("class", "Asset class")];
        for title in titles.iter().filter(|_| !narrow) {
            columns.push(Column::new(
                "cell",
                title.clone(),
                crate::kit::table::Width::Fixed(rems(9.5)),
                crate::kit::table::Align::End,
            ));
        }
        columns.push(Column::amount("total", "Total"));
        let class_value = |class: &str| {
            rows(&d["classes"])
                .iter()
                .find(|c| c["class"] == class)
                .and_then(|c| c["value"].as_str())
                .unwrap_or("0")
                .to_owned()
        };
        let location = rows(&d["location"][by]).to_vec();
        let mut list = vec![];
        for (ix, row) in location.iter().enumerate() {
            let class = text(row, "class");
            // Narrow, each column's value is a line under the class.
            let under = totals
                .iter()
                .zip(&titles)
                .filter_map(|(t, title)| {
                    let cell = rows(&row["cells"]).iter().find(|c| c["key"] == t["key"])?;
                    (v::sign(text(cell, "value")) != 0)
                        .then(|| format!("{title} {}", v::money(cell["value"].as_str(), unit)))
                })
                .collect::<Vec<_>>()
                .join(" · ");
            let mut r = Row::item(format!("where-{ix}"), class_label(class)).cell(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(
                                div()
                                    .size(px(10.))
                                    .rounded_sm()
                                    .bg(palette.asset_class(class)),
                            )
                            .child(class_label(class)),
                    )
                    .when(narrow, |d| {
                        d.child(div().text_xs().text_color(muted).child(under))
                    }),
            );
            for t in totals.iter().filter(|_| !narrow) {
                let cell = rows(&row["cells"]).iter().find(|c| c["key"] == t["key"]);
                let shown = cell.filter(|c| v::sign(text(c, "value")) != 0);
                r = r.cell(match shown {
                    None => div().text_color(muted).child(v::MISSING),
                    Some(c) => div()
                        .flex()
                        .items_baseline()
                        .gap_1()
                        .justify_end()
                        .child(v::money(c["value"].as_str(), unit))
                        .when_some(c["share_of_class"].as_str(), |d, s| {
                            d.child(div().text_xs().text_color(muted).child(share_text(Some(s))))
                        }),
                });
            }
            r = r
                .cell(
                    div()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(v::money(Some(&class_value(class)), unit)),
                )
                .on_press(Rc::new(ui::pressed(cx, move |p, w, cx| {
                    p.alloc.location.row = Some(ix);
                    w.focus(&p.alloc.location.handle, cx);
                    cx.notify()
                })));
            list.push(r);
        }
        let mut total = Row::total("where-total", "Total")
            .cell(div().font_weight(gpui::FontWeight::SEMIBOLD).child("Total"));
        for t in totals.iter().filter(|_| !narrow) {
            total = total.cell(div().child(v::money(t["value"].as_str(), unit)));
        }
        total = total.cell(div().child(v::money(d["total"].as_str(), unit)));
        list.push(total);
        let n = location.len();
        let focused = self.alloc.location.shown(n, window);
        let here = self.alloc.location.handle.is_focused(window);
        let table = Table::new("where-table", "Where each class sits", columns)
            .rows(list)
            .focused(focused)
            .track_focus(&self.alloc.location.handle)
            .end_width(rems(0.))
            .render(window, cx)
            .rounded_md()
            .border_2()
            .border_color(ui::focus_border(here, cx));
        let options = [(false, "By tax type"), (true, "By account group")];
        ui::surface(cx)
            .child(
                toolbar()
                    .justify_between()
                    .child(card_heading("where-heading", "Where each class sits"))
                    .child(controls::segmented(
                        "where-by",
                        &options,
                        self.alloc.by_group,
                        controls::chosen(cx, |p: &mut Self, g, _, cx| {
                            p.alloc.by_group = g;
                            p.alloc.location.row = None;
                            cx.notify()
                        }),
                    )),
            )
            .child(list_keys(table, n, cx, |p| &mut p.alloc.location))
    }

    // -----------------------------------------------------------------------------------------
    // Classify and the target mix
    // -----------------------------------------------------------------------------------------

    fn open_mix_sheet(
        &mut self,
        kind: MixKind,
        stored: Option<serde_json::Map<String, Value>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sell = None;
        let single = stored
            .as_ref()
            .is_some_and(|m| m.len() == 1 && WHOLE.iter().any(|c| m.contains_key(*c)));
        let blend = matches!(kind, MixKind::Target { .. }) || (stored.is_some() && !single);
        let inputs = model::CLASSES
            .iter()
            .map(|class| {
                let stored = stored
                    .as_ref()
                    .and_then(|m| m.get(*class))
                    .and_then(Value::as_str)
                    .filter(|s| s.parse::<Decimal>().is_ok_and(|d| !d.is_zero()))
                    .map(|s| {
                        s.parse::<Decimal>()
                            .map(|d| d.normalize().to_string())
                            .unwrap_or_default()
                    })
                    .unwrap_or_default();
                let input = cx.new(|cx| {
                    let mut i = InputState::new(window, cx);
                    i.set_text_align(gpui::TextAlign::Right, cx);
                    i.set_value(stored, window, cx);
                    i
                });
                cx.subscribe_in(&input, window, |_, _, ev: &InputEvent, _, cx| {
                    if let InputEvent::Change = ev {
                        cx.notify()
                    }
                })
                .detach();
                (*class, input)
            })
            .collect::<Vec<_>>();
        let mut back = Return::default();
        back.remember(window, cx);
        let focus = cx.focus_handle();
        if blend {
            if let Some((_, first)) = inputs.first() {
                window.focus(&first.focus_handle(cx), cx);
            }
        } else {
            window.focus(&focus, cx);
        }
        self.alloc.sheet = Some(MixSheet {
            kind,
            stored,
            blend,
            inputs,
            error: None,
            saving: false,
            focus,
            back,
        });
        cx.notify();
    }

    /// Classify: what a fund holds, for every account that holds it.
    pub(super) fn open_classify(
        &mut self,
        symbol: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut name = None;
        let mut stored = None;
        if let Some(d) = &self.data {
            for c in rows(&d["classes"]) {
                for part in rows(&c["parts"]) {
                    if part["symbol"] != symbol.as_str() {
                        continue;
                    }
                    name = name.or_else(|| part["name"].as_str().map(str::to_owned));
                    if part["source"] == "set" {
                        let map = stored.get_or_insert_with(serde_json::Map::new);
                        // The stored mix, class by class: each part's weight is its class's share.
                        map.insert(text(c, "class").to_owned(), part["weight"].clone());
                    }
                }
            }
        }
        self.open_mix_sheet(MixKind::Classify { symbol, name }, stored, window, cx);
    }

    /// The target mix of the scope shown.
    pub(super) fn open_target(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let scope = if let Some(id) = account(&self.route) {
            self.state
                .read(cx)
                .session
                .account(id)
                .map(|a| a.name.clone())
                .unwrap_or_else(|| "this account".into())
        } else if !self.view.group.is_empty() {
            v::humanize(&self.view.group)
        } else {
            "All accounts".into()
        };
        let stored = self
            .data
            .as_ref()
            .and_then(|d| d["target"]["mix"].as_object().cloned());
        self.open_mix_sheet(MixKind::Target { scope }, stored, window, cx);
    }

    fn close_mix(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut s) = self.alloc.sheet.take() {
            s.back.restore(&self.focus, window, cx);
        }
        cx.notify();
    }

    /// Write the mix (or `None` to clear it).
    fn save_mix(&mut self, mix: Option<Value>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sheet) = self.alloc.sheet.as_mut() else {
            return;
        };
        if sheet.saving {
            return;
        }
        let Some(api) = self.state.read(cx).api.clone() else {
            return;
        };
        let (path, body) = match &sheet.kind {
            MixKind::Classify { symbol, .. } => (
                "/investments/allocation/mix",
                json!({"symbol": symbol, "mix": mix}),
            ),
            MixKind::Target { .. } => {
                let mut body = Value::Object(self.scope_fields());
                body["mix"] = mix.unwrap_or(Value::Null);
                ("/investments/allocation/target", body)
            }
        };
        let Some(sheet) = self.alloc.sheet.as_mut() else {
            return;
        };
        sheet.saving = true;
        sheet.error = None;
        cx.notify();
        let rx =
            crate::net::spawn(async move { api.send_json(Method::PUT, path, Some(&body)).await });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(answer) = rx.recv().await else { return };
            this.update_in(cx, |p, window, cx| {
                let Some(sheet) = p.alloc.sheet.as_mut() else {
                    return;
                };
                sheet.saving = false;
                match answer {
                    Ok(_) => {
                        p.close_mix(window, cx);
                        p.load(cx);
                    }
                    Err(e) => sheet.error = Some(notice::error_sentence(&e)),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn typed_mix(&self, cx: &App) -> Option<Value> {
        let sheet = self.alloc.sheet.as_ref()?;
        let typed: Vec<(&str, String)> = sheet
            .inputs
            .iter()
            .map(|(c, i)| (*c, i.read(cx).value().trim().to_string()))
            .filter(|(_, v)| !v.is_empty())
            .collect();
        if typed.is_empty() || !typed.iter().all(|(_, v)| parses(v)) {
            return None;
        }
        Some(Value::Object(
            typed
                .into_iter()
                .map(|(c, v)| (c.to_owned(), json!(v)))
                .collect(),
        ))
    }

    /// The sheet of Classify or of the target mix.
    pub(super) fn alloc_sheet(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let mix = self.typed_mix(cx);
        let palette = Palette::new(&tokens(cx));
        let t = tokens(cx);
        let sheet = self.alloc.sheet.as_ref()?;
        let values: Vec<String> = sheet
            .inputs
            .iter()
            .map(|(_, i)| i.read(cx).value().to_string())
            .collect();
        let target = matches!(sheet.kind, MixKind::Target { .. });
        let (title, context, subtitle) = match &sheet.kind {
            MixKind::Classify { symbol, name } => (
                format!("What does {symbol} hold?"),
                None,
                name.clone().filter(|n| n != symbol),
            ),
            MixKind::Target { scope } => ("Target".to_string(), Some(scope.clone()), None),
        };
        let mut s = Sheet::new("mix-sheet", title)
            .focus(&sheet.focus)
            .on_cancel(ui::pressed(cx, |p, w, cx| p.close_mix(w, cx)));
        if let Some(c) = context {
            s = s.context(c);
        }
        if let Some(sub) = subtitle {
            s = s.subtitle(sub);
        }
        if target {
            s = s.child(note(
                "Your own mix for this scope, adding up to 100%. The Allocation tab shows how far each class is from it.",
                cx,
            ));
        } else {
            let mut quick = div().flex().flex_col().gap_1();
            for (i, class) in WHOLE.iter().enumerate() {
                let c = *class;
                quick = quick.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().size(px(10.)).rounded_sm().bg(palette.asset_class(c)))
                        .child(
                            controls::button(
                                format!("classify-whole-{i}"),
                                whole_label(c),
                                Kind::Standard,
                            )
                            .disabled(sheet.saving)
                            .on_press(ui::pressed(cx, move |p, w, cx| {
                                p.save_mix(Some(json!({c: "100"})), w, cx)
                            })),
                        ),
                );
            }
            quick = quick.child(
                div().flex().child(
                    controls::button("classify-blend", "A blend…", Kind::Quiet)
                        .aria_expanded(sheet.blend)
                        .on_press(ui::pressed(cx, |p, w, cx| {
                            if let Some(s) = p.alloc.sheet.as_mut() {
                                s.blend = !s.blend;
                                if s.blend
                                    && let Some((_, first)) = s.inputs.first()
                                {
                                    w.focus(&first.focus_handle(cx), cx);
                                }
                            }
                            cx.notify()
                        })),
                ),
            );
            s = s.child(quick);
        }
        if sheet.blend {
            let mut grid = div().flex().flex_col().gap_1();
            for (class, input) in &sheet.inputs {
                let ok = parses(&input.read(cx).value());
                grid = grid.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .size(px(10.))
                                .rounded_sm()
                                .bg(palette.asset_class(class)),
                        )
                        .child(div().flex_1().text_sm().child(class_label(class)))
                        .child(div().w(rems(6.)).child(
                            Input::new(input).aria_label(format!("{} percent", class_label(class))),
                        ))
                        .child(
                            div()
                                .text_sm()
                                .text_color(hsla(t.text_secondary))
                                .child("%"),
                        )
                        .when(!ok, |d| {
                            d.child(
                                div()
                                    .text_xs()
                                    .text_color(hsla(t.negative))
                                    .child("Type a percent such as 60."),
                            )
                        }),
                );
            }
            let (words, off) = running_total(&values, target)
                .map(|total| total_line(&total))
                .unwrap_or_else(|| ("—".into(), false));
            grid = grid.child(
                div()
                    .id("mix-total")
                    .role(gpui::Role::Status)
                    .aria_label(format!("Total {words}"))
                    .flex()
                    .justify_between()
                    .pt_2()
                    .border_t_1()
                    .border_color(hsla(t.border))
                    .text_sm()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("Total")
                    .child(
                        div()
                            .when(off, |d| d.text_color(hsla(t.warning)))
                            .child(words),
                    ),
            );
            s = s.child(grid);
            let can = mix.is_some();
            s = s
                .save("Save", can, sheet.saving)
                .on_save(ui::pressed(cx, move |p, w, cx| {
                    if let Some(m) = p.typed_mix(cx) {
                        p.save_mix(Some(m), w, cx)
                    }
                }));
        }
        if sheet.stored.is_some() {
            s = s.child(
                div().child(
                    controls::button(
                        "mix-clear",
                        if target { "Clear target" } else { "Clear" },
                        Kind::Standard,
                    )
                    .disabled(sheet.saving)
                    .on_press(ui::pressed(cx, |p, w, cx| p.save_mix(None, w, cx))),
                ),
            );
        }
        let error = sheet.error.clone();
        let fields: Vec<FocusHandle> = sheet
            .inputs
            .iter()
            .map(|(_, i)| i.focus_handle(cx))
            .collect();
        if let Some((sentence, _)) = error {
            s = s.error(Some(sentence));
        }
        let _ = window;
        Some(
            s.next_on_enter(fields)
                .over_page()
                .render(cx)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drift_and_shares_read_as_the_web_writes_them() {
        assert_eq!(share_text(Some("54.0")), "54.0%");
        assert_eq!(share_text(None), "—");
        assert_eq!(
            drift_text(
                &json!({"drift_points":"3.2","drift_value":"12400.00"}),
                "USD"
            ),
            "+3.2 pts · +$12,400.00"
        );
        assert_eq!(
            drift_text(&json!({"drift_points":"-6.0","drift_value":null}), "USD"),
            "-6.0 pts"
        );
        assert_eq!(drift_text(&json!({"drift_points":"0.0"}), "USD"), "0.0 pts");
        assert_eq!(drift_text(&json!({}), "USD"), "—");
    }

    #[test]
    fn the_running_total_adds_what_is_typed_exactly() {
        let typed = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            running_total(&typed(&["60", "40", ""]), false).unwrap(),
            "100"
        );
        assert_eq!(running_total(&typed(&["60", "40"]), true).unwrap(), "100.0");
        assert_eq!(
            running_total(&typed(&["33.3", "33.3", "33.3"]), true).unwrap(),
            "99.9"
        );
        assert_eq!(running_total(&typed(&["", " "]), false), None);
        assert_eq!(total_line("100.0"), ("100.0%".into(), false));
        assert_eq!(total_line("98.5"), ("98.5%, not 100%".into(), true));
        assert!(parses("12.5") && parses("") && !parses("-3") && !parses("1.2.3") && !parses("x"));
        assert_eq!(whole_label("us_stocks"), "All US stocks");
        assert_eq!(
            whole_label("international_stocks"),
            "All international stocks"
        );
    }
}
