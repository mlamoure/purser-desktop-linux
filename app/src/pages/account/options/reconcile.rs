//! Reconcile for a checking, savings, cash or credit-card account (server #1612, L134): choose
//! which not-cleared transactions the bank's figure includes, against the online balance or a
//! statement, until the two sides are the same.
//!
//! Every figure is the server's. `GET /accounts/{id}/not-cleared` lists the items;
//! `POST /accounts/{id}/reconcile` with `dry_run: true` and the ticked ids answers each change,
//! and Done and "Record … as an adjustment" send the question on screen again with
//! `dry_run: false`. The buttons work only while the figures answer what is ticked now
//! ([`Reconcile::fresh`]); until then the last figures stay, dimmed. Ticks and typing ask once
//! they pause, so a list of thousands costs one question, not one a row.
//!
//! On an account without a bank feed the statement is the only evidence (server #1665): the first
//! reconcile starts with every item ticked, and the person unticks what the statement lacks.
//!
//! A server of the release before has no such list; its answer (404) brings back the form of
//! that release ([`Options::older`]), which other kinds of account always use.
use super::*;
use crate::appearance::{hsla, tokens};
use crate::commands::{
    OpenItem, SelectFirst, SelectLast, SelectNext, SelectPageDown, SelectPageUp, SelectPrev,
};
use crate::kit::date_field::DateFieldEvent;
use crate::kit::field::segmented;
use crate::kit::sheet;
use crate::kit::table::{Column, Row as Line, Table, moved, text_width};
use crate::live::{self, LiveEvent};
use crate::net::NetError;
use crate::pages::account::Failure;
use gpui::{Rems, Role, ScrollStrategy, SharedString, UniformListScrollHandle, rems};
use gpui_component::input::InputEvent;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

/// The figures ask once ticking or typing the ending balance pauses this long.
const DEBOUNCE: Duration = Duration::from_millis(300);
/// How long the live socket may take to bring the list before it is read over REST.
const FIRST_ANSWER: Duration = Duration::from_secs(10);
/// The sheet is wider than the kit's where the page has room: its list has five columns.
const WIDEST: f32 = 640.0;
/// What the page keeps for itself beside the widest sheet.
const PAGE: f32 = 360.0;
/// From this width on the kind has its own column and the difference stands between the two
/// sides; under it they go below.
const WIDE: f32 = 600.0;
/// A row's height, and with a line under the payee.
const ONE_LINE: Rems = rems(2.25);
const TWO_LINES: Rems = rems(3.25);
/// Rows a Page Up or Page Down moves.
const PAGE_ROWS: isize = 8;

const TO: &[(&str, &str)] = &[("online", "Online balance"), ("statement", "A statement")];

/// The accounts whose sheet this is; the others keep the statement form.
pub(super) use crate::register::wire::clears as applies;

/// What the account is reconciled to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum To {
    Online,
    Statement,
}

/// One question to the server: the figures on screen answer it, and Done sends it again.
#[derive(Clone, Debug, PartialEq)]
struct Question {
    to: To,
    as_of: String,
    /// The bank's figure as a statement prints it; `None` while no ending balance is typed.
    balance: Option<String>,
    ids: Vec<String>,
}

impl Question {
    fn body(&self, dry_run: bool) -> Value {
        json!({
            "as_of": self.as_of,
            // Without an ending balance the server still adds up Purser's side; the answer's
            // difference is then not shown and nothing can be saved.
            "statement_balance": self.balance.as_deref().unwrap_or("0"),
            "included_ids": self.ids,
            "dry_run": dry_run,
        })
    }
}

/// The figures on screen: a question and the server's answer to it.
#[derive(Clone, Debug)]
struct Shown {
    question: Question,
    answer: Value,
}

impl Shown {
    /// The difference, `None` while there is no bank figure to compare with.
    fn difference(&self) -> Option<&str> {
        self.question.balance.as_ref()?;
        self.answer["adjustment"].as_str()
    }
}

pub(super) struct Reconcile {
    to: To,
    /// The server's answer to `not-cleared`; null before the first.
    list: Value,
    /// The widest texts of the list's kind and amount columns are among these.
    kinds: BTreeSet<String>,
    amounts: BTreeSet<String>,
    ticked: BTreeSet<String>,
    /// An account without a bank feed that was never reconciled: every item starts ticked.
    first: bool,
    /// What the person unticked of those: it stays so when another day lists it again.
    left_out: BTreeSet<String>,
    date: Entity<DateField>,
    date_problem: Option<String>,
    balance: Entity<InputState>,
    balance_problem: Option<String>,
    shown: Option<Shown>,
    /// The figures on screen answer what is ticked and typed now.
    fresh: bool,
    /// Bumped by each read and question; an older answer is dropped.
    asked: u64,
    /// A question is with the server. One at a time: over thousands of items it takes the server
    /// seconds, and questions sent meanwhile would queue there.
    asking: bool,
    /// Something changed meanwhile: its answer asks again, for what is ticked and typed then.
    again: bool,
    /// The list is being read: its answer asks for the figures.
    reading: bool,
    /// The list was read again because the server refused an id: the next refusal is said.
    reread: bool,
    /// Why the list or the figures could not be read.
    failed: Option<String>,
    timer: Option<gpui::Task<()>>,
    live: Option<live::Subscription>,
    /// The subscription's first answer is the read under way; the timer reads over REST should
    /// none come.
    by_live: Option<gpui::Task<()>>,
    focus: FocusHandle,
    row: usize,
    scroll: UniformListScrollHandle,
    /// The page's width as last drawn, which the sheet shares.
    room: Rc<Cell<gpui::Pixels>>,
    /// Put the focus in the first control once the list is in.
    place_focus: bool,
}

fn items(list: &Value) -> impl Iterator<Item = &Value> {
    list["items"].as_array().into_iter().flatten()
}

fn id_of(item: &Value) -> &str {
    item["transaction_id"].as_str().unwrap_or_default()
}

/// The list's read: without a day, the server takes the online balance's.
fn list_query(as_of: Option<&str>) -> Vec<(&'static str, &str)> {
    as_of.map(|d| ("as_of", d)).into_iter().collect()
}

fn count(list: &Value) -> usize {
    list["items"].as_array().map_or(0, Vec::len)
}

/// Which items start ticked.
#[derive(Clone, Copy)]
struct Start<'a> {
    to: To,
    /// [`Reconcile::first`] and [`Reconcile::left_out`].
    first: bool,
    left_out: &'a BTreeSet<String>,
}

impl Start<'_> {
    /// Every item on the first reconcile of an account without a bank feed, but what the person
    /// unticked; else the bank pendings of an account whose online balance includes them.
    fn ticks(self, list: &Value) -> BTreeSet<String> {
        let pendings = self.to == To::Online && list["online_balance"]["includes_pending"] == true;
        items(list)
            .filter(|i| {
                if self.first {
                    !self.left_out.contains(id_of(i))
                } else {
                    pendings && i["kind"] == "pending_at_bank"
                }
            })
            .map(|i| id_of(i).to_string())
            .collect()
    }

    /// The ticks once the list is read again: those still listed, and an item listed for the
    /// first time as it starts.
    fn carried(self, ticked: &BTreeSet<String>, before: &Value, after: &Value) -> BTreeSet<String> {
        let known: BTreeSet<&str> = items(before).map(id_of).collect();
        items(after)
            .map(id_of)
            .filter(|id| ticked.contains(*id))
            .map(String::from)
            .chain(
                self.ticks(after)
                    .into_iter()
                    .filter(|id| !known.contains(id.as_str())),
            )
            .collect()
    }

    /// The ticks after choosing the online balance or a statement: the bank's pendings start
    /// again as that figure has them, the person's other ticks stay.
    fn switched(self, ticked: &BTreeSet<String>, list: &Value) -> BTreeSet<String> {
        items(list)
            .filter(|i| i["kind"] != "pending_at_bank")
            .map(id_of)
            .filter(|id| ticked.contains(*id))
            .map(String::from)
            .chain(self.ticks(list))
            .collect()
    }
}

/// The box over the list: every item ticked, none, or some.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum All {
    None,
    Some,
    Every,
}

/// An item's payee; a transfer without one by its other account, anything else by the bank's
/// text or, failing that, its kind.
fn payee(item: &Value) -> String {
    let said = |k: &str| {
        item[k]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
    };
    said("payee")
        .or_else(|| {
            let credit = v::sign(item["amount"].as_str().unwrap_or("0")) > 0;
            said("transfer_account").map(|a| crate::register::rows::transfer_label(&a, credit))
        })
        .or_else(|| said("description"))
        .or_else(|| said("kind_label"))
        .unwrap_or_default()
}

const LIST_CHANGED: &str = "The list has changed. Check the figures again.";
const FUTURE: &str = "The ending date is in the future.";

/// The list with nothing in it; its day without the year when that is this year, as the web's.
fn empty_words(list: &Value, today: &str) -> String {
    let this_year = today.get(..4).and_then(|y| y.parse().ok()).unwrap_or(0);
    let day = v::date_in_year(list["as_of"].as_str().unwrap_or_default(), this_year);
    format!("No transactions to clear on or before {day}.")
}

/// The refusal that names an item: it cleared, moved or went since the list was read, or can no
/// longer be marked. Told from the ids it names, not from its words.
fn names_an_item(e: &crate::bills::Failure, ids: &[String]) -> bool {
    matches!(e.net.as_deref(), Some(NetError::Status(422, detail))
        if ids.iter().any(|id| detail.contains(id.as_str())))
}

/// A refused question in the web dialog's words; `ids` are the ones it sent.
fn refusal(e: &crate::bills::Failure, ids: &[String]) -> String {
    if names_an_item(e, ids) {
        LIST_CHANGED.into()
    } else {
        sentence(e)
    }
}

/// What the account page says when the sheet is done: the figure reconciled to, and the
/// adjustment when one was posted, both as the server answers them.
fn result_words(done: &Value, currency: &str) -> String {
    let mut words = format!(
        "Reconciled to {} as of {}.",
        v::money(done["target_balance"].as_str(), currency),
        v::date_opt(done["as_of"].as_str())
    );
    if let Some(a) = done["adjustment"].as_str().filter(|a| v::sign(a) != 0) {
        words.push_str(&format!(
            " Adjustment recorded: {}.",
            v::money(Some(a), currency)
        ));
    }
    words
}

