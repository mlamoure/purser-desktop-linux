//! What if I sell (design P6; the web's `pages/investments/SellEstimate.tsx`, decision 371): a
//! sheet that names the holding (a choice when it opens from the Tax tab's toolbar), the shares
//! and which shares (the account's method to start, or Choose lots…, each lot with its shares
//! box). The answer is read again as the person types (`POST /positions/{id}/sell-estimate`,
//! which records nothing) and shows the proceeds, the cost basis, the gain by term, the web's
//! notes and the lots it draws; "Ask ⟨agent⟩ about this sale" hands the scenario to the agent.
use super::render::{rows, text};
use super::tax::{gain, money_cell};
use super::*;
use crate::{
    appearance::{hsla, tokens},
    kit::{
        controls::{self, Kind},
        field::{Choice, Field, Opt},
        notice::{self, Notice},
        sheet::{Return, Sheet},
        values as v,
    },
    pages::bills::widgets::note,
    shell::agent_panel::{self, AskKind},
    ui::{self, PressExt as _},
};
use gpui::{AnyElement, Div, div, rems};
use gpui_component::Disableable as _;
use gpui_component::input::{Input, InputEvent, InputState};
use std::time::Duration;

/// Which shares a sale draws (the web's `WAYS`, in its words and order).
const WAYS: &[(&str, &str)] = &[
    ("fifo", "First bought"),
    ("hifo", "Highest cost"),
    ("lifo", "Last bought"),
    ("choose", "Choose lots…"),
];
/// The scenario's method in the agent's label (the web's `WAY_NAMES`).
fn way_name(method: &str) -> &'static str {
    match method {
        "hifo" => "Highest cost",
        "lifo" => "Last bought",
        "specific" => "Lots named",
        _ => "First bought",
    }
}
/// The lots-to-sell row for the shares outside every lot.
const UNALLOCATED: &str = "unallocated";
/// The most pieces one estimate names (the anchor's limit, the web's `MAX_PIECES`).
const MAX_PIECES: usize = 50;
/// The pause after typing before the answer is read again (the web's 300 ms).
const SETTLE: Duration = Duration::from_millis(300);

/// Shares as typed: digits with at most one decimal point, not all zeros (the web's `isShares`).
pub(super) fn is_shares(value: &str) -> bool {
    let s = value.trim();
    let mut parts = s.splitn(2, '.');
    let whole = parts.next().unwrap_or("");
    let frac = parts.next();
    !whole.is_empty()
        && whole.chars().all(|c| c.is_ascii_digit())
        && frac.is_none_or(|f| !f.is_empty() && f.chars().all(|c| c.is_ascii_digit()))
        && s.chars().any(|c| ('1'..='9').contains(&c))
}

/// Why a holding has no estimate, or `None` when it can have one (the web's `noEstimate`).
pub(super) fn no_estimate(h: &Value) -> Option<&'static str> {
    if h["position_id"].as_str().is_none() || h["lot_count"].as_i64().unwrap_or(0) == 0 {
        return Some("No lots");
    }
    if v::sign(text(h, "over_count")) > 0 {
        return Some("Its lots hold more than the account reports");
    }
    None
}

/// The estimate's request: the shares and a method, or the lots named with their shares.
/// `None` while something typed is not yet a number of shares.
pub(super) fn estimate_body(shares: &str, way: &str, chosen: &[(String, String)]) -> Option<Value> {
    if !is_shares(shares) {
        return None;
    }
    if way != "choose" {
        return Some(json!({"quantity": shares.trim(), "method": way}));
    }
    let pieces: Vec<_> = chosen
        .iter()
        .filter(|(_, q)| !q.trim().is_empty())
        .collect();
    if pieces.is_empty() || pieces.len() > MAX_PIECES || !pieces.iter().all(|(_, q)| is_shares(q)) {
        return None;
    }
    Some(json!({
        "quantity": shares.trim(),
        "lots": pieces.iter().map(|(id, q)| json!({"lot_id": id, "quantity": q.trim()})).collect::<Vec<_>>(),
    }))
}

