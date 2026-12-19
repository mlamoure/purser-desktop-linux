//! Search every account (issue #37): a query field and one list of the matching transactions
//! across every account, in the register's row style (`pages::register_row`). Enter or a click
//! opens the transaction in its account's register, scrolled to and selected
//! (`shell::open_transaction`).
//!
//! - **The read** is the web's transaction search (`search`): pages of 200 read as rows come
//!   into view ([`Paged`], as the register, L46), a search once typing pauses (250 ms).
//! - **Live** (DESIGN.md §4): the first page and the pages in view are subscribed on `/live`;
//!   each answer is merged by row id and what changed glows ([`Glows`]).
//! - **Keys** (L4): the field has the focus when the page opens without a query; Enter in it
//!   searches at once and moves to the results; in the results j/k, the arrows, Page Up/Down,
//!   Home and End move, Enter opens, Esc goes back to the field, `/` too; `a`/`c` ask the agent
//!   about the focused result.

use crate::agent::store;
use crate::appearance::{Appearance, hsla, tokens};
use crate::commands::{
    CommandId, Dismiss, LIST, OpenItem, SelectFirst, SelectLast, SelectNext, SelectPageDown,
    SelectPageUp, SelectPrev,
};
use crate::live::{self, LiveEvent, glow::Glows};
use crate::nav::Route;
use crate::pages::Page;
use crate::pages::account::{backend, send};
use crate::pages::bills::widgets::{error, note, status, tag, text_input};
use crate::pages::register_row::{self as row_draw, ROW_HEIGHT};
use crate::register::Backend;
use crate::register::rows::{Names, RowView};
use crate::register::window::{PAGE, Paged, page_bounds, showing};
use crate::register::wire::{Named, Tx, TxPage, list};
use crate::report;
use crate::search;
use crate::shell::state::AppState;
use crate::shell::{self, agent_panel, agent_panel::Anchor};
use crate::ui;
use gpui::{
    AccessibleAction, AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable,
    IntoElement, Render, Role, ScrollStrategy, SharedString, Subscription, Task,
    UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};
use gpui_component::Disableable as _;
use gpui_component::input::{InputEvent, InputState};
use std::collections::HashSet;
use std::ops::Range;
use std::time::{Duration, Instant};

/// The search runs once typing pauses this long (the web's 250 ms).
const DEBOUNCE: Duration = Duration::from_millis(250);
/// The pages in view are subscribed once the scroll rests this long.
const LIVE_SETTLE: Duration = Duration::from_millis(400);
/// Pages in view subscribed at most, besides the first page.
const LIVE_PAGES: usize = 3;
/// The Account column's width.
const ACCOUNT_WIDTH: f32 = 160.0;
/// The category's and the account's least widths: in a narrow list they give way, their words
/// ending in an ellipsis, before the row runs past the list (L52).
const CATEGORY_MIN: f32 = 80.0;
const ACCOUNT_MIN: f32 = 60.0;

pub struct SearchPage {
    state: Entity<AppState>,
    backend: Option<Backend>,
    input: Entity<InputState>,
    /// The query the results are for (trimmed); empty before anything is searched.
    query: String,
    timer: Option<Task<()>>,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    /// The date and amount columns, measured from the UI font as the results draw (L52).
    cols: crate::pages::columns::RowWidths,
    /// The layout the column heads were drawn with this frame; the rows use it (L52).
    heads_compact: std::cell::Cell<bool>,
    paged: Paged,
    selected: usize,
    visible: Range<usize>,
    accounts: Vec<Named>,
    names: Names,
    help_open: bool,
    /// Enter (or a click) reached a result whose page was still being read: open it once read.
    open_pending: bool,
    glows: Glows,
    glow_timer: Option<Task<()>>,
    live: Vec<(usize, live::Subscription)>,
    live_timer: Option<Task<()>>,
    started: Instant,
    _subscriptions: Vec<Subscription>,
}