fn sentence(e: &crate::bills::Failure) -> String {
    match e.net.as_deref() {
        // A day past the ledger's own today, which the field's bound let through.
        Some(NetError::Status(422, detail)) if detail.contains("is in the future") => FUTURE.into(),
        Some(net) => crate::kit::notice::error_sentence(net).0,
        None => e.words.clone(),
    }
}

fn width_in(room: gpui::Pixels) -> gpui::Pixels {
    (room - px(PAGE)).clamp(px(sheet::WIDTH), px(WIDEST))
}

impl Reconcile {
    fn start(&self) -> Start<'_> {
        Start {
            to: self.to,
            first: self.first,
            left_out: &self.left_out,
        }
    }

    /// The box over the list. What is ticked is always listed, so the two counts say it.
    fn all(&self) -> All {
        match self.ticked.len() {
            0 => All::None,
            n if n == count(&self.list) => All::Every,
            _ => All::Some,
        }
    }

    /// Tick or untick these ids; on a first reconcile an unticked one is remembered.
    fn tick(&mut self, ids: Vec<String>, on: bool) {
        for id in ids {
            if on {
                self.left_out.remove(&id);
                self.ticked.insert(id);
            } else {
                self.ticked.remove(&id);
                if self.first {
                    self.left_out.insert(id);
                }
            }
        }
    }

    /// The read's day: the server's choice for the online balance, the ending date otherwise.
    fn day(&self, cx: &App) -> Option<String> {
        match self.to {
            To::Online => None,
            To::Statement => self.date.read(cx).value().map(String::from),
        }
    }

    /// The difference on screen, when it answers what is ticked now.
    fn difference(&self) -> Option<&str> {
        self.shown.as_ref().filter(|_| self.fresh)?.difference()
    }

    fn can_finish(&self) -> bool {
        self.difference().is_some_and(|d| v::sign(d) == 0)
    }

    fn can_record(&self) -> bool {
        self.difference().is_some_and(|d| v::sign(d) != 0)
    }

    /// What is ticked and typed now; `None` without a day to ask for.
    fn question(&self, cx: &App) -> Option<Question> {
        let ids = self.ticked.iter().cloned().collect();
        let online = &self.list["online_balance"];
        Some(match self.to {
            To::Online => Question {
                to: self.to,
                as_of: online["balance_date"].as_str()?.to_string(),
                balance: Some(online["statement_balance"].as_str()?.to_string()),
                ids,
            },
            To::Statement => {
                let typed = self.balance.read(cx).value().trim().to_string();
                Question {
                    to: self.to,
                    as_of: self.date.read(cx).value()?.to_string(),
                    balance: Some(typed).filter(|t| !t.is_empty() && money_problem(t).is_none()),
                    ids,
                }
            }
        })
    }
}