/// The lines that say what the estimate leaves out (the web's `Result` lines).
pub(super) fn estimate_notes(found: &Value, choosing: bool) -> Vec<String> {
    let symbol = text(found, "symbol");
    let mut lines = vec![];
    if !choosing && found["lots_only"] == true {
        lines.push(format!(
            "{} of {} {symbol} shares are not in a lot. This estimate draws on lots only; a sale recorded in Purser names which shares it sells.",
            v::units(text(found, "not_in_lot")),
            v::units(text(found, "count"))
        ));
    }
    if v::sign(text(found, "beyond_lots")) > 0 {
        lines.push(format!(
            "Only {} shares are in lots. The estimate covers those.",
            v::units(text(found, "lot_shares"))
        ));
    }
    if v::sign(text(found, "from_tomorrow")) > 0 {
        lines.push(format!(
            "{} shares are in lots captured today; a sale can draw on them from tomorrow.",
            v::units(text(found, "from_tomorrow"))
        ));
    }
    if found["holdings_source"] == "feed" {
        lines.push("Your broker's own lot method decides which shares a sale uses.".into());
    }
    if found["reason"] == "no_price" {
        lines.push("No close yet: no proceeds or gain.".into());
    }
    let no_basis = found["no_basis_lots"].as_i64().unwrap_or(0);
    if no_basis > 0 {
        lines.push(format!(
            "{} no cost: left out of the gains.",
            v::plural(no_basis, "lot has", "lots have")
        ));
    }
    lines
}

struct LotBox {
    id: String,
    label: String,
    left: String,
    input: Entity<InputState>,
}

/// The open What if I sell sheet.
pub(super) struct SellSheet {
    /// Opened for one holding (its position), or from the toolbar with a choice of holdings.
    fixed: Option<String>,
    /// `/investments/tax/unsold?view=holding` (live): the holdings that can be estimated.
    holdings: Value,
    holdings_sub: Option<live::Subscription>,
    holding: Option<Choice>,
    /// The holding shown (its position id).
    position: Option<String>,
    shares: Entity<InputState>,
    way_choice: Option<Choice>,
    /// The way the person chose; `None` starts at the account's method.
    way: Option<String>,
    account_method: Option<String>,
    /// The position whose shares field was filled from its lots (once per holding).
    filled: Option<String>,
    /// Shares to put in the field on the next frame (the field needs the window).
    fill: Option<String>,
    lots: Vec<LotBox>,
    lots_for: Option<String>,
    not_in_lot: String,
    /// The last estimate and the request it answers, or why it failed.
    found: Option<Value>,
    asked: Option<Value>,
    error: Option<(String, String)>,
    pending: u64,
    focus: FocusHandle,
    back: Return,
}

impl InvestmentsPage {
    fn sell_holding(&self) -> Option<Value> {
        let s = self.sell.as_ref()?;
        let p = s.position.as_deref()?;
        rows(&s.holdings["holdings"])
            .iter()
            .find(|h| h["position_id"] == p)
            .cloned()
    }