impl SearchPage {
    pub fn new(
        query: String,
        state: Entity<AppState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder(search::PLACEHOLDER);
            s.set_value(query.clone(), window, cx);
            s
        });
        let subs = vec![
            cx.observe(&state, |this, _, cx| this.maybe_start(cx)),
            cx.subscribe(&live::hub(cx), |this, _, ev: &LiveEvent, cx| {
                this.on_live(ev, cx)
            }),
            cx.subscribe_in(
                &input,
                window,
                |this, input, ev: &InputEvent, window, cx| match ev {
                    InputEvent::Change => {
                        let q = input.read(cx).value().trim().to_string();
                        this.typed(q, cx);
                    }
                    InputEvent::PressEnter { .. } => {
                        let q = input.read(cx).value().trim().to_string();
                        this.timer = None;
                        if q != this.query {
                            this.run(q, cx);
                        }
                        if !this.query.is_empty() {
                            window.focus(&this.focus, cx);
                            report::event(cx, "search_focus", serde_json::json!({"on": "results"}));
                        }
                    }
                    _ => {}
                },
            ),
        ];
        let mut this = SearchPage {
            state,
            backend: None,
            input,
            query: String::new(),
            timer: None,
            focus: cx.focus_handle().tab_stop(true),
            scroll: UniformListScrollHandle::new(),
            cols: Default::default(),
            heads_compact: Default::default(),
            paged: Paged::default(),
            selected: 0,
            visible: 0..0,
            accounts: Vec::new(),
            names: Names::default(),
            help_open: false,
            open_pending: false,
            glows: Glows::default(),
            glow_timer: None,
            live: Vec::new(),
            live_timer: None,
            started: Instant::now(),
            _subscriptions: subs,
        };
        this.query = query.trim().to_string();
        this.maybe_start(cx);
        this
    }

    // ---- reads ----------------------------------------------------------------------------------

    fn maybe_start(&mut self, cx: &mut Context<Self>) {
        if self.backend.is_some() {
            return;
        }
        let (synthetic, rows, api) = {
            let s = self.state.read(cx);
            (s.config.synthetic, s.config.synthetic_rows, s.api.clone())
        };
        let Some(b) = backend(synthetic, rows, api, cx) else {
            return;
        };
        self.backend = Some(b);
        self.read_names(cx);
        let q = std::mem::take(&mut self.query);
        self.run(q, cx);
    }

    fn get(
        &mut self,
        path: String,
        cx: &mut Context<Self>,
        done: impl FnOnce(
            &mut Self,
            Result<serde_json::Value, crate::bills::Failure>,
            &mut Context<Self>,
        ) + 'static,
    ) {
        let Some(b) = self.backend.clone() else {
            return;
        };
        send(b, "GET", path, None, cx, done);
    }

    /// The names of accounts and categories, by ledger path (the Account and Category columns).
    fn read_names(&mut self, cx: &mut Context<Self>) {
        let categories = std::rc::Rc::new(std::cell::RefCell::new(Vec::<Named>::new()));
        let c2 = categories.clone();
        self.get("/categories".into(), cx, move |this, r, cx| {
            if let Ok(v) = r {
                *c2.borrow_mut() = list(&v);
                this.rename(&c2.borrow(), cx);
            }
        });
        self.get(
            "/accounts?include_hidden=true&include_closed=true".into(),
            cx,
            move |this, r, cx| {
                if let Ok(v) = r {
                    this.accounts = list(&v);
                    this.rename(&categories.borrow(), cx);
                }
            },
        );
    }

    fn rename(&mut self, categories: &[Named], cx: &mut Context<Self>) {
        self.names = Names::new(
            categories
                .iter()
                .chain(self.accounts.iter())
                .map(|n| (n.path.as_str(), n.name.as_str())),
        );
        cx.notify();
    }

    /// Typing: search once it pauses.
    fn typed(&mut self, q: String, cx: &mut Context<Self>) {
        if q == self.query {
            self.timer = None;
            return;
        }
        self.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DEBOUNCE).await;
            this.update(cx, |this, cx| this.run(q, cx)).ok();
        }));
    }

    /// Search for `q` from the first page.
    fn run(&mut self, q: String, cx: &mut Context<Self>) {
        self.query = q;
        self.paged.reset();
        self.live.clear();
        self.glows.clear();
        self.selected = 0;
        self.open_pending = false;
        self.visible = 0..0;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.started = Instant::now();
        if !self.query.is_empty() {
            report::event(cx, "search", serde_json::json!({"q": self.query}));
            self.fetch_wanted(0..1, cx);
        }
        cx.notify();
    }

    fn fetch_wanted(&mut self, visible: Range<usize>, cx: &mut Context<Self>) {
        if self.query.is_empty() {
            return;
        }
        for page in self.paged.wanted(visible) {
            self.paged.start(page);
            let generation = self.paged.generation();
            let path = search::path(&self.query, page * PAGE, PAGE);
            self.get(path, cx, move |this, r, cx| {
                let r = r.map_err(|f| {
                    if let Some(net) = &f.net {
                        let net = net.clone();
                        this.state.update(cx, |s, cx| s.request_failed(&net, cx));
                    }
                    f.words
                });
                let r =
                    r.and_then(|v| serde_json::from_value::<TxPage>(v).map_err(|e| e.to_string()));
                let ok = r.is_ok();
                let first = this.paged.total().is_none();
                let keep = this.pages_in_view();
                if this.paged.answer(generation, page, r, &keep).is_none() {
                    return;
                }
                if first {
                    report::event(
                        cx,
                        if ok {
                            "search_results"
                        } else {
                            "search_failed"
                        },
                        serde_json::json!({"q": this.query, "total": this.paged.total(),
                            "error": this.paged.failure(),
                            "seconds": this.started.elapsed().as_secs_f64()}),
                    );
                    if ok {
                        this.subscribe_live(cx);
                    }
                }
                let visible = this.visible.clone();
                this.fetch_wanted(visible, cx);
                cx.notify();
            });
        }
    }

    fn pages_in_view(&self) -> HashSet<usize> {
        if self.visible.is_empty() {
            return HashSet::from([0]);
        }
        let first = Paged::page_of(self.visible.start);
        let last = Paged::page_of(self.visible.end - 1);
        (first..=last).chain([0]).collect()
    }

    fn rows_shown(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        if range == self.visible {
            return;
        }
        let before = self.pages_in_view();
        self.visible = range.clone();
        self.paged.touch(range.clone());
        self.fetch_wanted(range, cx);
        if self.pages_in_view() != before && self.paged.total().is_some() {
            self.live_timer = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(LIVE_SETTLE).await;
                this.update(cx, |this, cx| this.subscribe_live(cx)).ok();
            }));
        }
    }

    // ---- live updates ---------------------------------------------------------------------------

    /// Subscribe to the first page and the pages in view (as the register, L46).
    fn subscribe_live(&mut self, cx: &mut Context<Self>) {
        if self.query.is_empty() || self.backend.as_ref().is_some_and(Backend::is_synthetic) {
            return;
        }
        let mut wanted: Vec<usize> = vec![0];
        let mut in_view: Vec<usize> = self
            .pages_in_view()
            .into_iter()
            .filter(|p| *p != 0)
            .collect();
        in_view.sort_unstable();
        wanted.extend(in_view.into_iter().take(LIVE_PAGES));
        self.live.retain(|(p, _)| wanted.contains(p));
        for page in wanted {
            if self.live.iter().any(|(p, _)| *p == page) {
                continue;
            }
            let pairs = search::query(&self.query, page * PAGE, PAGE);
            let refs: Vec<(&str, &str)> = pairs
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            let sub = live::subscribe(cx, "search", "/transactions", live::protocol::query(&refs));
            self.live.push((page, sub));
        }
    }

    fn on_live(&mut self, ev: &LiveEvent, cx: &mut Context<Self>) {
        match ev {
            LiveEvent::Answer {
                id,
                status,
                body,
                first,
            } => {
                let Some(page) = self
                    .live
                    .iter()
                    .find(|(_, s)| s.id() == id)
                    .map(|(p, _)| *p)
                else {
                    return;
                };
                if *status != 200 {
                    report::event(
                        cx,
                        "search_live_failed",
                        serde_json::json!({"status": status}),
                    );
                    return;
                }
                let Ok(answer) = serde_json::from_value::<TxPage>((**body).clone()) else {
                    return;
                };
                self.answered(page, answer, !first, cx);
            }
            LiveEvent::Changed(c) if !self.live.is_empty() => {
                self.glows.notice(c, Instant::now());
                self.glow_timer = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(live::glow::NOTICE_WAIT)
                        .await;
                    this.update(cx, |this, cx| this.settle_notices(cx)).ok();
                }));
            }
            _ => {}
        }
    }

    /// A page's new answer: merge it and glow what changed (not on the first answer after
    /// subscribing, which only catches up).
    fn answered(&mut self, page: usize, answer: TxPage, glow: bool, cx: &mut Context<Self>) {
        let keep = self.pages_in_view();
        let generation = self.paged.generation();
        let Some(change) = self.paged.answer(generation, page, Ok(answer), &keep) else {
            return;
        };
        let names = self.names.clone();
        let core = |t: &Tx| {
            let t = search::prepare(t);
            t.row(&search::row_view(&t, &names, "USD").name)
        };
        let mut merge = live::glow::Merge {
            added: change.added.clone(),
            removed: change.removed.clone(),
            ..Default::default()
        };
        for (old, new) in &change.changed {
            let prev = live::glow::Previous::between(&core(old), &core(new)).unwrap_or_default();
            merge.changed.push((new.id.clone(), prev));
        }
        if change.is_noop() && !(glow && self.glows.has_pending_notices()) {
            if change.shifted {
                cx.notify();
            }
            return;
        }
        let held: HashSet<String> = self.paged.held().map(|t| t.id.clone()).collect();
        let lit = if glow {
            self.glows
                .merged(&merge, &|id| held.contains(id), Instant::now())
        } else {
            Vec::new()
        };
        self.selected = self.selected.min(self.paged.len().saturating_sub(1));
        report::event(
            cx,
            "search_live",
            serde_json::json!({"added": change.added.len(), "changed": change.changed.len(),
                "removed": change.removed.len(), "rows": self.paged.len(), "glowing": lit,
                "caught_up": !glow}),
        );
        self.glow_started(cx);
        cx.notify();
    }

    fn settle_notices(&mut self, cx: &mut Context<Self>) {
        let held: HashSet<String> = self.paged.held().map(|t| t.id.clone()).collect();
        let lit = self.glows.settle(&|id| held.contains(id), Instant::now());
        if !lit.is_empty() {
            report::event(
                cx,
                "search_live",
                serde_json::json!({"rows": self.paged.len(), "glowing": lit, "notice_only": true}),
            );
            self.glow_started(cx);
            cx.notify();
        }
    }

    fn glow_started(&mut self, cx: &mut Context<Self>) {
        self.glow_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(live::glow::GLOW + Duration::from_millis(50))
                .await;
            this.update(cx, |this, cx| {
                this.glows.prune(Instant::now());
                cx.notify();
            })
            .ok();
        }));
    }

    /// Read the held pages holding `ids` again (an agent's change request named them).
    fn reread(&mut self, ids: &[String], by_agent: bool, cx: &mut Context<Self>) {
        let pages: HashSet<usize> = ids
            .iter()
            .filter_map(|id| self.paged.position(id))
            .map(Paged::page_of)
            .collect();
        if by_agent {
            let now = Instant::now();
            for id in ids.iter().filter(|id| self.paged.position(id).is_some()) {
                self.glows
                    .agent_changed(id, live::glow::Previous::default(), now);
            }
        }
        for page in pages {
            let path = search::path(&self.query, page * PAGE, PAGE);
            self.get(path, cx, move |this, r, cx| {
                if let Some(answer) = r
                    .ok()
                    .and_then(|v| serde_json::from_value::<TxPage>(v).ok())
                {
                    this.answered(page, answer, true, cx);
                }
            });
        }
        self.glow_started(cx);
        cx.notify();
    }

    // ---- selection and opening ------------------------------------------------------------------

    fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        let n = self.paged.len();
        if n == 0 {
            return;
        }
        self.open_pending = false;
        self.selected = ix.min(n - 1);
        self.scroll
            .scroll_to_item(self.selected, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn page_rows(&self) -> usize {
        self.scroll
            .0
            .borrow()
            .base_handle
            .bounds()
            .size
            .height
            .to_f64()
            .div_euclid(f64::from(ROW_HEIGHT))
            .max(1.0) as usize
    }

    /// Previous / Next: a page (200 rows) up or down, as the register's footer.
    fn page_step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let start = Paged::page_of(self.selected) * PAGE;
        let ix = if forward {
            start + PAGE
        } else {
            start.saturating_sub(PAGE)
        };
        if ix >= self.paged.len() {
            return;
        }
        self.select(ix, cx);
        self.scroll.scroll_to_item(ix, ScrollStrategy::Top);
    }

    /// The account a result belongs to: (id, name, currency).
    fn account_of(&self, t: &Tx, cx: &App) -> Option<(String, String, String)> {
        let path = t.account_path.as_deref()?;
        let a = self.accounts.iter().find(|a| a.path == path)?;
        let currency = self
            .state
            .read(cx)
            .session
            .account(&a.id)
            .map(|s| s.currency.clone())
            .unwrap_or_else(|| "USD".into());
        Some((a.id.clone(), a.name.clone(), currency))
    }

    fn currency_of(&self, t: &Tx, cx: &App) -> String {
        self.account_of(t, cx)
            .map(|(_, _, c)| c)
            .unwrap_or_else(|| "USD".into())
    }

    /// The row at `ix` as shown: its amount seen from its account, and what it shows.
    fn shown(&self, ix: usize, cx: &App) -> Option<(Tx, RowView)> {
        let t = search::prepare(self.paged.get(ix)?);
        let v = search::row_view(&t, &self.names, &self.currency_of(&t, cx));
        Some((t, v))
    }

    fn row_anchor(&self, ix: usize, cx: &App) -> Option<Anchor> {
        let (t, v) = self.shown(ix, cx)?;
        let account = self.account_of(&t, cx);
        let core = t.row(&v.name);
        let mut a = Anchor::transaction(&core, account.as_ref().map(|(id, _, _)| id.as_str()));
        a.label = core.anchor_label_in(&self.currency_of(&t, cx));
        if let crate::agent::api::ApiAnchor::Transaction { filters, label, .. } = &mut a.api {
            *filters = Some(search::agent_filters(
                &self.query,
                Paged::page_of(ix) * PAGE,
            ));
            *label = Some(a.label.clone());
        }
        Some(a)
    }

    /// Enter or a click: open the result in its account's register (or answer pick mode).
    fn open_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(kind) = agent_panel::take_pick(cx) {
            let anchors = self.row_anchor(self.selected, cx).into_iter().collect();
            agent_panel::ask(kind, anchors, window, cx);
            return;
        }
        let Some((t, v)) = self.shown(self.selected, cx) else {
            // Its page is on its way (End, Page Down): open it when it arrives.
            self.open_pending = self.selected < self.paged.len();
            return;
        };
        self.open_pending = false;
        let Some((id, name, _)) = self.account_of(&t, cx) else {
            report::event(
                cx,
                "search_open_failed",
                serde_json::json!({"id": t.id, "account_path": t.account_path}),
            );
            return;
        };
        report::event(
            cx,
            "item_opened",
            serde_json::json!({"page": "search", "item": v.name, "id": t.id, "account": name}),
        );
        shell::open_transaction(Route::Account { id, name }, &t.id, window, cx);
    }

    /// Esc in the results: back to the field.
    fn focus_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |s, cx| s.focus(window, cx));
        report::event(cx, "search_focus", serde_json::json!({"on": "field"}));
    }

    fn compact(&self) -> bool {
        let w = self.scroll.0.borrow().base_handle.bounds().size.width;
        // The register's threshold (L47), or the width the columns need in a wide font (L52).
        let needed = px(24.0 + 4.0 * 8.0 + row_draw::PAYEE_MIN + 220.0 + ACCOUNT_WIDTH)
            + self.cols.date
            + self.cols.amount;
        w > px(0.0) && w < needed.max(px(820.0))
    }

    // ---- drawing --------------------------------------------------------------------------------

    fn row(
        &self,
        ix: usize,
        now: Instant,
        agent: &SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = tokens(cx);
        let n = self.paged.len();
        let selected = ix == self.selected;
        // The layout the heads were drawn with this frame, so the two always agree (L52).
        let compact = self.heads_compact.get();
        let base = row_draw::frame("result", ix, n, selected, compact, cx);
        let Some((tx, v)) = self.shown(ix, cx) else {
            return row_draw::loading(base, ix, n, cx).into_any_element();
        };
        let glow = self.glows.get(&tx.id, now);
        let previous = glow.map(|(g, _)| g.previous.clone()).unwrap_or_default();
        let by_agent = glow.is_some_and(|(g, _)| g.by_agent);
        let mut label = search::spoken(&tx, &v, &self.names);
        if let Some((g, _)) = glow {
            label.push_str(", just changed");
            if g.by_agent {
                label.push_str(&format!(" by {agent}"));
            }
            if !g.previous.is_empty() {
                label.push_str(", ");
                label.push_str(&g.previous.spoken());
            }
        }
        let account = tx
            .account_path
            .as_deref()
            .map(|p| self.names.name(p))
            .unwrap_or_default();
        let category = v.category_words(&self.names);
        let probe = row_draw::probe_for("search", ix, cx);
        let tip = SharedString::from(category.clone());
        base.aria_label(label)
            .debug_selector(move || format!("search-result-{ix}"))
            .cursor_pointer()
            .when(selected, |d| d.bg(hsla(t.selected_row)))
            .when_some(row_draw::tint(glow, cx), |d, c| d.bg(c))
            .when(v.dimmed, |d| d.opacity(0.6))
            .hover(move |s| s.bg(hsla(t.selected_row)))
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus, cx);
                this.select(ix, cx);
                this.open_selected(window, cx);
            }))
            .on_a11y_action(AccessibleAction::Focus, {
                let this = cx.entity().downgrade();
                move |_, window, cx| {
                    this.update(cx, |this, cx| {
                        window.focus(&this.focus, cx);
                        this.select(ix, cx);
                    })
                    .ok();
                }
            })
            // Assistive technology's "activate" opens the result, as Enter does.
            .on_a11y_action(AccessibleAction::Click, {
                let this = cx.entity().downgrade();
                move |_, window, cx| {
                    this.update(cx, |this, cx| {
                        window.focus(&this.focus, cx);
                        this.select(ix, cx);
                        this.open_selected(window, cx);
                    })
                    .ok();
                }
            })
            .child(row_draw::date_cell(
                &tx.date,
                &previous,
                self.cols.date,
                probe,
                cx,
            ))
            .child(row_draw::payee_cell(
                ix, &tx.id, &v, &previous, by_agent, agent, probe, false, cx,
            ))
            .child(
                div()
                    .id(("result-category", ix))
                    .w(px(if compact { 150.0 } else { 220.0 }))
                    .min_w(px(CATEGORY_MIN))
                    .flex_shrink(1.0)
                    .relative()
                    .flex()
                    .items_center()
                    .gap_1()
                    .min_w_0()
                    .overflow_hidden()
                    // A long category ends in an ellipsis; the tooltip shows it whole (#49).
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                    })
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .text_color(hsla(t.text_secondary))
                            .child(category),
                    )
                    .children(row_draw::probe_el(probe, "category", None)),
            )
            .child(row_draw::amount_cell(
                &v,
                &previous,
                self.cols.amount,
                probe,
                cx,
            ))
            .child(
                div()
                    .w(px(if compact { 110.0 } else { ACCOUNT_WIDTH }))
                    .min_w(px(ACCOUNT_MIN))
                    .flex_shrink(1.0)
                    .relative()
                    .flex()
                    .justify_end()
                    .text_sm()
                    .overflow_hidden()
                    // The text itself ends in the ellipsis (a flex container's own truncation
                    // would cut the start of a right-aligned name).
                    .child(div().min_w_0().truncate().child(account))
                    .children(row_draw::probe_el(probe, "account", None)),
            )
            .children(row_draw::row_probe(probe, &tx.id))
            .into_any_element()
    }

    fn column_heads(&self, cx: &mut Context<Self>) -> gpui::Div {
        let t = tokens(cx);
        let compact = self.compact();
        self.heads_compact.set(compact);
        div()
            .flex()
            .h(px(28.0))
            .px_3()
            .when(compact, |d| d.gap_1())
            .when(!compact, |d| d.gap_2())
            .items_center()
            .bg(hsla(t.raised))
            .text_color(hsla(t.text_secondary))
            .text_sm()
            .child(div().w(self.cols.date).flex_shrink_0().child("Date"))
            .child(div().flex_1().min_w(px(row_draw::PAYEE_MIN)).child("Payee"))
            .child(
                div()
                    .w(px(if compact { 150.0 } else { 220.0 }))
                    .min_w(px(CATEGORY_MIN))
                    .flex_shrink(1.0)
                    .child("Category"),
            )
            .child(
                div()
                    .w(self.cols.amount)
                    .flex_shrink_0()
                    .flex()
                    .justify_end()
                    .child("Amount"),
            )
            .child(
                div()
                    .w(px(if compact { 110.0 } else { ACCOUNT_WIDTH }))
                    .min_w(px(ACCOUNT_MIN))
                    .flex_shrink(1.0)
                    .flex()
                    .justify_end()
                    .child("Account"),
            )
    }

    fn results(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.cols = crate::pages::columns::RowWidths::measure(window, cx);
        let t = tokens(cx);
        let n = self.paged.len();
        let focused = self.focus.contains_focused(window, cx);
        let now = Instant::now();
        let agent = agent_panel::agent_name(cx);
        let body: AnyElement = if self.query.is_empty() {
            note(search::PROMPT, cx).p_3().into_any_element()
        } else if self.paged.total().is_none() {
            match self.paged.failure() {
                Some(e) => error("search-failed", format!("The search did not load: {e}"), cx),
                None => note("Searching…", cx).p_3().into_any_element(),
            }
        } else if n == 0 {
            let mut d = div()
                .p_3()
                .flex()
                .items_center()
                .gap_1()
                .child(note(search::NO_MATCH, cx));
            if let Some(dym) = self.paged.did_you_mean.clone() {
                d = d.child(note("Did you mean", cx)).child(tag(
                    "did-you-mean",
                    ui::button("did-you-mean", dym.clone()).on_click(cx.listener(
                        move |this, _, w, cx| {
                            let q = dym.clone();
                            this.input.update(cx, |s, cx| s.set_value(q.clone(), w, cx));
                            // A value set here sends no change: search at once.
                            this.timer = None;
                            this.run(q.to_string(), cx);
                        },
                    )),
                ));
            }
            d.into_any_element()
        } else {
            uniform_list(
                "results",
                n,
                cx.processor(move |this, range: Range<usize>, window, cx| {
                    // The rows follow the heads' layout; draw again when the width calls for the
                    // other one (see the register's list, L52).
                    if this.compact() != this.heads_compact.get() {
                        cx.on_next_frame(window, |_, _, cx| cx.notify());
                    }
                    this.rows_shown(range.clone(), cx);
                    range.map(|ix| this.row(ix, now, &agent, cx)).collect()
                }),
            )
            .track_scroll(&self.scroll)
            .flex_1()
            .into_any_element()
        };
        let label = if self.query.is_empty() {
            "Results".to_string()
        } else {
            format!("Results for {}, {n} transactions", self.query)
        };
        div()
            .id("search-results")
            .debug_selector(|| "search-results".to_string())
            .role(Role::ListBox)
            .aria_label(label)
            .track_focus(&self.focus)
            .key_context(LIST)
            .on_action(
                cx.listener(|this, _: &SelectNext, _, cx| this.select(this.selected + 1, cx)),
            )
            .on_action(cx.listener(|this, _: &SelectPrev, _, cx| {
                this.select(this.selected.saturating_sub(1), cx)
            }))
            .on_action(cx.listener(|this, _: &SelectPageDown, _, cx| {
                this.select(this.selected + this.page_rows(), cx)
            }))
            .on_action(cx.listener(|this, _: &SelectPageUp, _, cx| {
                this.select(this.selected.saturating_sub(this.page_rows()), cx)
            }))
            .on_action(cx.listener(|this, _: &SelectFirst, _, cx| this.select(0, cx)))
            .on_action(cx.listener(|this, _: &SelectLast, _, cx| this.select(usize::MAX, cx)))
            .on_action(cx.listener(|this, _: &OpenItem, window, cx| this.open_selected(window, cx)))
            .on_action(cx.listener(|this, _: &Dismiss, window, cx| this.focus_field(window, cx)))
            .flex_1()
            .min_h(px(160.0))
            .overflow_hidden()
            .flex()
            .flex_col()
            .border_1()
            .border_color(if focused {
                hsla(t.accent)
            } else {
                hsla(t.border)
            })
            .child(self.column_heads(cx))
            .child(body)
            .into_any_element()
    }

    fn footer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.paged.total()?;
        let total = self.paged.len();
        let (first, last) = page_bounds(self.selected.min(total.saturating_sub(1)), total);
        let words = showing(first, last, total);
        let start = Paged::page_of(self.selected) * PAGE;
        Some(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(status("search-showing", words, cx))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(tag(
                            "search-previous",
                            ui::button("search-previous", "Previous")
                                .outline()
                                .disabled(start == 0)
                                .on_click(cx.listener(|this, _, _, cx| this.page_step(false, cx))),
                        ))
                        .child(tag(
                            "search-next",
                            ui::button("search-next", "Next")
                                .outline()
                                .disabled(start + PAGE >= total)
                                .on_click(cx.listener(|this, _, _, cx| this.page_step(true, cx))),
                        )),
                )
                .into_any_element(),
        )
    }
}