impl Options {
    /// Open the sheet: its controls, then the list.
    pub(super) fn start_reconcile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let today = self.today.clone();
        let date = cx.new(|cx| {
            let mut f = DateField::new("Ending date", Some(today.clone()), &today, window, cx);
            f.bounds(None, Some(today.clone()), window, cx);
            f.late_words(FUTURE);
            f
        });
        cx.subscribe(&date, |this, _, ev: &DateFieldEvent, cx| {
            let DateFieldEvent::Changed(day) = ev;
            let Some(r) = &mut this.reconcile else { return };
            r.date_problem = day.is_none().then(|| "Enter the ending date.".to_string());
            this.problem = None;
            this.read_not_cleared(cx);
        })
        .detach();
        let balance = crate::kit::field::money_input("", "1250.00", window, cx);
        cx.subscribe(&balance, |this, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                this.balance_typed(cx);
            }
        })
        .detach();
        cx.subscribe(&live::hub(cx), |this, _, ev: &LiveEvent, cx| {
            let Some(r) = &this.reconcile else { return };
            match ev {
                LiveEvent::Answer {
                    id, status, body, ..
                } if r.live.as_ref().is_some_and(|s| s.id() == id) => {
                    if r.by_live.is_some() {
                        this.first_answer(*status, body, cx);
                    } else if *status == 200
                        // The first answer may repeat the list just read; a save in progress
                        // decides.
                        && !this.waiting
                        && !r.list.is_null()
                        && r.list != **body
                    {
                        this.take_list(body.as_ref().clone(), cx);
                    }
                }
                LiveEvent::StateChanged if r.by_live.is_some() && !live::is_open(cx) => {
                    this.read_over_rest(cx);
                }
                _ => {}
            }
        })
        .detach();
        let room = Rc::new(Cell::new(window.viewport_size().width));
        self.reconcile = Some(Reconcile {
            to: To::Online,
            list: Value::Null,
            kinds: BTreeSet::new(),
            amounts: BTreeSet::new(),
            ticked: BTreeSet::new(),
            first: crate::register::wire::cleared_by_hand(&self.detail)
                && self.detail["last_reconciled_on"].is_null(),
            left_out: BTreeSet::new(),
            date,
            date_problem: None,
            balance,
            balance_problem: None,
            shown: None,
            fresh: false,
            asked: 0,
            asking: false,
            again: false,
            reading: false,
            reread: false,
            failed: None,
            timer: None,
            live: None,
            by_live: None,
            focus: cx.focus_handle().tab_stop(true),
            row: 0,
            scroll: UniformListScrollHandle::new(),
            room,
            place_focus: true,
        });
        window.focus(&self.focus, cx);
        self.read_not_cleared(cx);
    }

    /// Read the list again (the day changed, or the server named an item it no longer lists).
    /// Once: the subscription's first answer is the list, so REST is asked only without a socket.
    fn read_not_cleared(&mut self, cx: &mut Context<Self>) {
        let path = self.list_path();
        let Some(r) = &mut self.reconcile else { return };
        r.fresh = false;
        r.timer = None;
        r.by_live = None;
        r.asked += 1;
        let day = r.day(cx);
        r.reading = r.to == To::Online || day.is_some();
        if !r.reading {
            cx.notify();
            return;
        }
        let query = list_query(day.as_deref());
        r.live = Some(live::subscribe(
            cx,
            "not-cleared",
            &path,
            live::protocol::query(&query),
        ));
        if live::is_open(cx) {
            r.by_live = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(FIRST_ANSWER).await;
                this.update(cx, |this, cx| this.read_over_rest(cx)).ok();
            }));
        } else {
            self.read_over_rest(cx);
        }
        cx.notify();
    }

    fn list_path(&self) -> String {
        format!("/accounts/{}/not-cleared", self.id)
    }

    fn read_over_rest(&mut self, cx: &mut Context<Self>) {
        let path = self.list_path();
        let backend = self.backend.clone();
        let Some(r) = &mut self.reconcile else { return };
        r.by_live = None;
        let asked = r.asked;
        let read = crate::bills::with_query(&path, &list_query(r.day(cx).as_deref()));
        send(backend, "GET", read, None, cx, move |this, answer, cx| {
            if this.reconcile.as_ref().is_some_and(|r| r.asked == asked) {
                this.list_read(answer, cx);
            }
        });
    }

    /// The subscription's first answer, while it is the read.
    fn first_answer(&mut self, status: u16, body: &Value, cx: &mut Context<Self>) {
        // The request refreshes the token.
        if status == 401 {
            self.read_over_rest(cx);
            return;
        }
        self.list_read(
            if status == 200 {
                Ok(body.clone())
            } else {
                let detail = crate::net::error_detail(body).unwrap_or_default();
                Err(Failure::from_net(NetError::Status(status, detail)))
            },
            cx,
        );
    }

    fn list_read(&mut self, answer: Result<Value, Failure>, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reconcile else { return };
        r.reading = false;
        r.by_live = None;
        match answer {
            Ok(list) => self.take_list(list, cx),
            // A server of the release before: its own form (server decision 312).
            Err(e)
                if r.list.is_null()
                    && matches!(e.net.as_deref(), Some(NetError::Status(404, _))) =>
            {
                self.reconcile = None;
                self.older = true;
                self.built = false;
            }
            Err(e) => r.failed = Some(sentence(&e)),
        }
        cx.notify();
    }

    fn take_list(&mut self, list: Value, cx: &mut Context<Self>) {
        let currency = self.currency();
        let Some(r) = &mut self.reconcile else { return };
        r.failed = None;
        r.reading = false;
        // No usable online balance (any more): a statement is what is left.
        let lost = r.to == To::Online && list["online_balance"].is_null();
        if lost {
            r.to = To::Statement;
        }
        r.ticked = r.start().carried(&r.ticked, &r.list, &list);
        r.kinds = items(&list).map(|i| plain(&i["kind_label"])).collect();
        // A tabular figure is as wide as its zero, so thousands of amounts are a few widths.
        r.amounts = items(&list)
            .map(|i| {
                v::money(i["amount"].as_str(), &currency).replace(|c: char| c.is_ascii_digit(), "0")
            })
            .collect();
        let day = list["as_of"].as_str().map(String::from);
        r.list = list;
        r.row = moved(r.row, 0, count(&r.list));
        if lost && day != r.day(cx) {
            self.read_not_cleared(cx);
            return;
        }
        self.ask_figures(cx);
    }

    /// Ask the server for the figures of what is ticked and typed now.
    fn ask_figures(&mut self, cx: &mut Context<Self>) {
        let path = format!("/accounts/{}/reconcile", self.id);
        let backend = self.backend.clone();
        let Some(r) = &mut self.reconcile else { return };
        r.fresh = false;
        r.timer = None;
        r.asked += 1;
        let asked = r.asked;
        cx.notify();
        r.again = false;
        let Some(question) = r.question(cx) else {
            return;
        };
        if r.asking {
            r.again = true;
            return;
        }
        r.asking = true;
        let body = question.body(true);
        send(
            backend,
            "POST",
            path,
            Some(body),
            cx,
            move |this, answer, cx| {
                let Some(r) = &mut this.reconcile else { return };
                r.asking = false;
                if r.asked != asked {
                    // Ticking on, or reading the list, asks by itself.
                    if r.again && r.timer.is_none() && !r.reading {
                        this.ask_figures(cx);
                    }
                    return;
                }
                match answer {
                    Ok(answer) => {
                        r.shown = Some(Shown { question, answer });
                        r.fresh = true;
                        r.reread = false;
                        r.failed = None;
                    }
                    Err(e) if !r.reread && names_an_item(&e, &question.ids) => {
                        r.reread = true;
                        this.read_not_cleared(cx);
                    }
                    Err(e) => r.failed = Some(refusal(&e, &question.ids)),
                }
                cx.notify();
            },
        );
    }

    fn balance_typed(&mut self, cx: &mut Context<Self>) {
        if let Some(r) = &mut self.reconcile {
            r.balance_problem = None;
        }
        self.ask_after_pause(cx);
    }

    /// Something ticked or typed: ask once it pauses.
    fn ask_after_pause(&mut self, cx: &mut Context<Self>) {
        self.problem = None;
        let Some(r) = &mut self.reconcile else { return };
        // No figures asked for before this change may answer for it.
        r.fresh = false;
        if !r.reading {
            r.asked += 1;
        }
        r.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DEBOUNCE).await;
            this.update(cx, |this, cx| {
                if let Some(r) = &mut this.reconcile {
                    if let Some(problem) = money_problem(&r.balance.read(cx).value()) {
                        r.balance_problem = Some(problem.into());
                    }
                    this.ask_again(cx);
                }
            })
            .ok();
        }));
        cx.notify();
    }

    fn reconcile_to(&mut self, to: To, window: &mut Window, cx: &mut Context<Self>) {
        self.problem = None;
        let Some(r) = &mut self.reconcile else { return };
        if r.to == to || self.waiting {
            return;
        }
        r.to = to;
        r.ticked = r.start().switched(&r.ticked, &r.list);
        if to == To::Statement {
            r.balance.update(cx, |s, cx| s.focus(window, cx));
        }
        self.read_not_cleared(cx);
    }

    fn toggle_item(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.waiting {
            return;
        }
        let Some(r) = &mut self.reconcile else { return };
        let Some(id) = items(&r.list).nth(ix).map(|i| id_of(i).to_string()) else {
            return;
        };
        r.row = ix;
        let on = !r.ticked.contains(&id);
        r.tick(vec![id], on);
        self.ask_after_pause(cx);
    }

    /// The box over the list: tick every item, or none when every one is ticked.
    fn toggle_all(&mut self, cx: &mut Context<Self>) {
        if self.waiting {
            return;
        }
        let Some(r) = &mut self.reconcile else { return };
        let ids = items(&r.list).map(|i| id_of(i).to_string()).collect();
        r.tick(ids, r.all() != All::Every);
        self.ask_after_pause(cx);
    }

    /// After ticking or typing: the figures again, or the list first when the one on
    /// screen is another day's (its read failed). While it is being read, its answer asks.
    fn ask_again(&mut self, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reconcile else { return };
        let day = match r.to {
            To::Online => r.list["online_balance"]["balance_date"]
                .as_str()
                .map(String::from),
            To::Statement => r.day(cx),
        };
        if r.reading {
            cx.notify();
        } else if r.list["as_of"].as_str() == day.as_deref() {
            self.ask_figures(cx);
        } else {
            self.read_not_cleared(cx);
        }
    }

    fn move_item(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(r) = &mut self.reconcile {
            r.row = moved(r.row, by, count(&r.list));
            r.scroll.scroll_to_item(r.row, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    /// Done, Ctrl+Enter (`record` false: only at no difference) or Record … as an adjustment:
    /// the question on screen again, for good.
    fn commit(&mut self, record: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reconcile else { return };
        // A date typed without leaving its field counts (Ctrl+Enter from the field).
        if r.to == To::Statement {
            let typed = r.date.read(cx).current(cx);
            match typed {
                Ok(Some(day)) if Some(day.as_str()) != r.date.read(cx).value() => {
                    r.date
                        .update(cx, |d, cx| d.set_quietly(Some(day), window, cx));
                    r.date_problem = None;
                    self.read_not_cleared(cx);
                    return;
                }
                Ok(Some(_)) => {}
                Ok(None) => {
                    r.date_problem = Some("Enter the ending date.".into());
                    cx.notify();
                    return;
                }
                Err(e) => {
                    r.date_problem = Some(e);
                    cx.notify();
                    return;
                }
            }
            if r.balance.read(cx).value().trim().is_empty() {
                r.balance_problem = Some("Enter the ending balance.".into());
                cx.notify();
                return;
            }
        }
        let allowed = if record {
            r.can_record()
        } else {
            r.can_finish()
        };
        let Some(Shown { question, .. }) = r.shown.clone().filter(|_| allowed && !self.waiting)
        else {
            return;
        };
        self.waiting = true;
        self.problem = None;
        cx.notify();
        send(
            self.backend.clone(),
            "POST",
            format!("/accounts/{}/reconcile", self.id),
            Some(question.body(false)),
            cx,
            move |this, answer, cx| {
                this.waiting = false;
                match answer {
                    Ok(done) => {
                        let words = result_words(&done, &this.currency());
                        this.finish(Some(words), None, cx);
                    }
                    Err(e) => {
                        this.problem = Some(refusal(&e, &question.ids));
                        // What changed meanwhile was not taken in while this was on its way.
                        this.read_not_cleared(cx);
                    }
                }
                cx.notify();
            },
        );
    }
}

// ---- Drawing -----------------------------------------------------------------------------------

/// The figures in one sentence for assistive technology.
fn spoken(s: &Shown, currency: &str) -> String {
    let a = &s.answer;
    let money = |k: &str| v::money_spoken(a[k].as_str(), currency);
    let mut out = format!(
        "Cleared in Purser, with what you ticked, {}. Cleared {}. Ticked, {}, {}.",
        money("ledger_balance"),
        money("cleared_balance"),
        plain(&a["included_count"]),
        money("included_total"),
    );
    if let Some(d) = s.difference() {
        let (label, day) = bank_words(&s.question);
        out.push_str(&format!(
            " {}. {label} {}, {day}.",
            if v::sign(d) == 0 {
                "Same".into()
            } else {
                format!("Difference {}", v::money_spoken(Some(d), currency))
            },
            money("target_balance")
        ));
    }
    out
}

/// The bank side's name and its date in words.
fn bank_words(q: &Question) -> (&'static str, String) {
    let day = v::date(&q.as_of);
    match q.to {
        To::Online => ("Online balance", format!("as of {day}")),
        To::Statement => ("Statement balance", format!("ending {day}")),
    }
}

impl Options {
    pub(super) fn reconcile_sheet(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(r) = &mut self.reconcile else {
            return div().into_any_element();
        };
        if r.place_focus && !r.list.is_null() {
            r.place_focus = false;
            // Only while nobody moved it: the list, or the ending balance to type.
            if self.focus.is_focused(window) {
                if r.to == To::Statement {
                    r.balance.update(cx, |s, cx| s.focus(window, cx));
                } else if count(&r.list) > 0 {
                    window.focus(&r.focus, cx);
                }
            }
        }
        let r = self.reconcile.as_ref().expect("just read");
        let currency = self.currency();
        let width = width_in(r.room.get());
        let wide = width >= px(WIDE);
        let mut form = Sheet::new("account-sheet", "Reconcile")
            .context(plain(&self.detail["name"]))
            .buttons("options")
            .focus(&self.focus)
            .width(width)
            .over_page();
        if r.list.is_null() {
            if r.failed.is_none() {
                form = form.child(note("Loading…", cx));
            }
        } else {
            form = form
                .child(self.reconcile_target(r, cx))
                .child(self.reconcile_figures(r, wide, cx))
                .child(self.reconcile_heading(r, cx))
                .list(self.reconcile_items(r, wide, window, cx));
        }
        let record = r.shown.as_ref().and_then(|s| {
            let d = s.difference().filter(|d| v::sign(d) != 0)?;
            Some(format!(
                "Record {} as an adjustment",
                v::money(Some(d), &currency)
            ))
        });
        // The figures are the last good day's: a refused date in the field saves nothing.
        let date = r.date.read(cx);
        let dated = r.to == To::Online || date.error().is_none() || date.current(cx).is_ok();
        if let Some(words) = record {
            form = form.other(
                words,
                r.can_record() && dated && !self.waiting,
                ui::pressed(cx, |this, w, cx| this.commit(true, w, cx)),
            );
        }
        let room = r.room.clone();
        let this = cx.entity().downgrade();
        let form = form
            .next_on_enter([r.balance.read(cx).focus_handle(cx)])
            .error(self.problem.clone().or_else(|| r.failed.clone()))
            .save("Done", r.can_finish() && dated, self.waiting)
            .on_save(ui::pressed(cx, |this, w, cx| this.commit(false, w, cx)))
            .on_cancel(ui::pressed(cx, |this, w, cx| this.cancel(w, cx)))
            .render(cx);
        div()
            .absolute()
            .inset_0()
            // The page's width, measured as it is drawn; one that changes the sheet's draws it
            // again.
            .child(
                gpui::canvas(
                    move |b, _, cx| {
                        let was = room.replace(b.size.width);
                        if width_in(was) != width_in(b.size.width) {
                            cx.defer(move |cx| {
                                this.update(cx, |_, cx| cx.notify()).ok();
                            });
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(form)
            .into_any_element()
    }

    /// "Reconcile to": the online balance with its figure and day, or a statement's two fields.
    fn reconcile_target(&self, r: &Reconcile, cx: &mut Context<Self>) -> gpui::Div {
        let mut out = div().flex().flex_col().gap_3();
        let online = &r.list["online_balance"];
        if !online.is_null() {
            let chosen = if r.to == To::Online {
                "online"
            } else {
                "statement"
            };
            let figure = format!(
                "{} as of {}",
                v::money(online["balance"].as_str(), &self.currency()),
                v::date_opt(online["balance_date"].as_str())
            );
            out = out.child(
                Field::new("reconcile-to-box", "Reconcile to")
                    .child(segmented(
                        "reconcile-to",
                        "Reconcile to",
                        TO,
                        chosen,
                        cx,
                        |this: &mut Self, key, w, cx| {
                            let to = if key == "online" {
                                To::Online
                            } else {
                                To::Statement
                            };
                            this.reconcile_to(to, w, cx)
                        },
                    ))
                    .when(r.to == To::Online, |f| {
                        f.child(
                            div()
                                .id("reconcile-online")
                                .debug_selector(|| "reconcile-online".into())
                                .text_sm()
                                .child(figure),
                        )
                    }),
            );
        }
        if r.to == To::Statement {
            let mut balance = Field::new("reconcile-balance-box", "Ending balance")
                .error(r.balance_problem.clone())
                .child(text_input(
                    "reconcile-balance",
                    "Ending balance",
                    &r.balance,
                ));
            if self.detail["type"] == "credit_card" {
                balance = balance.help(
                    "Enter the amount owed as a positive number, or a credit balance as a negative number.",
                );
            }
            out = out.child(
                div()
                    .flex()
                    .items_start()
                    .gap_3()
                    .child(
                        div().flex_1().min_w_0().child(
                            Field::new("reconcile-date-box", "Ending date")
                                .error(r.date_problem.clone())
                                .child(tag("reconcile-date", r.date.clone()).w_full()),
                        ),
                    )
                    .child(div().flex_1().min_w_0().child(balance)),
            );
        }
        out
    }

    /// The two sides and what is between them, as the server last answered.
    fn reconcile_figures(
        &self,
        r: &Reconcile,
        wide: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let t = tokens(cx);
        let currency = self.currency();
        let panel = div()
            .id("reconcile-figures")
            .debug_selector(|| "reconcile-figures".into())
            .role(Role::Status)
            .flex_none()
            .px_3()
            .py_2()
            .rounded_md()
            .border_1()
            .border_color(hsla(t.border));
        let Some(s) = &r.shown else {
            let words = if r.failed.is_some() {
                v::MISSING
            } else {
                "Loading…"
            };
            return panel.child(note(words, cx));
        };
        let a = &s.answer;
        let muted = |text: String| {
            div()
                .text_xs()
                .text_color(hsla(t.text_secondary))
                .child(text)
        };
        let figure = |amount: Option<&str>| {
            div()
                .text_xl()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .when(amount.is_some_and(v::is_negative), |d| {
                    d.text_color(hsla(t.negative))
                })
                .child(v::money(amount, &currency))
        };
        let part = |label: String, amount: Option<&str>| {
            div()
                .flex()
                .justify_between()
                .gap_4()
                .child(muted(label))
                .child(muted(v::money(amount, &currency)))
        };
        let (bank, day) = bank_words(&s.question);
        let purser = div()
            .flex_1()
            .min_w_0()
            .child(muted("Cleared in Purser, with what you ticked".into()))
            .child(figure(a["ledger_balance"].as_str()))
            .child(
                div()
                    .max_w(rems(15.))
                    .child(part("Cleared".into(), a["cleared_balance"].as_str()))
                    .child(part(
                        format!("Ticked · {}", plain(&a["included_count"])),
                        a["included_total"].as_str(),
                    )),
            );
        let target = s
            .question
            .balance
            .as_ref()
            .and_then(|_| a["target_balance"].as_str());
        let bank = div()
            .flex_none()
            .text_right()
            .child(muted(bank.into()))
            .child(figure(target))
            .child(muted(day));
        // As the account page's balance line draws the same two states.
        let between = s.difference().map(|d| {
            let same = v::sign(d) == 0;
            let words = if same {
                "✓ Same".to_string()
            } else {
                format!("Difference {}", v::money(Some(d), &currency))
            };
            div()
                .flex_none()
                .debug_selector(move || {
                    if same {
                        "reconcile-same".into()
                    } else {
                        "reconcile-difference".into()
                    }
                })
                .px_3()
                .py_1()
                .rounded_full()
                .border_1()
                .border_color(hsla(t.border))
                .text_sm()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .whitespace_nowrap()
                .when(same, |d| d.text_color(hsla(t.positive)))
                .child(words)
        });
        let sides = div().flex().items_center().gap_3();
        let panel = panel
            .aria_label(spoken(s, &currency))
            // The last figures stay until the answer to what changed.
            .when(!r.fresh, |d| d.opacity(0.6));
        if wide {
            return panel.child(sides.child(purser).children(between).child(bank));
        }
        panel
            .flex()
            .flex_col()
            .gap_2()
            .child(sides.child(purser).child(bank))
            .children(between.map(|b| div().flex().justify_center().child(b)))
    }

    fn reconcile_heading(&self, r: &Reconcile, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .flex()
            .flex_wrap()
            .items_baseline()
            .justify_between()
            .gap_x_4()
            .child(ui::heading("reconcile-not-cleared", 2, "Not cleared"))
            // The empty list says its day itself.
            .children((count(&r.list) > 0).then(|| {
                note(
                    format!(
                        "{} dated on or before {}",
                        count(&r.list),
                        v::date_opt(r.list["as_of"].as_str())
                    ),
                    cx,
                )
            }))
    }

    fn reconcile_items(
        &self,
        r: &Reconcile,
        wide: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let widest = |texts: &BTreeSet<String>| {
            texts
                .iter()
                .map(|x| text_width(x, rems(0.875), rems(4.), window, cx))
                .fold(rems(4.), |a, b| if b.0 > a.0 { b } else { a })
        };
        let mut columns = vec![
            Column::whole("tick", "", rems(1.25)),
            Column::date("date", "Date"),
            Column::fill("payee", "Payee"),
        ];
        if wide {
            columns.push(Column::whole("kind", "", widest(&r.kinds)));
        }
        // As wide as its longest amount, the payee taking the rest.
        columns.push(Column::number("amount", "Amount", widest(&r.amounts)));
        // One height for every row: with a line under the payee where any item has one.
        let two =
            !wide || items(&r.list).any(|i| i["memo"].as_str().is_some_and(|m| !m.is_empty()));
        let height = if two { TWO_LINES } else { ONE_LINE };
        let focused = r.focus.is_focused(window);
        let n = count(&r.list);
        let sheet = cx.entity();
        let mut table = Table::new("reconcile-items", "Not cleared", columns)
            .lazy_rows(n, height, &r.scroll, move |ix, _, cx| {
                sheet.update(cx, |this, cx| this.reconcile_item(ix, wide, cx))
            })
            .focused((focused && n > 0).then_some(r.row))
            .end_width(rems(0.))
            .empty(empty_words(&r.list, &self.today));
        if n > 0 {
            let all = r.all();
            table = table.track_focus(&r.focus).head(
                "tick",
                tag(
                    "reconcile-all",
                    Checkbox::new("reconcile-all")
                        .accessibility_label("All")
                        .checked(all == All::Every)
                        .indeterminate(all == All::Some)
                        .disabled(self.waiting)
                        .on_press(ui::pressed(cx, |this, _, cx| this.toggle_all(cx))),
                ),
            );
        }
        table
            .render(window, cx)
            .text_sm()
            .rounded_sm()
            .border_1()
            .border_color(ui::focus_border(focused, cx))
            // Space on the box over the list is the box's own.
            .on_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, window, cx| {
                if e.keystroke.key == "space"
                    && e.keystroke.modifiers == gpui::Modifiers::none()
                    && this.on_items(window)
                {
                    cx.stop_propagation();
                    this.toggle_focused(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &OpenItem, _, cx| this.toggle_focused(cx)))
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.move_item(1, cx)))
            .on_action(cx.listener(|this, _: &SelectPrev, _, cx| this.move_item(-1, cx)))
            .on_action(cx.listener(|this, _: &SelectPageDown, _, cx| this.move_item(PAGE_ROWS, cx)))
            .on_action(cx.listener(|this, _: &SelectPageUp, _, cx| this.move_item(-PAGE_ROWS, cx)))
            .on_action(cx.listener(|this, _: &SelectFirst, _, cx| this.move_item(-100_000, cx)))
            .on_action(cx.listener(|this, _: &SelectLast, _, cx| this.move_item(100_000, cx)))
            .into_any_element()
    }

    /// Item `ix` as a line of the list.
    fn reconcile_item(&self, ix: usize, wide: bool, cx: &mut Context<Self>) -> Line {
        let item = self
            .reconcile
            .as_ref()
            .and_then(|r| r.list["items"].get(ix))
            .unwrap_or(&Value::Null);
        let on = self
            .reconcile
            .as_ref()
            .is_some_and(|r| r.ticked.contains(id_of(item)));
        let t = tokens(cx);
        let currency = self.currency();
        let name = payee(item);
        let date = v::date_opt(item["date"].as_str());
        let kind = plain(&item["kind_label"]);
        let memo = plain(&item["memo"]);
        let amount = item["amount"].as_str();
        let joined = |parts: &[&String], by: &str| {
            let said: Vec<&str> = parts
                .iter()
                .map(|s| s.as_str())
                .filter(|s| !s.is_empty())
                .collect();
            said.join(by)
        };
        let state = if on { "ticked" } else { "not ticked" }.to_string();
        let spoken_amount = v::money_spoken(amount, &currency);
        let label = joined(&[&name, &memo, &spoken_amount, &date, &kind, &state], ", ");
        let toggle = ui::pressed(cx, move |this: &mut Self, w, cx| {
            if let Some(r) = &this.reconcile {
                w.focus(&r.focus.clone(), cx);
            }
            this.toggle_item(ix, cx);
        });
        let toggle: ui::OnPress = Rc::new(toggle);
        let press = toggle.clone();
        // Without its own column the kind stands under the payee, with the memo.
        let under = if wide || kind == name {
            memo
        } else {
            joined(&[&kind, &memo], " · ")
        };
        let words = div()
            .min_w_0()
            .flex()
            .flex_col()
            .child(div().overflow_hidden().text_ellipsis().child(name.clone()))
            .when(!under.is_empty(), |d| {
                d.child(
                    div()
                        .overflow_hidden()
                        .text_ellipsis()
                        .text_xs()
                        .text_color(hsla(t.text_secondary))
                        .child(under),
                )
            });
        let selector = format!("reconcile-tick-{ix}");
        Line::item(id_of(item).to_string(), label)
            .cell(tag(
                selector.clone(),
                // The list is the tab stop; Space and Enter tick its row.
                Checkbox::new(SharedString::from(selector))
                    .accessibility_label(format!("Include {name}, {date}"))
                    .checked(on)
                    .disabled(self.waiting)
                    .tab_stop(false)
                    .on_press(move |w, cx| {
                        cx.stop_propagation();
                        press(w, cx)
                    }),
            ))
            .cell(date)
            .cell(words)
            .when(wide, |l| l.cell(note(kind, cx)))
            .cell(
                div()
                    .when(amount.is_some_and(v::is_negative), |d| {
                        d.text_color(hsla(t.negative))
                    })
                    .child(v::money(amount, &currency)),
            )
            .on_press(toggle)
    }

    /// The keys are on the list's rows, not on the box over them.
    fn on_items(&self, window: &Window) -> bool {
        self.reconcile
            .as_ref()
            .is_some_and(|r| r.focus.is_focused(window))
    }

    fn toggle_focused(&mut self, cx: &mut Context<Self>) {
        if let Some(row) = self.reconcile.as_ref().map(|r| r.row) {
            self.toggle_item(row, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    //! The sheet through GPUI's test platform over the synthetic server, and its rules.
    use super::*;
    use crate::bills::Failure;
    use crate::register::synthetic::{Synthetic, TODAY};
    use gpui::{Modifiers, TestAppContext, VisualTestContext};
    use gpui_component::Root;
    use std::cell::RefCell;
    use std::sync::{Arc, Mutex};

    type Server = Arc<Mutex<Synthetic>>;
    /// What the finished sheets said.
    type Said = Rc<RefCell<Vec<Option<String>>>>;

    fn list() -> Value {
        json!({"as_of": "2026-12-25", "cleared_balance": "2400.0000",
        "online_balance": {"balance": "1900.0000", "statement_balance": "1900.0000",
            "balance_date": "2026-12-25", "includes_pending": true},
        "items": [
            {"transaction_id": "p1", "date": "2026-12-25", "amount": "-77.5000",
             "kind": "pending_at_bank", "kind_label": "Pending at the bank",
             "payee": "Fuel Stop"},
            {"transaction_id": "t1", "date": "2026-12-24", "amount": "-500.0000",
             "kind": "transfer", "kind_label": "Transfer", "payee": null,
             "transfer_account": "Joint Savings"},
            {"transaction_id": "m1", "date": "2026-12-22", "amount": "200.0000",
             "kind": "manual_transaction", "kind_label": "Manual transaction",
             "payee": "Cash deposit"}
        ]})
    }

    fn set(ids: &[&str]) -> BTreeSet<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn only_the_pendings_of_a_balance_that_includes_them_start_ticked() {
        let mut l = list();
        let none = BTreeSet::new();
        let later = |to| Start {
            to,
            first: false,
            left_out: &none,
        };
        assert_eq!(later(To::Online).ticks(&l), set(&["p1"]));
        assert_eq!(later(To::Statement).ticks(&l), set(&[]));
        l["online_balance"]["includes_pending"] = json!(false);
        assert_eq!(later(To::Online).ticks(&l), set(&[]));
        l["online_balance"] = Value::Null;
        assert_eq!(later(To::Online).ticks(&l), set(&[]));
    }

    #[test]
    fn a_first_reconcile_starts_ticked_but_for_what_the_person_unticked() {
        let mut later = list();
        later["online_balance"] = Value::Null;
        let mut earlier = later.clone();
        earlier["items"].as_array_mut().unwrap().remove(0);
        let left_out = set(&["m1"]);
        let start = Start {
            to: To::Statement,
            first: true,
            left_out: &left_out,
        };
        let ticked = start.carried(&set(&[]), &Value::Null, &earlier);
        assert_eq!(ticked, set(&["t1"]));
        // Another ending date: what it lists for the first time is ticked too.
        assert_eq!(start.carried(&ticked, &earlier, &later), set(&["p1", "t1"]));
        // One that left the list and is back is still the person's to leave out.
        assert_eq!(
            start.carried(&set(&[]), &json!({"items": []}), &later),
            set(&["p1", "t1"])
        );
    }

    #[test]
    fn a_new_list_keeps_the_ticks_of_what_is_still_listed() {
        let none = BTreeSet::new();
        let start = |to| Start {
            to,
            first: false,
            left_out: &none,
        };
        let before = list();
        let mut after = list();
        after["items"].as_array_mut().unwrap().remove(1);
        // The person unticked the pending: it stays unticked; what went is no longer ticked.
        assert_eq!(
            start(To::Online).carried(&set(&["t1", "m1"]), &before, &after),
            set(&["m1"])
        );
        // A pending the bank just reported starts as the others did.
        after["items"][0]["transaction_id"] = json!("p2");
        assert_eq!(
            start(To::Online).carried(&set(&["m1"]), &before, &after),
            set(&["m1", "p2"])
        );
        assert_eq!(
            start(To::Statement).carried(&set(&["m1"]), &before, &after),
            set(&["m1"])
        );
        // The other figure: the pendings as it has them, the person's ticks kept.
        assert_eq!(
            start(To::Statement).switched(&set(&["p1", "t1"]), &before),
            set(&["t1"])
        );
        assert_eq!(
            start(To::Online).switched(&set(&["t1"]), &before),
            set(&["p1", "t1"])
        );
    }

    #[test]
    fn the_requests_always_name_the_ids_and_keep_decimal_strings() {
        assert_eq!(list_query(None), []);
        assert_eq!(list_query(Some("2026-12-20")), [("as_of", "2026-12-20")]);
        let mut q = Question {
            to: To::Online,
            as_of: "2026-12-25".into(),
            balance: Some("1900.0000".into()),
            ids: vec![],
        };
        assert_eq!(
            q.body(true),
            json!({"as_of": "2026-12-25", "statement_balance": "1900.0000",
                "included_ids": [], "dry_run": true})
        );
        q.ids = vec!["p1".into()];
        assert_eq!(q.body(false)["included_ids"], json!(["p1"]));
        assert_eq!(q.body(false)["dry_run"], false);
        // No ending balance yet: Purser's side only, and no difference.
        q.balance = None;
        let shown = Shown {
            question: q,
            answer: json!({"adjustment": "0.0000"}),
        };
        assert_eq!(shown.difference(), None);
    }

    #[test]
    fn an_item_reads_by_its_payee_or_its_other_account() {
        let l = list();
        assert_eq!(payee(&l["items"][0]), "Fuel Stop");
        assert_eq!(payee(&l["items"][1]), "Transfer to Joint Savings");
        let mut t = l["items"][1].clone();
        t["amount"] = json!("500.0000");
        assert_eq!(payee(&t), "Transfer from Joint Savings");
        assert_eq!(
            payee(&json!({"payee": "", "description": "DEBIT 0042"})),
            "DEBIT 0042"
        );
        assert_eq!(payee(&json!({"kind_label": "Split"})), "Split");
    }

    #[test]
    fn only_a_refusal_that_names_a_ticked_id_reads_the_list_again() {
        let e = |status, detail: &str| Failure::from_net(NetError::Status(status, detail.into()));
        let ids = vec!["p1".to_string()];
        assert!(names_an_item(&e(422, "does not list these: p1"), &ids));
        assert!(names_an_item(
            &e(
                422,
                "transaction p1: the side has no clearing mark to change"
            ),
            &ids
        ));
        assert!(!names_an_item(&e(422, "the account is closed"), &ids));
        assert!(!names_an_item(&e(500, "p1"), &ids));
    }

    #[test]
    fn the_result_is_said_as_the_server_answers_it() {
        let said = |target: &str, adjustment: &str| {
            let done = json!({"as_of": "2026-12-25", "target_balance": target,
                "adjustment": adjustment, "rows_cleared": 1});
            result_words(&done, "USD")
        };
        assert_eq!(
            said("1810.0000", "0.0000"),
            "Reconciled to $1,810.00 as of Dec 25, 2026."
        );
        assert_eq!(
            said("1810.0000", "16.7700"),
            "Reconciled to $1,810.00 as of Dec 25, 2026. Adjustment recorded: $16.77."
        );
        assert_eq!(
            said("-845.1200", "-6.2500"),
            "Reconciled to -$845.12 as of Dec 25, 2026. Adjustment recorded: -$6.25."
        );
    }

    #[test]
    fn the_kinds_of_account_with_this_sheet() {
        for k in ["checking", "savings", "cash", "credit_card"] {
            assert!(applies(k), "{k}");
        }
        for k in ["brokerage", "loan", "property", ""] {
            assert!(!applies(k), "{k}");
        }
    }

    /// The sheet over a page 1,280 px wide.
    fn open<'a>(
        cx: &'a mut TestAppContext,
        id: &'static str,
        kind: &'static str,
        change: impl FnOnce(&mut Synthetic),
    ) -> (Entity<Options>, Server, Said, &'a mut VisualTestContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            crate::appearance::init(false, false, cx);
            live::init(cx);
            let keys = crate::commands::key_bindings(cx);
            cx.bind_keys(keys);
        });
        let mut synthetic = Synthetic::new(30);
        change(&mut synthetic);
        let detail = synthetic
            .handle("GET", &format!("/accounts/{id}"), None)
            .unwrap();
        assert_eq!(detail["type"], kind);
        let server: Server = Arc::new(Mutex::new(synthetic));
        let slot: Rc<RefCell<Option<Entity<Options>>>> = Rc::default();
        let said: Said = Rc::default();
        let (s, b, heard) = (slot.clone(), server.clone(), said.clone());
        let (_root, vcx) = cx.add_window_view(move |w, cx| {
            let options = cx.new(|cx| {
                Options::new(
                    Backend::Synthetic(b),
                    id.into(),
                    Task::Reconcile,
                    detail,
                    false,
                    w,
                    cx,
                )
            });
            cx.subscribe(&options, move |_, _, f: &Finished, _| {
                heard.borrow_mut().push(f.said.clone())
            })
            .detach();
            *s.borrow_mut() = Some(options.clone());
            Root::new(options, w, cx)
        });
        vcx.simulate_resize(gpui::size(px(1280.), px(800.)));
        vcx.run_until_parked();
        let options = slot.borrow().clone().unwrap();
        (options, server, said, vcx)
    }

    fn click(vcx: &mut VisualTestContext, selector: &'static str) {
        let b = vcx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is on screen"));
        vcx.simulate_click(b.center(), Modifiers::none());
        pause(vcx);
    }

    /// Ticking pauses: the figures are asked for.
    fn pause(vcx: &mut VisualTestContext) {
        vcx.run_until_parked();
        vcx.executor().advance_clock(DEBOUNCE);
        vcx.run_until_parked();
    }

    /// A key down and up: a control is pressed on the release.
    fn press(vcx: &mut VisualTestContext, key: &'static str) {
        vcx.simulate_keystrokes(key);
        let keystroke = gpui::Keystroke::parse(key).unwrap();
        vcx.simulate_event(gpui::KeyUpEvent { keystroke });
        pause(vcx);
    }

    fn all(o: &Entity<Options>, vcx: &mut VisualTestContext) -> All {
        o.read_with(vcx, |o, _| o.reconcile.as_ref().unwrap().all())
    }

    fn ticked(o: &Entity<Options>, vcx: &mut VisualTestContext) -> usize {
        o.read_with(vcx, |o, _| o.reconcile.as_ref().unwrap().ticked.len())
    }

    /// The last reconcile request's body.
    fn last(server: &Server) -> Value {
        server.lock().unwrap().reconciles.last().cloned().unwrap()
    }

    fn difference(o: &Entity<Options>, vcx: &mut VisualTestContext) -> Option<String> {
        o.read_with(vcx, |o, _| {
            let r = o.reconcile.as_ref().unwrap();
            r.difference().map(String::from)
        })
    }

    #[gpui::test]
    fn ticking_until_the_sides_are_the_same_allows_done(cx: &mut TestAppContext) {
        let (o, server, said, vcx) = open(cx, "syn-checking", "checking", |s| {
            // The bank's figure leaves out only the manual transaction, the newest row.
            let l = s
                .handle("GET", "/accounts/syn-checking/not-cleared", None)
                .unwrap();
            s.online_balance = crate::model::sum_decimal(
                items(&l)
                    .skip(1)
                    .filter_map(|i| i["amount"].as_str())
                    .chain(["4250.55"]),
            )
            .unwrap();
        });
        // Every bank pending starts ticked, the manual transaction does not: the same.
        let first = last(&server);
        assert_eq!(first["dry_run"], true);
        assert_eq!(first["as_of"], TODAY);
        assert_eq!(first["included_ids"].as_array().unwrap().len(), 10);
        assert!(vcx.debug_bounds("reconcile-same").is_some());
        assert!(vcx.debug_bounds("options-save").is_some());
        assert!(vcx.debug_bounds("options-other").is_none());
        // A click on the box ticks once; the difference is the server's.
        click(vcx, "reconcile-tick-0");
        assert_eq!(ticked(&o, vcx), 11);
        assert_eq!(difference(&o, vcx).as_deref(), Some("6.25"));
        assert!(vcx.debug_bounds("reconcile-difference").is_some());
        assert!(vcx.debug_bounds("options-save-off").is_some());
        assert!(vcx.debug_bounds("options-other").is_some());
        // Ctrl+Enter does nothing while Done is switched off.
        vcx.simulate_keystrokes("ctrl-enter");
        vcx.run_until_parked();
        assert!(said.borrow().is_empty());
        // Space unticks the row the keys are on, a click anywhere on a row ticks too.
        vcx.simulate_keystrokes("space");
        pause(vcx);
        assert_eq!(ticked(&o, vcx), 10);
        vcx.simulate_keystrokes("j enter k");
        pause(vcx);
        assert_eq!(ticked(&o, vcx), 9);
        click(vcx, "reconcile-items-row-1");
        assert_eq!(ticked(&o, vcx), 10);
        // The key itself, from the list.
        vcx.simulate_keystrokes("ctrl-enter");
        vcx.run_until_parked();
        let done = last(&server);
        assert_eq!(done["dry_run"], false);
        assert_eq!(done["included_ids"], first["included_ids"]);
        assert_eq!(
            *said.borrow(),
            [Some(format!(
                "Reconciled to {} as of Dec 13, 2026.",
                v::money(done["statement_balance"].as_str(), "USD")
            ))]
        );
    }

    #[gpui::test]
    fn a_difference_is_recorded_with_the_same_call(cx: &mut TestAppContext) {
        let (o, server, said, vcx) = open(cx, "syn-checking", "checking", |s| {
            s.includes_pending = false;
            s.online_balance = "4244.30".into();
        });
        assert_eq!(last(&server)["included_ids"], json!([]));
        assert_eq!(difference(&o, vcx).as_deref(), Some("-6.25"));
        assert!(vcx.debug_bounds("options-save-off").is_some());
        click(vcx, "options-other");
        assert_eq!(
            last(&server),
            json!({"as_of": TODAY, "statement_balance": "4244.30", "included_ids": [],
                "dry_run": false})
        );
        assert_eq!(
            *said.borrow(),
            [Some(
                "Reconciled to $4,244.30 as of Dec 13, 2026. Adjustment recorded: -$6.25."
                    .to_string()
            )]
        );
    }

    #[gpui::test]
    fn a_statement_asks_for_its_day_and_balance(cx: &mut TestAppContext) {
        let (o, server, _, vcx) = open(cx, "syn-checking", "checking", |_| {});
        click(vcx, "reconcile-tick-0");
        assert_eq!(ticked(&o, vcx), 11);
        click(vcx, "reconcile-to-statement");
        // The pendings start again, unticked; the person's tick stays. No balance: no
        // difference and nothing to press.
        assert_eq!(ticked(&o, vcx), 1);
        assert_eq!(difference(&o, vcx), None);
        assert!(vcx.debug_bounds("options-save-off").is_some());
        assert!(vcx.debug_bounds("options-other").is_none());
        assert!(vcx.debug_bounds("options-other-off").is_none());
        // Typed, it is asked for once typing pauses; the last figures stay meanwhile.
        vcx.simulate_input("4244.30");
        o.read_with(vcx, |o, _| {
            let r = o.reconcile.as_ref().unwrap();
            assert!(!r.fresh && r.shown.is_some());
        });
        pause(vcx);
        assert_eq!(last(&server)["statement_balance"], "4244.30");
        assert_eq!(difference(&o, vcx).as_deref(), Some("0.00"));
        assert!(vcx.debug_bounds("options-save").is_some());
        // An earlier day reads its own list; the manual transaction is not on it.
        let date = o.read_with(vcx, |o, _| o.reconcile.as_ref().unwrap().date.clone());
        date.update_in(vcx, |d, w, cx| {
            d.set_quietly(Some("2026-12-12".into()), w, cx);
            cx.emit(DateFieldEvent::Changed(Some("2026-12-12".into())));
        });
        vcx.run_until_parked();
        assert_eq!(ticked(&o, vcx), 0);
        assert_eq!(last(&server)["as_of"], "2026-12-12");
        let read = server.lock().unwrap().requests.clone();
        assert!(
            read.contains(&"GET /accounts/syn-checking/not-cleared?as_of=2026-12-12".to_string())
        );
        // A balance that is not an amount is said under its field.
        let balance = o.read_with(vcx, |o, _| o.reconcile.as_ref().unwrap().balance.clone());
        balance.update_in(vcx, |b, w, cx| b.set_value("", w, cx));
        balance.update_in(vcx, |b, w, cx| b.focus(w, cx));
        vcx.simulate_input("lots");
        pause(vcx);
        assert!(vcx.debug_bounds("reconcile-balance-box-error").is_some());
        assert_eq!(difference(&o, vcx), None);
    }

    #[gpui::test]
    fn an_item_that_cleared_meanwhile_reads_the_list_again(cx: &mut TestAppContext) {
        let (o, server, said, vcx) = open(cx, "syn-checking", "checking", |_| {});
        click(vcx, "reconcile-tick-0");
        assert_eq!(ticked(&o, vcx), 11);
        let clear = |server: &Server, id: &str| {
            let path = format!("/transactions/{id}/cleared");
            let body = json!({"account": "syn-checking", "cleared": true});
            server
                .lock()
                .unwrap()
                .handle("PUT", &path, Some(&body))
                .unwrap();
        };
        let ids = last(&server)["included_ids"].clone();
        let manual = "5e5e0000-0000-4000-8000-0000000000a1";
        assert!(ids.as_array().unwrap().contains(&json!(manual)));
        clear(&server, manual);
        // The next tick names it: the list is read again and the figures asked without it.
        click(vcx, "reconcile-tick-1");
        assert_eq!(ticked(&o, vcx), 9);
        assert!(
            !last(&server)["included_ids"]
                .as_array()
                .unwrap()
                .contains(&json!(manual))
        );
        assert!(o.read_with(vcx, |o, _| o.reconcile.as_ref().unwrap().fresh));
        // Cleared between the last figures and the button: said, and nothing is posted.
        let next = last(&server)["included_ids"][0]
            .as_str()
            .unwrap()
            .to_string();
        clear(&server, &next);
        click(vcx, "options-other");
        assert!(said.borrow().is_empty());
        assert_eq!(ticked(&o, vcx), 8);
        assert!(vcx.debug_bounds("options-error").is_some());
        assert_eq!(
            o.read_with(vcx, |o, _| o.problem.clone()).as_deref(),
            Some("The list has changed. Check the figures again.")
        );
        assert_eq!(last(&server)["dry_run"], true);
        // The next change takes the message away.
        click(vcx, "reconcile-tick-0");
        assert!(vcx.debug_bounds("options-error").is_none());
    }

    #[gpui::test]
    fn an_item_that_can_no_longer_be_marked_reads_the_list_again(cx: &mut TestAppContext) {
        let (o, server, _, vcx) = open(cx, "syn-checking", "checking", |_| {});
        // The newest pending turns into a row without a clearing mark.
        let id = o.read_with(vcx, |o, _| {
            let r = o.reconcile.as_ref().unwrap();
            items(&r.list).nth(1).map(|i| id_of(i).to_string()).unwrap()
        });
        server.lock().unwrap().without_mark(&id);
        let refused = json!({"as_of": TODAY, "statement_balance": "0", "included_ids": [id],
            "dry_run": true});
        let answer = server.lock().unwrap().handle(
            "POST",
            "/accounts/syn-checking/reconcile",
            Some(&refused),
        );
        let (status, words) = answer.unwrap_err();
        assert_eq!(status, 422);
        assert!(words.starts_with(&format!("transaction {id}: ")), "{words}");
        click(vcx, "reconcile-tick-0");
        assert_eq!(ticked(&o, vcx), 10);
        let sent = last(&server)["included_ids"].clone();
        assert!(!sent.as_array().unwrap().contains(&json!(id)));
        assert!(o.read_with(vcx, |o, _| o.reconcile.as_ref().unwrap().fresh));
        assert!(vcx.debug_bounds("options-error").is_none());
    }

    #[gpui::test]
    fn a_day_the_server_calls_the_future_is_said_and_saves_nothing(cx: &mut TestAppContext) {
        let (o, _, _, vcx) = open(cx, "syn-checking", "checking", |_| {});
        click(vcx, "reconcile-to-statement");
        vcx.simulate_input("4250.55");
        pause(vcx);
        assert!(vcx.debug_bounds("options-save").is_some());
        let day = |vcx: &mut VisualTestContext, day: &'static str| {
            let date = o.read_with(vcx, |o, _| o.reconcile.as_ref().unwrap().date.clone());
            date.update_in(vcx, |d, w, cx| {
                d.set_quietly(Some(day.into()), w, cx);
                cx.emit(DateFieldEvent::Changed(Some(day.into())));
            });
            vcx.run_until_parked();
        };
        day(vcx, "2026-12-14");
        assert!(vcx.debug_bounds("options-error").is_some());
        let failed = o.read_with(vcx, |o, _| o.reconcile.as_ref().unwrap().failed.clone());
        assert_eq!(failed.as_deref(), Some("The ending date is in the future."));
        assert!(vcx.debug_bounds("options-save-off").is_some());
        assert_eq!(difference(&o, vcx), None);
        day(vcx, TODAY);
        assert!(vcx.debug_bounds("options-error").is_none());
        assert!(vcx.debug_bounds("options-save").is_some());
    }

    #[gpui::test]
    fn a_date_the_field_refuses_switches_the_buttons_off(cx: &mut TestAppContext) {
        let (o, server, said, vcx) = open(cx, "syn-checking", "checking", |_| {});
        click(vcx, "reconcile-to-statement");
        vcx.simulate_input("100");
        pause(vcx);
        assert!(vcx.debug_bounds("options-other").is_some());
        let type_day = |vcx: &mut VisualTestContext, day: &str| {
            click(vcx, "reconcile-date");
            vcx.simulate_keystrokes("ctrl-a");
            vcx.simulate_input(day);
            vcx.simulate_keystrokes("enter");
            vcx.run_until_parked();
        };
        type_day(vcx, "12/14/2026");
        let words = o.read_with(vcx, |o, cx| {
            let date = o.reconcile.as_ref().unwrap().date.read(cx);
            date.error().map(String::from)
        });
        assert_eq!(words.as_deref(), Some("The ending date is in the future."));
        let asked = server.lock().unwrap().reconciles.len();
        assert!(vcx.debug_bounds("options-other-off").is_some());
        assert!(vcx.debug_bounds("options-save-off").is_some());
        assert_eq!(server.lock().unwrap().reconciles.len(), asked);
        assert!(said.borrow().is_empty());
        type_day(vcx, "12/13/2026");
        assert!(vcx.debug_bounds("options-other").is_some());
    }

    /// How often the list was read over REST.
    fn reads(server: &Server) -> usize {
        let s = server.lock().unwrap();
        s.requests
            .iter()
            .filter(|r| r.starts_with("GET ") && r.contains("/not-cleared"))
            .count()
    }

    /// The subscriptions made since the last look, dropped ones too.
    fn subscribed(commands: &async_channel::Receiver<live::driver::Command>) -> usize {
        std::iter::from_fn(|| commands.try_recv().ok())
            .filter(|c| matches!(c, live::driver::Command::Subscribe { .. }))
            .count()
    }

    /// The subscription's answer, as the socket brings it.
    fn hear(o: &Entity<Options>, status: u16, body: Value, vcx: &mut VisualTestContext) {
        let id = o.read_with(vcx, |o, _| {
            let r = o.reconcile.as_ref().unwrap();
            r.live.as_ref().unwrap().id().to_string()
        });
        let hub = vcx.update(|_, cx| live::hub(cx));
        hub.update(vcx, |_, cx| {
            cx.emit(LiveEvent::Answer {
                id,
                status,
                body: Arc::new(body),
                first: true,
            })
        });
        vcx.run_until_parked();
    }

    fn read_again(o: &Entity<Options>, vcx: &mut VisualTestContext) {
        o.update(vcx, |o, cx| o.read_not_cleared(cx));
        vcx.run_until_parked();
    }

    #[gpui::test]
    fn an_open_socket_brings_the_list_once(cx: &mut TestAppContext) {
        let (o, server, _, vcx) = open(cx, "syn-savings", "savings", kept(12, false));
        let commands = vcx.update(|_, cx| live::stand_in(live::driver::State::Open, cx));
        let (rest, asked) = (reads(&server), server.lock().unwrap().reconciles.len());
        let list = o.read_with(vcx, |o, _| o.reconcile.as_ref().unwrap().list.clone());
        read_again(&o, vcx);
        assert_eq!((subscribed(&commands), reads(&server)), (1, rest));
        assert_eq!(server.lock().unwrap().reconciles.len(), asked);
        // Its first answer is the list, and the figures are asked for.
        hear(&o, 200, list.clone(), vcx);
        assert_eq!(server.lock().unwrap().reconciles.len(), asked + 1);
        // Ticking asks for figures only, and the same list again changes nothing.
        click(vcx, "reconcile-tick-0");
        click(vcx, "reconcile-tick-1");
        hear(&o, 200, list, vcx);
        vcx.executor().advance_clock(FIRST_ANSWER);
        vcx.run_until_parked();
        assert_eq!(server.lock().unwrap().reconciles.len(), asked + 3);
        assert_eq!((subscribed(&commands), reads(&server)), (0, rest));
        // An id the server no longer lists: the list again, once.
        {
            let mut s = server.lock().unwrap();
            let gone = s.reconciles.last().unwrap()["included_ids"][0].clone();
            let path = format!("/transactions/{}/cleared", gone.as_str().unwrap());
            s.handle(
                "PUT",
                &path,
                Some(&json!({"account": "syn-savings", "cleared": true})),
            )
            .unwrap();
        }
        click(vcx, "reconcile-tick-0");
        assert_eq!((subscribed(&commands), reads(&server)), (1, rest));
    }

    #[gpui::test]
    fn without_the_sockets_answer_the_list_is_read_over_rest(cx: &mut TestAppContext) {
        let (o, server, _, vcx) = open(cx, "syn-savings", "savings", kept(12, false));
        let _commands = vcx.update(|_, cx| live::stand_in(live::driver::State::Open, cx));
        let reading = |vcx: &mut VisualTestContext| {
            o.read_with(vcx, |o, _| o.reconcile.as_ref().unwrap().reading)
        };
        // Silence.
        let rest = reads(&server);
        read_again(&o, vcx);
        assert!(reading(vcx));
        vcx.executor().advance_clock(FIRST_ANSWER);
        vcx.run_until_parked();
        assert_eq!((reading(vcx), reads(&server)), (false, rest + 1));
        // A token the server no longer takes.
        read_again(&o, vcx);
        hear(&o, 401, json!({"detail": "Not authenticated"}), vcx);
        assert_eq!((reading(vcx), reads(&server)), (false, rest + 2));
        // Any other refusal is the answer, in the server's words.
        read_again(&o, vcx);
        hear(&o, 422, json!({"detail": "as_of is too early"}), vcx);
        assert_eq!((reading(vcx), reads(&server)), (false, rest + 2));
        let failed = o.read_with(vcx, |o, _| o.reconcile.as_ref().unwrap().failed.clone());
        assert!(failed.unwrap().contains("is too early"));
        // The socket closes before it answers; while it is closed, REST reads.
        read_again(&o, vcx);
        let closed = live::driver::State::Reconnecting("connection lost".into());
        let _commands = vcx.update(|_, cx| live::stand_in(closed, cx));
        vcx.run_until_parked();
        assert_eq!((reading(vcx), reads(&server)), (false, rest + 3));
        read_again(&o, vcx);
        assert_eq!((reading(vcx), reads(&server)), (false, rest + 4));
    }

    #[gpui::test]
    fn a_live_update_takes_the_new_list(cx: &mut TestAppContext) {
        let (o, server, _, vcx) = open(cx, "syn-checking", "checking", |_| {});
        let (id, mut body) = o.read_with(vcx, |o, _| {
            let r = o.reconcile.as_ref().unwrap();
            (r.live.as_ref().unwrap().id().to_string(), r.list.clone())
        });
        let asked = server.lock().unwrap().reconciles.len();
        let mut hear = |body: Value| {
            let hub = vcx.update(|_, cx| live::hub(cx));
            let id = id.clone();
            hub.update(vcx, |_, cx| {
                cx.emit(LiveEvent::Answer {
                    id,
                    status: 200,
                    body: Arc::new(body),
                    first: false,
                })
            });
            vcx.run_until_parked();
        };
        // The same list again asks nothing; a changed one is taken and asked about.
        hear(body.clone());
        assert_eq!(server.lock().unwrap().reconciles.len(), asked);
        body["items"].as_array_mut().unwrap().pop();
        hear(body);
        assert_eq!(server.lock().unwrap().reconciles.len(), asked + 1);
        assert_eq!(ticked(&o, vcx), 9);
    }

    /// An account without a bank feed, reconciled before: `n` manual transactions of $10.
    fn kept(n: usize, before: bool) -> impl FnOnce(&mut Synthetic) {
        move |s| {
            s.enter_by_hand("syn-savings", n);
            if before {
                s.last_reconciled
                    .insert("syn-savings".into(), "2026-11-30".into());
            }
        }
    }

    #[gpui::test]
    fn a_first_reconcile_without_a_feed_starts_all_ticked(cx: &mut TestAppContext) {
        let (o, server, said, vcx) = open(cx, "syn-savings", "savings", kept(12, false));
        // Only a statement, and every item ticked.
        assert!(vcx.debug_bounds("reconcile-to").is_none());
        assert_eq!((ticked(&o, vcx), all(&o, vcx)), (12, All::Every));
        assert_eq!(last(&server)["included_ids"].as_array().unwrap().len(), 12);
        // The person leaves out the newest; an earlier ending date lists four fewer.
        click(vcx, "reconcile-tick-0");
        click(vcx, "reconcile-tick-5");
        assert_eq!((ticked(&o, vcx), all(&o, vcx)), (10, All::Some));
        let day = |vcx: &mut VisualTestContext, day: &'static str| {
            let date = o.read_with(vcx, |o, _| o.reconcile.as_ref().unwrap().date.clone());
            date.update_in(vcx, |d, w, cx| {
                d.set_quietly(Some(day.into()), w, cx);
                cx.emit(DateFieldEvent::Changed(Some(day.into())));
            });
            vcx.run_until_parked();
        };
        day(vcx, "2026-12-09");
        assert_eq!((ticked(&o, vcx), all(&o, vcx)), (7, All::Some));
        // Back again: what is listed anew starts ticked, what the person left out stays out.
        day(vcx, TODAY);
        assert_eq!(ticked(&o, vcx), 10);
        let sent = last(&server)["included_ids"].clone();
        let id = |i: usize| json!(format!("5e5e0000-0000-4000-9000-{i:012x}"));
        assert!(!sent.as_array().unwrap().contains(&id(0)));
        assert!(!sent.as_array().unwrap().contains(&id(5)));
        // $12,500 with two of $10 still to clear.
        o.update_in(vcx, |o, w, cx| {
            let balance = o.reconcile.as_ref().unwrap().balance.clone();
            balance.update(cx, |b, cx| b.focus(w, cx));
        });
        vcx.simulate_input("12520.00");
        pause(vcx);
        assert_eq!(difference(&o, vcx).as_deref(), Some("0.00"));
        vcx.simulate_keystrokes("ctrl-enter");
        vcx.run_until_parked();
        assert_eq!(
            *said.borrow(),
            [Some(
                "Reconciled to $12,520.00 as of Dec 13, 2026.".to_string()
            )]
        );
    }

    #[gpui::test]
    fn a_later_reconcile_without_a_feed_starts_with_nothing_ticked(cx: &mut TestAppContext) {
        let (o, server, _, vcx) = open(cx, "syn-savings", "savings", kept(12, true));
        assert_eq!((ticked(&o, vcx), all(&o, vcx)), (0, All::None));
        assert_eq!(last(&server)["included_ids"], json!([]));
    }

    #[gpui::test]
    fn the_box_over_the_list_ticks_or_clears_every_item(cx: &mut TestAppContext) {
        // With a bank feed: the pendings are ticked, the manual transaction is not.
        let (o, server, _, vcx) = open(cx, "syn-checking", "checking", |_| {});
        assert_eq!((ticked(&o, vcx), all(&o, vcx)), (10, All::Some));
        let asked = server.lock().unwrap().reconciles.len();
        click(vcx, "reconcile-all");
        assert_eq!((ticked(&o, vcx), all(&o, vcx)), (11, All::Every));
        assert_eq!(last(&server)["included_ids"].as_array().unwrap().len(), 11);
        click(vcx, "reconcile-all");
        assert_eq!((ticked(&o, vcx), all(&o, vcx)), (0, All::None));
        assert_eq!(last(&server)["included_ids"], json!([]));
        // One question each, not one an item.
        assert_eq!(server.lock().unwrap().reconciles.len(), asked + 2);
        // Its own tab stop before the list's: Space and Enter are the box's there.
        let list = o.read_with(vcx, |o, _| o.reconcile.as_ref().unwrap().focus.clone());
        vcx.update(|w, cx| w.focus(&list, cx));
        vcx.simulate_keystrokes("shift-tab");
        press(vcx, "space");
        assert_eq!(all(&o, vcx), All::Every);
        press(vcx, "enter");
        assert_eq!(all(&o, vcx), All::None);
        vcx.simulate_keystrokes("tab space");
        pause(vcx);
        assert_eq!((ticked(&o, vcx), all(&o, vcx)), (1, All::Some));
    }

    #[gpui::test]
    fn ticking_asks_once_it_pauses(cx: &mut TestAppContext) {
        let (o, server, _, vcx) = open(cx, "syn-checking", "checking", |_| {});
        let asked = server.lock().unwrap().reconciles.len();
        vcx.simulate_keystrokes("space j space j space");
        vcx.run_until_parked();
        assert!(!o.read_with(vcx, |o, _| o.reconcile.as_ref().unwrap().fresh));
        assert_eq!(server.lock().unwrap().reconciles.len(), asked);
        pause(vcx);
        assert_eq!(server.lock().unwrap().reconciles.len(), asked + 1);
        assert!(o.read_with(vcx, |o, _| o.reconcile.as_ref().unwrap().fresh));
    }

    #[gpui::test]
    fn one_question_is_with_the_server_at_a_time(cx: &mut TestAppContext) {
        let slow = std::time::Duration::from_secs(5);
        let (o, server, _, vcx) = open(cx, "syn-checking", "checking", |_| {});
        server.lock().unwrap().slow_reconcile = Some(slow);
        let asked = server.lock().unwrap().reconciles.len();
        // Three pauses in ticking while the first answer is on its way.
        for key in ["space", "j", "space", "j", "space"] {
            vcx.simulate_keystrokes(key);
            pause(vcx);
        }
        let now = o.read_with(vcx, |o, _| o.reconcile.as_ref().unwrap().ticked.len());
        assert_eq!(server.lock().unwrap().reconciles.len(), asked + 1);
        // Its answer is of what is no longer ticked: the newest is asked, once, and shown.
        vcx.executor().advance_clock(slow);
        vcx.run_until_parked();
        assert_eq!(server.lock().unwrap().reconciles.len(), asked + 2);
        assert_eq!(last(&server)["included_ids"].as_array().unwrap().len(), now);
        assert!(!o.read_with(vcx, |o, _| o.reconcile.as_ref().unwrap().fresh));
        vcx.executor().advance_clock(slow);
        vcx.run_until_parked();
        assert_eq!(server.lock().unwrap().reconciles.len(), asked + 2);
        assert!(o.read_with(vcx, |o, _| o.reconcile.as_ref().unwrap().fresh));
    }

    #[gpui::test]
    fn five_thousand_items_draw_only_what_is_in_view(cx: &mut TestAppContext) {
        let (o, server, _, vcx) = open(cx, "syn-savings", "savings", kept(5000, false));
        assert_eq!((ticked(&o, vcx), all(&o, vcx)), (5000, All::Every));
        assert_eq!(server.lock().unwrap().reconciles.len(), 1);
        assert!(vcx.debug_bounds("reconcile-items-row-0").is_some());
        assert!(vcx.debug_bounds("reconcile-items-row-100").is_none());
        // The last row by its key, then a tick there; everything cleared with one question.
        let list = o.read_with(vcx, |o, _| o.reconcile.as_ref().unwrap().focus.clone());
        vcx.update(|w, cx| w.focus(&list, cx));
        vcx.simulate_keystrokes("end space");
        pause(vcx);
        assert!(vcx.debug_bounds("reconcile-items-row-0").is_none());
        let row = vcx.debug_bounds("reconcile-items-row-4999").unwrap();
        assert!(row.bottom() <= vcx.debug_bounds("options-cancel").unwrap().top());
        assert_eq!((ticked(&o, vcx), all(&o, vcx)), (4999, All::Some));
        click(vcx, "reconcile-all");
        click(vcx, "reconcile-all");
        assert_eq!((ticked(&o, vcx), all(&o, vcx)), (0, All::None));
        assert_eq!(server.lock().unwrap().reconciles.len(), 4);
    }

    #[gpui::test]
    fn a_server_without_marks_there_lists_nothing_and_compares_the_whole_balance(
        cx: &mut TestAppContext,
    ) {
        let (o, server, _, vcx) = open(cx, "syn-card", "credit_card", |s| {
            s.marks_need_a_feed = true;
        });
        assert!(vcx.debug_bounds("reconcile-to").is_none());
        assert!(vcx.debug_bounds("reconcile-date").is_some());
        // Nothing is listed, so there is no box to tick it all, and no error.
        assert!(vcx.debug_bounds("reconcile-all").is_none());
        assert!(vcx.debug_bounds("options-error").is_none());
        assert!(vcx.debug_bounds("reconcile-items-row-0").is_none());
        o.read_with(vcx, |o, _| {
            let list = &o.reconcile.as_ref().unwrap().list;
            assert_eq!(
                empty_words(list, &o.today),
                "No transactions to clear on or before Dec 13."
            );
            assert_eq!(
                empty_words(list, "2027-01-02"),
                "No transactions to clear on or before Dec 13, 2026."
            );
        });
        assert_eq!(ticked(&o, vcx), 0);
        assert_eq!(last(&server)["included_ids"], json!([]));
        // The focus is in the ending balance; the card's figure is typed as owed.
        vcx.simulate_input("845.12");
        pause(vcx);
        assert_eq!(last(&server)["statement_balance"], "845.12");
        assert_eq!(difference(&o, vcx).as_deref(), Some("0.00"));
        o.read_with(vcx, |o, _| {
            let s = o.reconcile.as_ref().unwrap().shown.clone().unwrap();
            assert_eq!(
                spoken(&s, "USD"),
                "Cleared in Purser, with what you ticked, minus $845.12. Cleared minus $845.12. \
                 Ticked, 0, $0.00. Same. Statement balance minus $845.12, ending Dec 13, 2026."
            );
        });
    }

    #[gpui::test]
    fn the_list_scrolls_and_the_figures_and_buttons_stay(cx: &mut TestAppContext) {
        let (_, _, _, vcx) = open(cx, "syn-checking", "checking", |_| {});
        for (width, height) in [(1280., 560.), (700., 560.)] {
            vcx.simulate_resize(gpui::size(px(width), px(height)));
            vcx.run_until_parked();
            let sheet = vcx.debug_bounds("account-sheet").unwrap();
            assert!(sheet.left() >= px(0.) && sheet.right() <= px(width));
            let figures = vcx.debug_bounds("reconcile-figures").unwrap();
            let done = vcx.debug_bounds("options-cancel").unwrap();
            assert!(done.bottom() <= px(height));
            vcx.simulate_keystrokes("end");
            vcx.run_until_parked();
            assert_eq!(vcx.debug_bounds("reconcile-figures").unwrap(), figures);
            let last = vcx.debug_bounds("reconcile-items-row-10").unwrap();
            assert!(last.top() > figures.bottom() && last.bottom() <= done.top());
        }
    }

    #[gpui::test]
    fn an_older_server_and_other_accounts_keep_the_statement_form(cx: &mut TestAppContext) {
        let (o, _, _, vcx) = open(cx, "syn-checking", "checking", |s| {
            s.before_reconcile_list = true;
        });
        assert!(o.read_with(vcx, |o, _| o.reconcile.is_none()));
        assert!(
            vcx.debug_bounds("account-field-statement_balance")
                .is_some()
        );
        assert!(vcx.debug_bounds("options-error").is_none());
    }

    #[gpui::test]
    fn a_brokerage_keeps_its_cash_form(cx: &mut TestAppContext) {
        let (o, server, _, vcx) = open(cx, "syn-brokerage", "brokerage", |_| {});
        assert!(o.read_with(vcx, |o, _| o.reconcile.is_none()));
        assert!(
            vcx.debug_bounds("account-field-statement_balance")
                .is_some()
        );
        let asked = server.lock().unwrap().requests.clone();
        assert!(!asked.iter().any(|r| r.contains("not-cleared")));
    }
}