    /// Open What if I sell, for `position` or (from the toolbar) with a choice of holdings.
    pub(super) fn open_sell(
        &mut self,
        position: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.alloc.sheet = None;
        let shares = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder("50");
            s.set_text_align(gpui::TextAlign::Right, cx);
            s
        });
        cx.subscribe_in(&shares, window, |p, _, ev: &InputEvent, _, cx| {
            if let InputEvent::Change = ev {
                p.sell_changed(cx);
            }
        })
        .detach();
        let mut back = Return::default();
        back.remember(window, cx);
        let mut unsold = self.view.clone();
        unsold.tab = Tab::Unsold;
        unsold.lots = false;
        unsold.cursor.clear();
        let (path, mut pairs) = unsold.query(&self.route);
        pairs.push(("limit".into(), "200".into()));
        let query = live::protocol::query(
            &pairs
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect::<Vec<_>>(),
        );
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        self.sell = Some(SellSheet {
            fixed: position.clone(),
            holdings: Value::Null,
            holdings_sub: Some(live::subscribe(cx, "sell-holdings", &path, query)),
            holding: None,
            position,
            shares,
            way_choice: None,
            way: None,
            account_method: None,
            filled: None,
            fill: None,
            lots: vec![],
            lots_for: None,
            not_in_lot: "0".into(),
            found: None,
            asked: None,
            error: None,
            pending: 0,
            focus,
            back,
        });
        cx.notify();
    }

    pub(super) fn close_sell(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut s) = self.sell.take() {
            s.back.restore(&self.focus, window, cx);
        }
        cx.notify();
    }

    pub(super) fn sell_answer(&mut self, id: &str, body: &Value, cx: &mut Context<Self>) -> bool {
        let Some(s) = self.sell.as_mut() else {
            return false;
        };
        if !s.holdings_sub.as_ref().is_some_and(|sub| sub.id() == id) {
            return false;
        }
        s.holdings = body.clone();
        let estimable = |h: &&Value| no_estimate(h).is_none();
        let known = s.position.as_deref().is_some_and(|p| {
            rows(&s.holdings["holdings"])
                .iter()
                .any(|h| h["position_id"] == p)
        });
        if !known && s.fixed.is_none() {
            s.position = rows(&s.holdings["holdings"])
                .iter()
                .find(estimable)
                .and_then(|h| h["position_id"].as_str())
                .map(str::to_owned);
        }
        self.sell_holding_ready(cx);
        true
    }

    /// A holding is shown: read its account's method and, once, fill Shares from its lots.
    fn sell_holding_ready(&mut self, cx: &mut Context<Self>) {
        let Some(h) = self.sell_holding() else {
            return;
        };
        let Some(s) = self.sell.as_mut() else { return };
        let position = text(&h, "position_id").to_owned();
        if s.filled.as_deref() == Some(position.as_str()) || no_estimate(&h).is_some() {
            return;
        }
        s.filled = Some(position.clone());
        let Some(api) = self.state.read(cx).api.clone() else {
            return;
        };
        let account_id = text(&h, "account_id").to_owned();
        let quantity = text(&h, "quantity").to_owned();
        let generation = self.generation;
        // The account's own method is where the choice starts (decision 370); the first ask,
        // first in, learns the shares in lots.
        let rx = crate::net::spawn(async move {
            let account = api
                .get_json::<Value>(&format!("/accounts/{}", segment(&account_id)))
                .await;
            let counts = api
                .send_json(
                    Method::POST,
                    &format!("/positions/{}/sell-estimate", segment(&position)),
                    Some(&json!({"quantity": quantity, "method": "fifo"})),
                )
                .await;
            (position, account, counts)
        });
        cx.spawn(async move |this, cx| {
            let Ok((position, account, counts)) = rx.recv().await else {
                return;
            };
            this.update(cx, move |p, cx| {
                let Some(s) = p.sell.as_mut() else { return };
                if generation != p.generation || s.position.as_deref() != Some(position.as_str()) {
                    return;
                }
                if let Ok(a) = account {
                    s.account_method = a["lot_method"].as_str().map(str::to_owned);
                }
                match counts {
                    Ok(c) => {
                        s.not_in_lot = text(&c, "not_in_lot").to_owned();
                        s.fill = Some(v::units(text(&c, "lot_shares")).replace(',', ""));
                    }
                    Err(e) => s.error = Some(notice::error_sentence(&e)),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn sell_way(&self) -> String {
        self.sell
            .as_ref()
            .and_then(|s| s.way.clone().or_else(|| s.account_method.clone()))
            .unwrap_or_else(|| "fifo".into())
    }

    /// Something changed: read the estimate again once typing pauses.
    fn sell_changed(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.sell.as_mut() else { return };
        s.pending += 1;
        let n = s.pending;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            this.update(cx, |p, cx| {
                if p.sell.as_ref().is_some_and(|s| s.pending == n) {
                    p.sell_estimate(cx)
                }
            })
            .ok();
        })
        .detach();
    }

    fn sell_request(&self, cx: &App) -> Option<(String, Value)> {
        let s = self.sell.as_ref()?;
        let position = s.position.clone()?;
        let way = self.sell_way();
        let chosen: Vec<(String, String)> = s
            .lots
            .iter()
            .map(|l| (l.id.clone(), l.input.read(cx).value().to_string()))
            .collect();
        let body = estimate_body(&s.shares.read(cx).value(), &way, &chosen)?;
        Some((position, body))
    }

    fn sell_estimate(&mut self, cx: &mut Context<Self>) {
        let request = self.sell_request(cx);
        let Some(s) = self.sell.as_mut() else { return };
        let Some((position, body)) = request else {
            s.found = None;
            s.asked = None;
            s.error = None;
            cx.notify();
            return;
        };
        if s.asked.as_ref() == Some(&body) {
            return;
        }
        let Some(api) = self.state.read(cx).api.clone() else {
            return;
        };
        s.asked = Some(body.clone());
        let n = s.pending;
        let rx = crate::net::spawn(async move {
            api.send_json(
                Method::POST,
                &format!("/positions/{}/sell-estimate", segment(&position)),
                Some(&body),
            )
            .await
        });
        cx.spawn(async move |this, cx| {
            let Ok(answer) = rx.recv().await else { return };
            this.update(cx, |p, cx| {
                let Some(s) = p.sell.as_mut() else { return };
                if s.pending != n {
                    return;
                }
                match answer {
                    Ok(found) => {
                        s.found = Some(found);
                        s.error = None;
                    }
                    Err(e) => {
                        s.found = None;
                        s.error = Some(notice::error_sentence(&e));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Choose lots…: read the holding's open lots, a shares box each.
    fn sell_lots(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.sell.as_ref() else { return };
        let Some(position) = s.position.clone() else {
            return;
        };
        if s.lots_for.as_deref() == Some(position.as_str()) {
            return;
        }
        let Some(api) = self.state.read(cx).api.clone() else {
            return;
        };
        let generation = self.generation;
        let url = format!("/positions/{}/lots?limit=200", segment(&position));
        let rx = crate::net::spawn(async move { api.get_json::<Value>(&url).await });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(answer) = rx.recv().await else { return };
            this.update_in(cx, move |p, window, cx| {
                let Some(s) = p.sell.as_mut() else { return };
                if generation != p.generation || s.position.as_deref() != Some(position.as_str()) {
                    return;
                }
                let lots = match answer {
                    Ok(page) => page,
                    Err(e) => {
                        s.error = Some(notice::error_sentence(&e));
                        cx.notify();
                        return;
                    }
                };
                let mut boxes: Vec<(String, String, String)> = rows(&lots["lots"])
                    .iter()
                    .map(|l| {
                        let label = [v::date(text(l, "acquired_on")), text(l, "plan").to_owned()]
                            .into_iter()
                            .filter(|s| !s.is_empty())
                            .collect::<Vec<_>>()
                            .join(" · ");
                        (
                            text(l, "id").to_owned(),
                            label,
                            text(l, "remaining").to_owned(),
                        )
                    })
                    .collect();
                if v::sign(&s.not_in_lot) > 0 {
                    boxes.push((
                        UNALLOCATED.into(),
                        "Not in a lot".into(),
                        s.not_in_lot.clone(),
                    ));
                }
                s.lots = boxes
                    .into_iter()
                    .map(|(id, label, left)| {
                        let input = cx.new(|cx| {
                            let mut i = InputState::new(window, cx);
                            i.set_text_align(gpui::TextAlign::Right, cx);
                            i
                        });
                        cx.subscribe_in(&input, window, |p, _, ev: &InputEvent, _, cx| {
                            if let InputEvent::Change = ev {
                                p.sell_changed(cx)
                            }
                        })
                        .detach();
                        LotBox {
                            id,
                            label,
                            left,
                            input,
                        }
                    })
                    .collect();
                s.lots_for = Some(position);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn ask_about_sale(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::agent::api::ApiAnchor;
        let Some(h) = self.sell_holding() else { return };
        let Some(s) = self.sell.as_ref() else { return };
        let Some(asked) = s.asked.clone() else { return };
        let mut fields = serde_json::Map::new();
        fields.insert("position_id".into(), json!(text(&h, "position_id")));
        fields.insert("quantity".into(), asked["quantity"].clone());
        let method = if let Some(lots) = asked.get("lots") {
            fields.insert("lots".into(), lots.clone());
            "specific"
        } else {
            let m = asked["method"].as_str().unwrap_or("fifo");
            fields.insert("method".into(), json!(m));
            m
        };
        let label = format!(
            "What if I sell {} {} · {} · {}",
            v::units(asked["quantity"].as_str().unwrap_or_default()),
            text(&h, "symbol"),
            way_name(method),
            text(&h, "account_name")
        );
        let anchor = Anchor {
            label: label.clone(),
            api: ApiAnchor::SellEstimate {
                label: Some(label),
                fields,
            },
        };
        self.close_sell(window, cx);
        agent_panel::ask(AskKind::Ask, vec![anchor], window, cx);
    }

    /// The sheet.
    pub(super) fn sell_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let holding = self.sell_holding();
        let way = self.sell_way();
        let agent = agent_panel::agent_name(cx);
        let busy = self.busy;
        let s = self.sell.as_mut().expect("the sheet is open");
        let holdings = rows(&s.holdings["holdings"]).to_vec();
        let currency = holding
            .as_ref()
            .and_then(|h| {
                self.state
                    .read(cx)
                    .session
                    .account(text(h, "account_id"))
                    .map(|a| a.currency.clone())
            })
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| "USD".into());
        let muted = hsla(tokens(cx).text_secondary);
        let mut sheet = Sheet::new("sell", "What if I sell")
            .focus(&s.focus)
            .cancel_label("Close")
            .on_cancel(ui::pressed(cx, |p, w, cx| p.close_sell(w, cx)))
            .on_save(|_, _| {});
        if s.fixed.is_some() {
            if let Some(h) = &holding {
                sheet = sheet
                    .context(text(h, "symbol").to_owned())
                    .subtitle(format!(
                        "{} · {} shares",
                        text(h, "account_name"),
                        v::units(text(h, "quantity"))
                    ));
            }
        } else if !s.holdings.is_null() {
            // The holding: a choice of those that can be estimated; the others say why.
            let options: Vec<Opt> = holdings
                .iter()
                .filter(|h| no_estimate(h).is_none())
                .map(|h| {
                    Opt::new(
                        text(h, "position_id"),
                        format!(
                            "{} · {} · {} shares",
                            text(h, "symbol"),
                            text(h, "account_name"),
                            v::units(text(h, "quantity"))
                        ),
                    )
                })
                .collect();
            let current = s.position.clone().unwrap_or_default();
            match &mut s.holding {
                Some(c) => c.sync(options, &current, window, cx),
                None => {
                    let c = Choice::new(
                        options,
                        &current,
                        true,
                        window,
                        cx,
                        |p: &mut Self, pos, _, cx| {
                            if let Some(s) = p.sell.as_mut() {
                                s.position = Some(pos);
                                s.way = None;
                                s.lots.clear();
                                s.lots_for = None;
                                s.found = None;
                                s.asked = None;
                                s.error = None;
                            }
                            p.sell_holding_ready(cx);
                            p.sell_changed(cx);
                        },
                    );
                    c.focus(window, cx);
                    s.holding = Some(c);
                }
            }
            if holdings.is_empty() {
                sheet = sheet.child(note("No holdings in a taxable account.", cx));
            } else if let Some(c) = &s.holding {
                sheet = sheet.child(Field::new("sell-holding", "Holding").child(c.element(
                    "sell-holding-choice",
                    "Holding",
                    false,
                )));
            }
            for (i, h) in holdings.iter().enumerate() {
                if let Some(why) = no_estimate(h) {
                    let (a, n, sym) = (
                        text(h, "account_id").to_owned(),
                        text(h, "account_name").to_owned(),
                        text(h, "symbol").to_owned(),
                    );
                    sheet = sheet.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .text_sm()
                            .text_color(muted)
                            .child(format!("{sym} · {n}: {why}"))
                            .child(
                                controls::link(format!("sell-import-{i}"), "Import lots…")
                                    .accessibility_label(format!("Import lots for {sym}"))
                                    .on_press(ui::pressed(cx, move |p, w, cx| {
                                        p.close_sell(w, cx);
                                        p.import_lots(a.clone(), n.clone(), sym.clone(), w, cx)
                                    })),
                            ),
                    );
                }
            }
        } else {
            sheet = sheet.child(note(
                live::waiting_words(s.holdings_sub.as_ref(), "Loading the holdings…", cx),
                cx,
            ));
        }
        let Some(s) = self.sell.as_mut() else {
            return div().into_any_element();
        };
        let estimable = holding.as_ref().is_some_and(|h| no_estimate(h).is_none());
        if let Some(shares) = s.fill.take() {
            s.shares.update(cx, |i, cx| i.set_value(shares, window, cx));
            self.sell_changed(cx);
        }
        let Some(s) = self.sell.as_mut() else {
            return div().into_any_element();
        };
        if estimable {
            sheet = sheet.child(
                Field::new("sell-shares", "Shares")
                    .error(
                        (!s.shares.read(cx).value().trim().is_empty()
                            && !is_shares(&s.shares.read(cx).value()))
                        .then_some("Type a number of shares such as 50."),
                    )
                    .child(Input::new(&s.shares).aria_label("Shares")),
            );
            let options = Opt::list(WAYS);
            match &mut s.way_choice {
                Some(c) => c.sync(options, &way, window, cx),
                None => {
                    s.way_choice = Some(Choice::new(
                        options,
                        &way,
                        false,
                        window,
                        cx,
                        |p: &mut Self, w, window, cx| {
                            let choose = w == "choose";
                            if let Some(s) = p.sell.as_mut() {
                                s.way = Some(w);
                            }
                            if choose {
                                p.sell_lots(window, cx);
                            }
                            p.sell_changed(cx);
                        },
                    ));
                }
            }
            if let Some(c) = &s.way_choice {
                sheet = sheet.child(Field::new("sell-way", "Which shares").child(c.element(
                    "sell-way-choice",
                    "Which shares",
                    false,
                )));
            }
            if way == "choose" {
                if s.lots.is_empty() {
                    sheet = sheet.child(note("Loading the lots…", cx));
                }
                let mut grid = div().flex().flex_col().gap_1();
                if !s.lots.is_empty() {
                    grid = grid.child(
                        div()
                            .flex()
                            .gap_2()
                            .text_xs()
                            .text_color(muted)
                            .child(div().flex_1().child("Lot"))
                            .child(div().w(rems(5.)).text_right().child("Shares left"))
                            .child(div().w(rems(6.)).text_right().child("Sell")),
                    );
                }
                for l in &s.lots {
                    grid = grid.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_sm()
                            .child(div().flex_1().truncate().child(l.label.clone()))
                            .child(div().w(rems(5.)).text_right().child(v::units(&l.left)))
                            .child(div().w(rems(6.)).child(
                                Input::new(&l.input).aria_label(format!("Shares from {}", l.label)),
                            )),
                    );
                }
                sheet = sheet.child(grid);
                let named = s
                    .lots
                    .iter()
                    .filter(|l| !l.input.read(cx).value().trim().is_empty())
                    .count();
                if named > MAX_PIECES {
                    sheet = sheet.child(
                        div()
                            .text_sm()
                            .text_color(hsla(tokens(cx).negative))
                            .child(format!("Name at most {MAX_PIECES} lots in one estimate.")),
                    );
                }
            }
        }
        if let Some((sentence, details)) = s.error.clone() {
            sheet = sheet.child(Notice::error("sell-error", sentence).details(details));
        } else if let Some(found) = s.found.clone().filter(|_| estimable) {
            sheet = sheet.child(sell_result(&found, &currency, way == "choose", cx));
        }
        sheet = sheet.note(
            note(
                "An estimate at the latest price. It records nothing and does not work out tax.",
                cx,
            )
            .text_xs(),
        );
        let settled = s.asked.is_some() && (s.found.is_some() || s.error.is_some());
        if settled && estimable {
            sheet = sheet.note(
                div().child(
                    controls::button(
                        "sell-ask",
                        format!("Ask {agent} about this sale"),
                        Kind::Standard,
                    )
                    .disabled(busy)
                    .on_press(ui::pressed(cx, |p, w, cx| p.ask_about_sale(w, cx))),
                ),
            );
        }
        let fields = [s.shares.focus_handle(cx)];
        sheet
            .next_on_enter(fields)
            .over_page()
            .render(cx)
            .into_any_element()
    }
}

/// The answer: proceeds, cost basis and the gain by term, the notes, and the lots it draws.
fn sell_result(found: &Value, currency: &str, choosing: bool, cx: &App) -> gpui::Stateful<Div> {
    let muted = hsla(tokens(cx).text_secondary);
    let figure = |label: &str, value: Div, hint: Option<String>| {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(rems(8.))
            .px_3()
            .py_2()
            .rounded_lg()
            .bg(hsla(tokens(cx).surface))
            .child(div().text_xs().text_color(muted).child(label.to_owned()))
            .child(value.text_lg().font_weight(gpui::FontWeight::SEMIBOLD))
            .when_some(hint, |d, h| {
                d.child(div().text_xs().text_color(muted).child(h))
            })
    };
    let terms = &found["terms"];
    let short = terms["short"]["gain"]
        .as_str()
        .filter(|_| terms.is_object());
    let long = terms["long"]["gain"].as_str().filter(|_| terms.is_object());
    let price_hint = found["price"]
        .as_str()
        .map(|p| format!("at {} a share", v::money(Some(p), currency)));
    let spoken = if terms.is_object() {
        format!(
            "Proceeds {}, short-term gain {}, long-term gain {}",
            v::money(found["proceeds"].as_str(), currency),
            short.map_or(v::MISSING.into(), |g| v::money_signed(g, currency)),
            long.map_or(v::MISSING.into(), |g| v::money_signed(g, currency)),
        )
    } else {
        "Estimate: no close yet, so no proceeds or gain.".into()
    };
    let mut out = div()
        .id("sell-result")
        .role(gpui::Role::Status)
        .aria_label(spoken)
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(figure(
                    "Proceeds",
                    money_cell(found["proceeds"].as_str(), currency, cx),
                    price_hint,
                ))
                .child(figure(
                    "Cost basis",
                    money_cell(found["cost_basis"].as_str(), currency, cx),
                    None,
                )),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(figure("Short-term gain", gain(short, currency, cx), None))
                .child(figure("Long-term gain", gain(long, currency, cx), None)),
        );
    for line in estimate_notes(found, choosing) {
        out = out.child(div().text_sm().text_color(muted).child(line));
    }
    let lots = rows(&found["lots"]);
    let unallocated = &found["unallocated"];
    if !lots.is_empty() || unallocated.is_object() {
        let head = div()
            .flex()
            .gap_2()
            .text_xs()
            .text_color(muted)
            .child(div().w(rems(7.)).flex_shrink_0().child("Lot"))
            .child(
                div()
                    .w(rems(5.5))
                    .flex_shrink_0()
                    .text_right()
                    .child("Shares used"),
            )
            .child(
                div()
                    .w(rems(5.5))
                    .flex_shrink_0()
                    .text_right()
                    .child("Gain"),
            )
            .child(div().flex_1().min_w_0().child("Term"));
        let mut table = div()
            .id("sell-lots")
            .role(gpui::Role::Table)
            .aria_label("Lots it uses")
            .flex()
            .flex_col()
            .gap_1()
            .child(head);
        let row = |lot: String, used: String, g: Div, term: String| {
            div()
                .flex()
                .items_start()
                .gap_2()
                .text_sm()
                .child(div().w(rems(7.)).flex_shrink_0().child(lot))
                .child(div().w(rems(5.5)).flex_shrink_0().text_right().child(used))
                .child(
                    div()
                        .w(rems(5.5))
                        .flex_shrink_0()
                        .flex()
                        .justify_end()
                        .child(g),
                )
                .child(div().flex_1().min_w_0().text_xs().child(term))
        };
        for lot in lots {
            let name = [
                v::date(text(lot, "acquired_on")),
                text(lot, "plan").to_owned(),
            ]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
            let term = if lot["term"] == "long" {
                "Long".to_string()
            } else {
                format!("Short · long from {}", v::date(text(lot, "long_from")))
            };
            table = table.child(row(
                name,
                format!(
                    "{} of {}",
                    v::units(text(lot, "quantity")),
                    v::units(text(lot, "lot_quantity_left"))
                ),
                gain(lot["gain"].as_str(), currency, cx),
                term,
            ));
        }
        if unallocated.is_object() {
            table = table.child(row(
                "Not in a lot".into(),
                v::units(text(unallocated, "quantity")),
                div().text_color(muted).child("gain unknown"),
                v::MISSING.into(),
            ));
        }
        out = out.child(table);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shares_are_typed_as_the_web_reads_them() {
        for ok in ["50", "0.5", "12.25", "100"] {
            assert!(is_shares(ok), "{ok}");
        }
        for bad in ["", "0", "0.00", "1.", ".5", "-3", "1,000", "abc"] {
            assert!(!is_shares(bad), "{bad}");
        }
    }

    #[test]
    fn the_request_names_a_method_or_the_lots() {
        assert_eq!(
            estimate_body("50", "fifo", &[]).unwrap(),
            json!({"quantity":"50","method":"fifo"})
        );
        let chosen = vec![
            ("lot-1".to_string(), "21".to_string()),
            ("lot-2".to_string(), "".to_string()),
            (UNALLOCATED.to_string(), "4".to_string()),
        ];
        assert_eq!(
            estimate_body("25", "choose", &chosen).unwrap(),
            json!({"quantity":"25","lots":[{"lot_id":"lot-1","quantity":"21"},{"lot_id":"unallocated","quantity":"4"}]})
        );
        assert!(estimate_body("25", "choose", &[]).is_none());
        assert!(estimate_body("2x", "fifo", &[]).is_none());
    }

    #[test]
    fn holdings_without_lots_say_why() {
        assert_eq!(
            no_estimate(&json!({"position_id":null,"lot_count":0})),
            Some("No lots")
        );
        assert_eq!(
            no_estimate(&json!({"position_id":"p","lot_count":3,"over_count":"2"})),
            Some("Its lots hold more than the account reports")
        );
        assert_eq!(
            no_estimate(&json!({"position_id":"p","lot_count":3,"over_count":"0"})),
            None
        );
    }

    #[test]
    fn the_notes_are_the_webs() {
        let found = json!({"symbol":"EXCO","lots_only":true,"not_in_lot":"10.0000","count":"157",
            "beyond_lots":"0","lot_shares":"147","from_tomorrow":"0","holdings_source":"feed",
            "reason":null,"no_basis_lots":1});
        assert_eq!(
            estimate_notes(&found, false),
            [
                "10 of 157 EXCO shares are not in a lot. This estimate draws on lots only; a sale recorded in Purser names which shares it sells.",
                "Your broker's own lot method decides which shares a sale uses.",
                "1 lot has no cost: left out of the gains.",
            ]
        );
    }
}