impl SearchPage {
    // ---- for the in-process tests ------------------------------------------------------------------

    /// The query the results are for.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// The number of results, once read.
    pub fn total(&self) -> Option<usize> {
        self.paged.total()
    }

    /// The focused result's index and id.
    pub fn focused_result(&self) -> (usize, Option<String>) {
        (
            self.selected,
            self.paged.get(self.selected).map(|t| t.id.clone()),
        )
    }

    /// The held result at `ix`, as read.
    pub fn result(&self, ix: usize) -> Option<Tx> {
        self.paged.get(ix).cloned()
    }

    /// The result at `ix`'s accessible name.
    pub fn result_label(&self, ix: usize, cx: &App) -> Option<String> {
        let (t, v) = self.shown(ix, cx)?;
        Some(search::spoken(&t, &v, &self.names))
    }

    /// Whether the query field has the focus.
    pub fn field_focused(&self, window: &Window, cx: &App) -> bool {
        self.input.read(cx).focus_handle(cx).is_focused(window)
    }

    /// Whether the results have the focus.
    pub fn results_focused(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx)
    }
}

impl Focusable for SearchPage {
    /// The field when nothing is searched yet, else the results.
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        if self.query.is_empty() {
            self.input.read(cx).focus_handle(cx)
        } else {
            self.focus.clone()
        }
    }
}

impl Page for SearchPage {
    fn route(&self) -> Route {
        Route::Search {
            query: self.query.clone(),
        }
    }

    fn commands(&self) -> &'static [CommandId] {
        &[CommandId::Search]
    }

    fn hints(&self) -> &'static [CommandId] {
        &[
            CommandId::SelectNext,
            CommandId::OpenItem,
            CommandId::Search,
            CommandId::Dismiss,
        ]
    }

    fn run_command(&mut self, id: CommandId, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match id {
            CommandId::Search => {
                self.focus_field(window, cx);
                true
            }
            _ => false,
        }
    }

    fn anchor(&self, window: &Window, cx: &App) -> Option<Anchor> {
        if !self.focus.contains_focused(window, cx) {
            return None;
        }
        self.row_anchor(self.selected, cx)
    }

    fn reveal(
        &mut self,
        kind: &str,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if kind != "transaction" {
            return false;
        }
        match self.paged.position(id) {
            Some(ix) => {
                window.focus(&self.focus, cx);
                self.select(ix, cx);
                true
            }
            None => false,
        }
    }

    fn entities_changed(
        &mut self,
        entities: &[(String, String)],
        agent: Option<&str>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ids: Vec<String> = entities
            .iter()
            .filter(|(k, _)| k == "transaction")
            .map(|(_, id)| id.clone())
            .collect();
        if !ids.is_empty() {
            self.reread(&ids, agent.is_some(), cx);
        }
    }
}

impl Render for SearchPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens(cx);
        let now = Instant::now();
        // A glow fades frame by frame; with reduced motion it is a steady tint (no frames).
        if self.glows.prune(now) && !Appearance::global(cx).reduced_motion {
            window.request_animation_frame();
        }
        // The agent's pins show on rows: redraw when they change.
        let _ = store::global(cx);
        let title = Route::Search {
            query: String::new(),
        }
        .title();
        if self.open_pending && self.paged.get(self.selected).is_some() {
            self.open_selected(window, cx);
        }
        let results = self.results(window, cx);
        let footer = self.footer(cx);
        div()
            .id("page")
            .role(Role::Main)
            .aria_label(title.clone())
            .size_full()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .child(
                ui::heading("page-title", 1, title)
                    .text_xl()
                    .font_weight(gpui::FontWeight::BOLD),
            )
            .child(
                div()
                    .id("search-field")
                    .role(Role::Search)
                    .flex()
                    .items_center()
                    .gap_1()
                    .max_w(px(560.0))
                    .child(div().flex_1().min_w_0().child(text_input(
                        "search-input",
                        "Search transactions in every account",
                        &self.input,
                    )))
                    .child(tag(
                        "search-help",
                        ui::button("search-help", "?")
                            .accessibility_label("Search syntax")
                            .toggled(self.help_open)
                            .tooltip("Search syntax")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.help_open = !this.help_open;
                                cx.notify();
                            })),
                    )),
            )
            .when(self.help_open, |d| d.child(row_draw::search_help(cx)))
            .child(
                div()
                    .text_sm()
                    .text_color(hsla(t.text_secondary))
                    .child("Every account, newest first. Enter or a click opens the transaction in its account."),
            )
            .child(results)
            .children(footer)
    }
}
