//! Tax (DESIGN.md §5, design P6; the web's `pages/investments/Tax.tsx` and `NotSold.tsx`): the
//! year, the four figures, the accounts left out, the lots turning long-term soon, what is not
//! sold yet (by holding, each opening to its lots; by lot; losses only) and what was sold in the
//! year, each a table. Every figure is the server's (`/investments/tax`, `/tax/unsold`,
//! `/tax/sales`); this file only writes them down.
//!
//! The bottom of the file is the hub the frame calls for the three analysis tabs (Tax,
//! Performance, Allocation) and What if I sell: their body, their sheet, their reads.
use super::model::Pairs;
use super::render::{rows, text};
use super::*;
use crate::{
    appearance::{hsla, tokens},
    commands::{
        CollapseItem, ExpandItem, OpenItem, OpenMenu, SelectFirst, SelectLast, SelectNext,
        SelectPageDown, SelectPageUp, SelectPrev,
    },
    kit::{
        controls::{self, Kind},
        menu::{At, Item, Menu},
        notice::Notice,
        table::{Column, Row, Table},
        values as v,
    },
    pages::bills::widgets::note,
    shell::{
        self,
        agent_panel::{self, AskKind},
    },
    ui::{self, PressExt as _},
};
use gpui::{AnyElement, Bounds, Div, Hsla, Pixels, Role, SharedString, div, rems};
use gpui_component::Disableable as _;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
};

// ---------------------------------------------------------------------------------------------
// Pieces the analysis tabs share
// ---------------------------------------------------------------------------------------------

/// A table's keyboard state: its tab stop and the row the keys act on.
pub(super) struct ListFocus {
    pub handle: FocusHandle,
    pub row: Option<usize>,
}

impl ListFocus {
    pub fn new(cx: &mut App) -> Self {
        ListFocus {
            handle: cx.focus_handle().tab_stop(true),
            row: None,
        }
    }

    /// Move by `by` rows among `len`, or to the first (`Some(0)`) or last (`Some(1)`).
    pub fn step(&mut self, by: isize, end: Option<u8>, len: usize) {
        if len == 0 {
            self.row = None;
            return;
        }
        self.row = Some(match end {
            Some(0) => 0,
            Some(_) => len - 1,
            None => crate::kit::table::moved(self.row.unwrap_or(0), by, len),
        });
    }

    /// The focused row, shown once the person is in the table or has picked a row.
    pub fn shown(&self, len: usize, window: &Window) -> Option<usize> {
        let here = self.handle.is_focused(window);
        self.row
            .filter(|r| *r < len)
            .or(here.then_some(0).filter(|_| len > 0))
    }
}

/// Where each row's "⋯" was drawn last frame, so a menu opened from the keyboard opens under
/// its row (`kit::menu::At::Below`).
pub(super) type Probes = Rc<RefCell<HashMap<String, Bounds<Pixels>>>>;

/// An element that records its bounds under `key` as it is drawn.
pub(super) fn probe(probes: &Probes, key: String) -> impl IntoElement {
    let probes = probes.clone();
    gpui::canvas(
        move |bounds, _, _| {
            probes.borrow_mut().insert(key, bounds);
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full()
}

/// The analysis body's width last frame, in rems (the page is narrower than the window when
/// the agent panel is docked or a sheet is open). Columns are chosen from it.
pub(super) type BodyWidth = Rc<std::cell::Cell<f32>>;

/// The width below which a table drops its secondary columns (account, cost basis, start
/// value), which move under the name or out.
pub(super) const WIDE: f32 = 58.;
/// The width from which a table has room for its account column too.
pub(super) const ROOMY: f32 = 80.;
/// The width below which a table keeps only its name and its figures.
pub(super) const NARROW: f32 = 52.;

/// The colour of a signed figure: positive, negative or the text's.
pub(super) fn tone(value: Option<&str>, cx: &App) -> Hsla {
    let t = tokens(cx);
    hsla(match value.map(v::sign) {
        Some(1) => t.positive,
        Some(-1) => t.negative,
        _ => t.text,
    })
}

/// A gain: signed money in its tone, "—" when the server sent none.
pub(super) fn gain(value: Option<&str>, currency: &str, cx: &App) -> Div {
    match value {
        Some(s) => div()
            .text_color(tone(Some(s), cx))
            .child(v::money_signed(s, currency)),
        None => div()
            .text_color(hsla(tokens(cx).text_secondary))
            .child(v::MISSING),
    }
}

/// A money cell: plain, or "—" muted.
pub(super) fn money_cell(value: Option<&str>, currency: &str, cx: &App) -> Div {
    match value {
        Some(s) => div().child(v::money(Some(s), currency)),
        None => div()
            .text_color(hsla(tokens(cx).text_secondary))
            .child(v::MISSING),
    }
}

/// A figure in a tile: its label, the figure (in `tone`), and one short line.
pub(super) fn tile(
    id: &str,
    label: impl Into<SharedString>,
    figure: impl Into<SharedString>,
    color: Option<Hsla>,
    hint: impl Into<SharedString>,
    cx: &App,
) -> gpui::Stateful<Div> {
    let t = tokens(cx);
    let (label, figure, hint) = (label.into(), figure.into(), hint.into());
    div()
        .id(SharedString::from(id.to_string()))
        .role(Role::Group)
        .aria_label(format!("{label}, {figure}. {hint}"))
        .flex()
        .flex_col()
        .gap_0p5()
        .flex_1()
        .min_w(rems(12.))
        .px_3()
        .py_2()
        .rounded_lg()
        .bg(hsla(t.surface))
        .child(
            div()
                .text_xs()
                .text_color(hsla(t.text_secondary))
                .child(label),
        )
        .child(
            div()
                .text_lg()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(color.unwrap_or(hsla(t.text)))
                .child(figure),
        )
        .child(
            div()
                .text_xs()
                .text_color(hsla(t.text_secondary))
                .child(hint),
        )
}

/// A card's heading.
pub(super) fn card_heading(id: &str, words: impl Into<SharedString>) -> gpui::Stateful<Div> {
    ui::heading(SharedString::from(id.to_string()), 2, words)
        .text_base()
        .font_weight(gpui::FontWeight::SEMIBOLD)
}

/// A row of controls that wraps.
pub(super) fn toolbar() -> Div {
    div().flex().flex_wrap().items_center().gap_2()
}

/// A column of words at a fixed width (a cell with a control or a short phrase that must show
/// whole).
pub(super) fn fixed(key: &'static str, title: &'static str, width: f32) -> Column {
    Column::new(
        key,
        title,
        crate::kit::table::Width::Fixed(rems(width)),
        crate::kit::table::Align::Start,
    )
}

/// Whole days from one `YYYY-MM-DD` to another (the web's `daysBetween`).
pub(super) fn days_between(from: &str, to: &str) -> Option<i64> {
    let day = |s: &str| chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok();
    Some((day(to)? - day(from)?).num_days())
}

impl InvestmentsPage {
    /// Open a holding's page, or ask about it while pick mode waits (as every link of the page).
    pub(super) fn open_holding(
        &mut self,
        account_id: String,
        symbol: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let route = Route::Holding { account_id, symbol };
        if let Some(kind) = agent_panel::take_pick(cx) {
            let mut view = self.view.clone();
            view.tab = Tab::Holdings;
            let anchor = view.agent_anchor(&route, None, &self.active_columns);
            return agent_panel::ask(kind, vec![anchor], window, cx);
        }
        shell::navigate(route, window, cx)
    }

    /// A link to a holding's page.
    pub(super) fn holding_link(
        &self,
        id: String,
        account_id: &str,
        symbol: &str,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let (account_id, symbol) = (account_id.to_owned(), symbol.to_owned());
        controls::link(id, symbol.clone()).on_press(ui::pressed(cx, move |p, w, cx| {
            p.open_holding(account_id.clone(), symbol.clone(), w, cx)
        }))
    }

    /// The scope's account or group, for the anchors.
    pub(super) fn scope_fields(&self) -> serde_json::Map<String, Value> {
        let mut fields = serde_json::Map::new();
        if let Some(id) = account(&self.route) {
            fields.insert("account_id".into(), json!(id));
        } else if !self.view.group.is_empty() {
            fields.insert("group".into(), json!(self.view.group));
        }
        fields
    }
}

// ---------------------------------------------------------------------------------------------
// The Tax tab
// ---------------------------------------------------------------------------------------------

/// The sales read's totals by term, in the web's words (`Tax.tsx`'s `TOTAL_LABEL`).
const TERM_TOTALS: [(&str, &str); 3] = [
    ("short", "Short-term"),
    ("long", "Long-term"),
    ("unknown", "No term"),
];
/// The sales read's term totals that have rows: ("Short-term", its figures), …
pub(super) fn term_totals(d: &Value) -> Vec<(&'static str, &Value)> {
    TERM_TOTALS
        .iter()
        .map(|(term, title)| (*title, &d["totals"][*term]))
        .filter(|(_, total)| total["rows"].as_u64().is_some_and(|n| n > 0))
        .collect()
}

/// How many lots "Turning long-term soon" lists before "Show all" (the web's `SOON_SHOWN`).
const SOON_SHOWN: usize = 8;

/// Not sold yet's views (the web's `VIEWS`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum UnsoldView {
    #[default]
    Holding,
    Lot,
    Losses,
}

const UNSOLD_VIEWS: [(UnsoldView, &str); 3] = [
    (UnsoldView::Holding, "By holding"),
    (UnsoldView::Lot, "By lot"),
    (UnsoldView::Losses, "Losses only"),
];

/// What a row's menu offers.
#[derive(Clone, Debug)]
pub(super) enum TaxAction {
    Sell(String),
    Open(String, String),
    Import(String, String, String),
    Ask(Box<Anchor>),
}

/// The Tax tab's own state beside the page's summary read.
pub(super) struct TaxState {
    pub view: UnsoldView,
    /// `/investments/tax/unsold` for the view (live), then the pages Show more read.
    pub unsold: Value,
    unsold_sub: Option<live::Subscription>,
    unsold_more: Vec<Value>,
    /// `/investments/tax/sales` for the year (live), then the pages Show more read.
    pub sales: Value,
    sales_sub: Option<live::Subscription>,
    sales_more: Vec<Value>,
    /// The holdings (position ids) open to their lots, and their lots as read.
    open: HashSet<String>,
    lots: HashMap<String, Result<Value, String>>,
    soon_all: bool,
    soon: ListFocus,
    unsold_list: ListFocus,
    sold_list: ListFocus,
    pub menu: Option<Menu<TaxAction>>,
    probes: Probes,
    error: Option<(String, String)>,
    /// The analysis tabs' body width (shared by Tax, Performance and Allocation).
    pub width: BodyWidth,
}

impl TaxState {
    pub fn new(cx: &mut App) -> Self {
        TaxState {
            view: UnsoldView::default(),
            unsold: Value::Null,
            unsold_sub: None,
            unsold_more: vec![],
            sales: Value::Null,
            sales_sub: None,
            sales_more: vec![],
            open: HashSet::new(),
            lots: HashMap::new(),
            soon_all: false,
            soon: ListFocus::new(cx),
            unsold_list: ListFocus::new(cx),
            sold_list: ListFocus::new(cx),
            menu: None,
            probes: Probes::default(),
            error: None,
            width: Rc::new(std::cell::Cell::new(0.)),
        }
    }

    pub fn clear(&mut self) {
        self.unsold = Value::Null;
        self.unsold_sub = None;
        self.unsold_more.clear();
        self.sales = Value::Null;
        self.sales_sub = None;
        self.sales_more.clear();
        self.lots.clear();
        self.menu = None;
        self.error = None;
    }
}

/// One line of Not sold yet, in the order drawn.
#[derive(Clone)]
enum Unsold {
    Holding(Value),
    /// A lot under its open holding (`/positions/{id}/lots`), and the holding.
    Lot(Value, Value),
    /// The open holding's shares outside every lot, their value.
    NotInLot(String, Option<String>),
    /// The open holding's lots loading, or why they could not be read.
    Status(String),
    /// "Every lot of …": the open holding has more lots than one read.
    Every(Value),
    /// A row of the By lot and Losses only views.
    TaxLot(Value),
}

/// The query of a read the Tax tab makes beside the summary.
fn tax_query(view: &View, route: &Route, tab: Tab, unsold: UnsoldView) -> (String, Pairs) {
    let mut v = view.clone();
    v.tab = tab;
    v.lots = unsold == UnsoldView::Lot;
    if unsold == UnsoldView::Losses {
        v.tab = Tab::Losses;
    }
    v.cursor.clear();
    let (path, mut pairs) = v.query(route);
    pairs.push(("limit".into(), "200".into()));
    (path, pairs)
}

fn live_query(pairs: &Pairs) -> live::protocol::Query {
    live::protocol::query(
        &pairs
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect::<Vec<_>>(),
    )
}

/// "short-term +$353.64 · long-term +$914.76": a tile's line, its parts joined.
fn line(parts: &[String]) -> String {
    parts
        .iter()
        .filter(|p| !p.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join(" · ")
}

/// The four figures (decision 369), each with its line, in the web's words.
pub(super) fn tax_tiles(
    d: &Value,
    currency: &str,
) -> [(String, String, Option<String>, String); 4] {
    let year = &d["year"];
    let signed = |key: &Value| v::money_signed(key.as_str().unwrap_or("0"), currency);
    let n = |key: &Value| key.as_i64().unwrap_or(0);
    let sold = &d["sold"];
    let income = &d["income"];
    let losses = &d["losses"];
    let not_sold = &d["not_sold"];
    let count = |n: i64, one: &str, many: &str| {
        if n > 0 {
            v::plural(n, one, many)
        } else {
            String::new()
        }
    };
    [
        (
            format!("Sold in {year}"),
            signed(&sold["gain"]),
            sold["gain"].as_str().map(str::to_owned),
            line(&[
                format!("short-term {}", signed(&sold["short_term_gain"])),
                format!("long-term {}", signed(&sold["long_term_gain"])),
                count(
                    n(&sold["without_term"]),
                    "lot with no term",
                    "lots with no term",
                ),
                count(
                    n(&sold["without_gain"]),
                    "lot without a gain",
                    "lots without a gain",
                ),
            ]),
        ),
        (
            "Not sold yet".into(),
            signed(&not_sold["gain"]),
            not_sold["gain"].as_str().map(str::to_owned),
            line(&[
                format!("short-term {}", signed(&not_sold["short_term_gain"])),
                format!("long-term {}", signed(&not_sold["long_term_gain"])),
            ]),
        ),
        (
            format!("Dividends and interest in {year}"),
            v::money(income["total"].as_str(), currency),
            None,
            line(&[
                format!(
                    "dividends {}",
                    v::money(income["dividends"].as_str(), currency)
                ),
                format!(
                    "interest {}",
                    v::money(income["interest"].as_str(), currency)
                ),
                if n(&income["uncategorized_rows"]) > 0 {
                    format!(
                        "{} not counted",
                        v::plural(
                            n(&income["uncategorized_rows"]),
                            "uncategorized row",
                            "uncategorized rows"
                        )
                    )
                } else {
                    String::new()
                },
            ]),
        ),
        (
            "Losses you could use".into(),
            v::money(losses["gain"].as_str(), currency),
            losses["gain"].as_str().map(str::to_owned),
            if n(&losses["lots"]) > 0 {
                format!(
                    "{} worth less than cost",
                    v::plural(n(&losses["lots"]), "lot is", "lots are")
                )
            } else {
                "no lot is worth less than cost".into()
            },
        ),
    ]
}

/// "Left out: Example IRA (tax-deferred) · …": the accounts the tab does not count.
pub(super) fn left_out(d: &Value) -> Option<String> {
    let names: Vec<String> = rows(&d["left_out"])
        .iter()
        .map(|a| {
            format!(
                "{} ({})",
                text(a, "name"),
                v::choice(v::TAX_TREATMENTS, a["tax_treatment"].as_str()).to_lowercase()
            )
        })
        .collect();
    (!names.is_empty()).then(|| format!("Left out: {}", names.join(" · ")))
}

/// What the lots' figures leave out, in one line (the web's `excludedLine`).
pub(super) fn excluded_line(d: &Value) -> Option<String> {
    let name = |id: &str| {
        rows(&d["accounts"])
            .iter()
            .find(|a| a["account_id"] == id)
            .map(|a| text(a, "name").to_owned())
            .unwrap_or_default()
    };
    let ex = &d["excluded"];
    let mut parts: Vec<String> = vec![];
    for h in rows(&ex["not_in_lot"]) {
        parts.push(format!(
            "{} {} shares not in a lot ({})",
            v::units(text(h, "quantity")),
            text(h, "symbol"),
            name(text(h, "account_id"))
        ));
    }
    for h in rows(&ex["over_count"]) {
        parts.push(format!(
            "{}: lots hold more than {} reports",
            text(h, "symbol"),
            name(text(h, "account_id"))
        ));
    }
    let n = |k: &str| ex[k].as_i64().unwrap_or(0);
    if n("no_cost_lots") > 0 {
        parts.push(format!(
            "{} with no cost",
            v::plural(n("no_cost_lots"), "lot", "lots")
        ));
    }
    if n("no_price_lots") > 0 {
        parts.push(format!(
            "{} with no price",
            v::plural(n("no_price_lots"), "lot", "lots")
        ));
    }
    (!parts.is_empty()).then(|| format!("Not in the totals: {}", parts.join(" · ")))
}

/// A holding row's lots cell: "No lots" (with Import lots), "not counted" or "7 lots".
pub(super) fn lots_words(h: &Value) -> (&'static str, Option<String>) {
    let over = v::sign(text(h, "over_count")) > 0;
    let count = h["lot_count"].as_i64().unwrap_or(0);
    if count == 0 && !over {
        ("no-lots", Some("No lots".into()))
    } else if over {
        ("over", Some("not counted".into()))
    } else {
        ("lots", Some(v::plural(count, "lot", "lots")))
    }
}

/// A holding row's notes under its name (the web's `HoldingRow` notes).
fn holding_notes(h: &Value) -> String {
    let mut notes = vec![];
    if v::sign(text(h, "not_in_lot")) > 0 && h["lot_count"].as_i64().unwrap_or(0) > 0 {
        notes.push(format!(
            "{} shares not in a lot",
            v::units(text(h, "not_in_lot"))
        ));
    }
    let without = h["lots_without_gain"].as_i64().unwrap_or(0);
    if without > 0 {
        notes.push(format!(
            "{} without a gain; value and cost count the lots with a gain",
            v::plural(without, "lot", "lots")
        ));
    }
    notes.join(" · ")
}

/// A lot's term in words: "Long", or "long-term from Mar 16, 2027".
fn term_words(term: &str, long_from: Option<&str>) -> String {
    if term == "long" {
        "Long".into()
    } else if let Some(day) = long_from.filter(|d| !d.is_empty()) {
        format!("long-term from {}", v::date(day))
    } else {
        "Short".into()
    }
}

impl InvestmentsPage {
    pub(super) fn tax_load(&mut self, cx: &mut Context<Self>) {
        self.tax.clear();
        if !matches!(
            self.view.tab,
            Tab::Tax | Tab::Sales | Tab::Unsold | Tab::Losses
        ) {
            return;
        }
        let (path, pairs) = tax_query(&self.view, &self.route, Tab::Unsold, self.tax.view);
        self.tax.unsold_sub = Some(live::subscribe(cx, "tax-unsold", &path, live_query(&pairs)));
        let (path, pairs) = tax_query(&self.view, &self.route, Tab::Sales, UnsoldView::Holding);
        self.tax.sales_sub = Some(live::subscribe(cx, "tax-sales", &path, live_query(&pairs)));
    }

    /// Not sold yet's view changed: read it again.
    fn unsold_view(&mut self, view: UnsoldView, cx: &mut Context<Self>) {
        if self.tax.view == view {
            return;
        }
        self.tax.view = view;
        self.tax.unsold = Value::Null;
        self.tax.unsold_more.clear();
        self.tax.unsold_list.row = None;
        let (path, pairs) = tax_query(&self.view, &self.route, Tab::Unsold, view);
        self.tax.unsold_sub = Some(live::subscribe(cx, "tax-unsold", &path, live_query(&pairs)));
        cx.notify();
    }

    pub(super) fn tax_answer(&mut self, id: &str, body: &Value) -> bool {
        if self.tax.unsold_sub.as_ref().is_some_and(|s| s.id() == id) {
            self.tax.unsold = body.clone();
            self.tax.unsold_more.clear();
            // A holding's lots may have changed with it.
            self.tax.lots.clear();
            true
        } else if self.tax.sales_sub.as_ref().is_some_and(|s| s.id() == id) {
            self.tax.sales = body.clone();
            self.tax.sales_more.clear();
            true
        } else {
            false
        }
    }

    /// Show more: the next page of Not sold yet (`unsold`) or of the sales.
    fn tax_more(&mut self, unsold: bool, cx: &mut Context<Self>) {
        let pages = if unsold {
            &self.tax.unsold_more
        } else {
            &self.tax.sales_more
        };
        let first = if unsold {
            &self.tax.unsold
        } else {
            &self.tax.sales
        };
        let Some(cursor) = pages
            .last()
            .unwrap_or(first)
            .get("next_cursor")
            .and_then(Value::as_str)
            .map(str::to_owned)
        else {
            return;
        };
        let Some(api) = self.state.read(cx).api.clone() else {
            return;
        };
        let (path, mut pairs) = if unsold {
            tax_query(&self.view, &self.route, Tab::Unsold, self.tax.view)
        } else {
            tax_query(&self.view, &self.route, Tab::Sales, UnsoldView::Holding)
        };
        pairs.push(("cursor".into(), cursor));
        let url = format!(
            "{path}?{}",
            url::form_urlencoded::Serializer::new(String::new())
                .extend_pairs(&pairs)
                .finish()
        );
        let generation = self.generation;
        let rx = crate::net::spawn(async move { api.get_json::<Value>(&url).await });
        cx.spawn(async move |this, cx| {
            let answer = rx
                .recv()
                .await
                .unwrap_or_else(|e| Err(crate::net::NetError::Other(e.to_string())));
            this.update(cx, |p, cx| {
                if generation != p.generation {
                    return;
                }
                match answer {
                    Ok(page) if unsold => p.tax.unsold_more.push(page),
                    Ok(page) => p.tax.sales_more.push(page),
                    Err(e) => {
                        let what = if unsold {
                            "Could not load what is not sold yet."
                        } else {
                            "Could not load the sales."
                        };
                        let (sentence, raw) = match e {
                            crate::net::NetError::Unreachable(_) => {
                                crate::kit::notice::error_sentence(&e)
                            }
                            _ => (what.to_string(), e.to_string()),
                        };
                        p.tax.error = Some((sentence, raw));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Open or close a holding's lots under its row; the first open reads them.
    fn toggle_lots(&mut self, position: &str, open: bool, cx: &mut Context<Self>) {
        if !open {
            self.tax.open.remove(position);
            cx.notify();
            return;
        }
        self.tax.open.insert(position.to_owned());
        cx.notify();
        if self.tax.lots.get(position).is_some_and(Result::is_ok) {
            return;
        }
        let Some(api) = self.state.read(cx).api.clone() else {
            return;
        };
        let url = format!("/positions/{}/lots?limit=200", segment(position));
        let key = position.to_owned();
        let rx = crate::net::spawn(async move { api.get_json::<Value>(&url).await });
        cx.spawn(async move |this, cx| {
            let answer = rx
                .recv()
                .await
                .unwrap_or_else(|e| Err(crate::net::NetError::Other(e.to_string())));
            this.update(cx, |p, cx| {
                p.tax.lots.insert(
                    key,
                    answer.map_err(|e| format!("Could not load the lots: {e}")),
                );
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn unsold_rows(&self) -> Vec<Value> {
        let key = if self.tax.view == UnsoldView::Holding {
            "holdings"
        } else {
            "lots"
        };
        std::iter::once(&self.tax.unsold)
            .chain(&self.tax.unsold_more)
            .flat_map(|page| rows(&page[key]).iter().cloned())
            .collect()
    }

    /// Not sold yet's lines: the rows, and under each open holding its lots.
    fn unsold_lines(&self) -> Vec<Unsold> {
        let mut out = vec![];
        for row in self.unsold_rows() {
            if self.tax.view != UnsoldView::Holding {
                out.push(Unsold::TaxLot(row));
                continue;
            }
            let position = text(&row, "position_id").to_owned();
            let open = self.tax.open.contains(&position);
            out.push(Unsold::Holding(row.clone()));
            if !open {
                continue;
            }
            match self.tax.lots.get(&position) {
                None => out.push(Unsold::Status("Loading lots…".into())),
                Some(Err(e)) => out.push(Unsold::Status(e.clone())),
                Some(Ok(page)) => {
                    for lot in rows(&page["lots"]) {
                        out.push(Unsold::Lot(lot.clone(), row.clone()));
                    }
                    let unallocated = text(&page["summary"], "unallocated_quantity");
                    if v::sign(unallocated) > 0 {
                        out.push(Unsold::NotInLot(
                            unallocated.to_owned(),
                            page["unallocated_value"].as_str().map(str::to_owned),
                        ));
                    }
                    if page["next_cursor"].is_string() {
                        out.push(Unsold::Every(row.clone()));
                    }
                }
            }
        }
        out
    }

    fn sales_rows(&self) -> Vec<Value> {
        std::iter::once(&self.tax.sales)
            .chain(&self.tax.sales_more)
            .flat_map(|page| rows(&page["rows"]).iter().cloned())
            .collect()
    }

    fn tax_year(&self) -> Option<u64> {
        self.data.as_ref().and_then(|d| d["year"].as_u64())
    }

    /// The anchor for a line of Not sold yet.
    fn unsold_anchor(&self, line: &Unsold) -> Option<Anchor> {
        use crate::agent::api::ApiAnchor;
        let lot = |row: &Value, lot_id: &str| {
            let symbol = text(row, "symbol");
            let mut fields = serde_json::Map::new();
            fields.insert("account_id".into(), json!(text(row, "account_id")));
            fields.insert("symbol".into(), json!(symbol));
            fields.insert("lot_id".into(), json!(lot_id));
            let label = format!("Lot · {symbol}");
            Anchor {
                label: label.clone(),
                api: ApiAnchor::Lot {
                    label: Some(label),
                    fields,
                },
            }
        };
        match line {
            Unsold::Holding(h) => {
                let symbol = text(h, "symbol");
                let mut fields = serde_json::Map::new();
                fields.insert("account_id".into(), json!(text(h, "account_id")));
                if let Some(year) = self.tax_year() {
                    fields.insert("year".into(), json!(year));
                }
                fields.insert("part".into(), json!("unsold_holding"));
                fields.insert("symbol".into(), json!(symbol));
                let label = format!("{symbol} in {} · Not sold yet", text(h, "account_name"));
                Some(Anchor {
                    label: label.clone(),
                    api: ApiAnchor::TaxSummary {
                        label: Some(label),
                        fields,
                    },
                })
            }
            Unsold::Lot(l, h) => Some(lot(h, text(l, "id"))),
            Unsold::TaxLot(l) => Some(lot(l, text(l, "lot_id"))),
            _ => None,
        }
    }

    /// The focused row's anchor on the Tax tab, for `a` and `c` (§6: the focused item).
    pub(super) fn tax_anchor_focused(&self, window: &Window) -> Option<Anchor> {
        if self.tax.unsold_list.handle.is_focused(window) {
            let lines = self.unsold_lines();
            let ix = self.tax.unsold_list.shown(lines.len(), window)?;
            return self.unsold_anchor(lines.get(ix)?);
        }
        if self.tax.sold_list.handle.is_focused(window) {
            let sales = self.sales_rows();
            let ix = self.tax.sold_list.shown(sales.len(), window)?;
            return tax_anchor(sales.get(ix)?, self.tax_year());
        }
        if self.tax.soon.handle.is_focused(window) {
            let soon = rows(&self.data.as_ref()?["turning_long"]);
            let ix = self.tax.soon.shown(soon.len(), window)?;
            return tax_anchor(soon.get(ix)?, None);
        }
        None
    }

    /// The menu of a line of Not sold yet, or of a sale.
    fn tax_menu_items(
        &self,
        agent: &str,
        line: Option<&Unsold>,
        sale: Option<&Value>,
    ) -> Vec<Item<TaxAction>> {
        let mut items = vec![];
        let (row, anchor) = match (line, sale) {
            (Some(l), _) => {
                let row = match l {
                    Unsold::Holding(h) | Unsold::Lot(_, h) => h.clone(),
                    Unsold::TaxLot(l) => l.clone(),
                    _ => return items,
                };
                (row, self.unsold_anchor(l))
            }
            (None, Some(s)) => (s.clone(), tax_anchor(s, self.tax_year())),
            _ => return items,
        };
        if let Some(anchor) = anchor {
            items.push(
                Item::new(
                    TaxAction::Ask(Box::new(anchor)),
                    "ask",
                    format!("Ask {agent} about this"),
                )
                .key("a"),
            );
        }
        let (account_id, symbol) = (text(&row, "account_id"), text(&row, "symbol"));
        if !account_id.is_empty() && !symbol.is_empty() {
            items.push(
                Item::new(
                    TaxAction::Open(account_id.into(), symbol.into()),
                    "open",
                    format!("Open {symbol}"),
                )
                .group(),
            );
        }
        if sale.is_none()
            && let Some(position) = row["position_id"].as_str()
            && row["lot_count"].as_i64().is_none_or(|n| n > 0)
        {
            items.push(Item::new(
                TaxAction::Sell(position.into()),
                "sell",
                "What if I sell…",
            ));
        }
        if sale.is_none() && !account_id.is_empty() && !symbol.is_empty() {
            items.push(Item::new(
                TaxAction::Import(
                    account_id.into(),
                    text(&row, "account_name").into(),
                    symbol.into(),
                ),
                "import",
                "Import lots…",
            ));
        }
        items
    }

    fn open_tax_menu(
        &mut self,
        sold: bool,
        ix: usize,
        at: Option<At>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let agent = agent_panel::agent_name(cx).to_string();
        let (items, name, key) = if sold {
            let sales = self.sales_rows();
            let Some(sale) = sales.get(ix) else { return };
            self.tax.sold_list.row = Some(ix);
            (
                self.tax_menu_items(&agent, None, Some(sale)),
                format!(
                    "{} sold {}",
                    text(sale, "symbol"),
                    v::date(text(sale, "disposed_on"))
                ),
                format!("sold-{ix}"),
            )
        } else {
            let lines = self.unsold_lines();
            let Some(line) = lines.get(ix) else { return };
            self.tax.unsold_list.row = Some(ix);
            let name = match line {
                Unsold::Holding(h) => text(h, "symbol").to_owned(),
                Unsold::Lot(l, h) => format!(
                    "{} lot of {}",
                    text(h, "symbol"),
                    v::date(text(l, "acquired_on"))
                ),
                Unsold::TaxLot(l) => format!(
                    "{} lot of {}",
                    text(l, "symbol"),
                    v::date(text(l, "acquired_on"))
                ),
                _ => return,
            };
            (
                self.tax_menu_items(&agent, Some(line), None),
                name,
                format!("unsold-{ix}"),
            )
        };
        if items.is_empty() {
            return;
        }
        let at = at
            .or_else(|| self.tax.probes.borrow().get(&key).copied().map(At::Below))
            .unwrap_or(At::Pointer(window.mouse_position()));
        self.tax.menu = Some(
            Menu::open(items, at, window, cx).named("tax-menu", format!("More actions for {name}")),
        );
        cx.notify();
    }

    fn close_tax_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(m) = self.tax.menu.take() {
            m.close(&self.focus, window, cx);
        }
        cx.notify();
    }

    fn choose_tax(&mut self, action: TaxAction, window: &mut Window, cx: &mut Context<Self>) {
        self.close_tax_menu(window, cx);
        match action {
            TaxAction::Ask(anchor) => {
                let kind = agent_panel::take_pick(cx).unwrap_or(AskKind::Ask);
                agent_panel::ask(kind, vec![*anchor], window, cx);
            }
            TaxAction::Open(account_id, symbol) => {
                self.open_holding(account_id, symbol, window, cx)
            }
            TaxAction::Sell(position) => self.open_sell(Some(position), window, cx),
            TaxAction::Import(account_id, account_name, symbol) => {
                self.import_lots(account_id, account_name, symbol, window, cx)
            }
        }
    }

    /// The lot import form for one holding (or a whole account, `symbol` empty).
    pub(super) fn import_lots(
        &mut self,
        account_id: String,
        account_name: String,
        symbol: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit(Form::Import, window, cx);
        self.lot_destination = Some(LotDestination {
            account_id,
            account_name,
            symbol,
        });
        cx.notify();
    }

    /// Enter on a line of Not sold yet: a holding's or a lot's menu; a lot under its holding
    /// opens the holding.
    fn open_unsold(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lines = self.unsold_lines();
        let Some(ix) = self.tax.unsold_list.shown(lines.len(), window) else {
            return;
        };
        match &lines[ix] {
            Unsold::Holding(_) | Unsold::TaxLot(_) => {
                self.open_tax_menu(false, ix, None, window, cx)
            }
            Unsold::Lot(_, h) | Unsold::Every(h) => self.open_holding(
                text(h, "account_id").into(),
                text(h, "symbol").into(),
                window,
                cx,
            ),
            _ => {}
        }
    }

    /// → and ←: open a holding's lots or step into them; close them or go to the holding.
    fn unsold_tree(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        let lines = self.unsold_lines();
        let Some(ix) = self.tax.unsold_list.shown(lines.len(), window) else {
            return;
        };
        match &lines[ix] {
            Unsold::Holding(h) => {
                let position = text(h, "position_id").to_owned();
                let can = h["lot_count"].as_i64().unwrap_or(0) > 0 && !position.is_empty();
                let is_open = self.tax.open.contains(&position);
                if open && can && is_open {
                    self.tax.unsold_list.row = Some((ix + 1).min(lines.len() - 1));
                } else if can {
                    self.toggle_lots(&position, open, cx);
                }
            }
            _ if !open => {
                // Back to the holding this line sits under.
                if let Some(parent) = lines[..ix]
                    .iter()
                    .rposition(|l| matches!(l, Unsold::Holding(_)))
                {
                    self.tax.unsold_list.row = Some(parent);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    fn open_sold(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.sales_rows().len();
        if let Some(ix) = self.tax.sold_list.shown(n, window) {
            self.open_tax_menu(true, ix, None, window, cx);
        }
    }

    fn open_soon(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.data.as_ref() else { return };
        let soon = rows(&d["turning_long"]).to_vec();
        if let Some(lot) = self
            .tax
            .soon
            .shown(soon.len(), window)
            .and_then(|ix| soon.get(ix))
        {
            self.open_holding(
                text(lot, "account_id").into(),
                text(lot, "symbol").into(),
                window,
                cx,
            )
        }
    }

    /// The Tax tab.
    pub(super) fn tax_body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(d) = self.data.clone() else {
            return div()
                .children(self.loading("Loading the tax figures…", cx))
                .into_any_element();
        };
        let unit = self.currency(cx);
        let wide = self.body_rems(window) >= WIDE;
        let mut body = div().flex().flex_col().gap_4();
        if rows(&d["accounts"]).is_empty() {
            return body
                .child(card_heading("tax-none", "No taxable accounts"))
                .children(left_out(&d).map(|l| note(l, cx)))
                .into_any_element();
        }
        // The year, What if I sell and the export.
        let years: Vec<(i64, String)> = rows(&d["years"])
            .iter()
            .filter_map(Value::as_i64)
            .map(|y| (y, y.to_string()))
            .collect();
        let year = d["year"].as_i64().unwrap_or_default();
        let options: Vec<(i64, &str)> = years.iter().map(|(y, s)| (*y, s.as_str())).collect();
        let export_year = d["year"].as_u64();
        body = body.child(
            toolbar()
                .child(note("Tax year", cx))
                .child(controls::segmented(
                    "tax-year",
                    &options,
                    year,
                    controls::chosen(cx, |p: &mut Self, y: i64, _, cx| {
                        p.view.year = y.to_string();
                        p.change(cx)
                    }),
                ))
                .child(div().flex_1())
                .child(
                    controls::button("tax-sell", "What if I sell…", Kind::Standard)
                        .on_press(ui::pressed(cx, |p, w, cx| p.open_sell(None, w, cx))),
                )
                .when_some(export_year, |bar, y| {
                    bar.child(
                        controls::button(
                            "tax-export",
                            format!("Export {y} sales…"),
                            Kind::Standard,
                        )
                        .tooltip("Form 8949 column order")
                        .disabled(self.busy)
                        .on_press(ui::pressed(cx, move |p, _, cx| p.export_sales(y, cx))),
                    )
                }),
        );
        if let Some(l) = left_out(&d) {
            body = body.child(note(l, cx));
        }
        let mut tiles = div().flex().flex_wrap().gap_3();
        for (i, (label, figure, toned, hint)) in tax_tiles(&d, &unit).into_iter().enumerate() {
            let color = toned.map(|s| tone(Some(&s), cx));
            tiles = tiles.child(tile(
                &format!("tax-tile-{i}"),
                label,
                figure,
                color,
                hint,
                cx,
            ));
        }
        body = body.child(tiles);
        if !rows(&d["turning_long"]).is_empty() {
            body = body.child(self.turning_long(&d, &unit, wide, window, cx));
        }
        body = body.child(self.not_sold_card(&unit, wide, window, cx));
        body = body.child(self.sold_card(&d, &unit, wide, window, cx));
        let menu = self.tax.menu.as_ref().map(|m| {
            m.render(
                window,
                cx,
                |p: &mut Self, action, w, cx| p.choose_tax(action, w, cx),
                |p, w, cx| p.close_tax_menu(w, cx),
                |p| p.tax.menu.as_mut(),
            )
        });
        body.children(menu).into_any_element()
    }

    fn turning_long(
        &mut self,
        d: &Value,
        unit: &str,
        wide: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let all = rows(&d["turning_long"]);
        let shown = if self.tax.soon_all {
            all
        } else {
            &all[..all.len().min(SOON_SHOWN)]
        };
        let as_of = text(d, "as_of");
        let narrow = self.body_rems(window) < NARROW;
        let mut columns = vec![if narrow {
            Column::fill("holding", "Holding")
        } else {
            fixed("holding", "Holding", 7.)
        }];
        if wide {
            columns.push(Column::words("account", "Account", rems(14.)));
        }
        if !narrow {
            columns.push(Column::number("shares", "Shares", rems(5.)));
        }
        columns.push(Column::amount("gain", "Gain"));
        if !narrow {
            columns.push(Column::new(
                "long",
                "Long-term",
                crate::kit::table::Width::Fixed(rems(18.)),
                crate::kit::table::Align::Start,
            ));
        }
        let mut list = vec![];
        for (ix, lot) in shown.iter().enumerate() {
            let symbol = text(lot, "symbol");
            let days = days_between(as_of, text(lot, "long_from")).unwrap_or(0);
            let when = format!(
                "long-term from {} · in {}",
                v::date(text(lot, "long_from")),
                v::plural(days, "day", "days")
            );
            let label = format!(
                "{symbol} lot of {}, {}, {when}",
                v::date(text(lot, "acquired_on")),
                v::money_signed(text(lot, "gain"), unit)
            );
            let holding = div()
                .flex()
                .flex_col()
                .items_start()
                .child(self.holding_link(
                    format!("soon-{ix}-link"),
                    text(lot, "account_id"),
                    symbol,
                    cx,
                ))
                .when(narrow, |d| {
                    d.child(
                        note(
                            format!("{} shares · {when}", v::units(text(lot, "quantity"))),
                            cx,
                        )
                        .text_xs(),
                    )
                });
            let row = Row::item(format!("soon-{ix}"), label)
                .cell(holding)
                .when(wide, |r| {
                    r.cell(note(text(lot, "account_name").to_owned(), cx))
                })
                .when(!narrow, |r| {
                    r.cell(div().child(v::units(text(lot, "quantity"))))
                })
                .cell(gain(lot["gain"].as_str(), unit, cx))
                .when(!narrow, |r| r.cell(note(when.clone(), cx).truncate()))
                .on_press(Rc::new(ui::pressed(cx, move |p, w, cx| {
                    p.tax.soon.row = Some(ix);
                    w.focus(&p.tax.soon.handle, cx);
                    cx.notify()
                })));
            list.push(row);
        }
        let n = shown.len();
        let focused = self.tax.soon.shown(n, window);
        let here = self.tax.soon.handle.is_focused(window);
        let table = Table::new("tax-soon", "Turning long-term soon", columns)
            .rows(list)
            .focused(focused)
            .track_focus(&self.tax.soon.handle)
            .end_width(rems(0.))
            .render(window, cx)
            .rounded_md()
            .border_2()
            .border_color(ui::focus_border(here, cx))
            .on_action(cx.listener(move |p, _: &SelectNext, _, cx| {
                p.tax.soon.step(1, None, n);
                cx.notify()
            }))
            .on_action(cx.listener(move |p, _: &SelectPrev, _, cx| {
                p.tax.soon.step(-1, None, n);
                cx.notify()
            }))
            .on_action(cx.listener(move |p, _: &SelectFirst, _, cx| {
                p.tax.soon.step(0, Some(0), n);
                cx.notify()
            }))
            .on_action(cx.listener(move |p, _: &SelectLast, _, cx| {
                p.tax.soon.step(0, Some(1), n);
                cx.notify()
            }))
            .on_action(cx.listener(|p, _: &OpenItem, w, cx| p.open_soon(w, cx)));
        let mut card = ui::surface(cx)
            .child(card_heading("tax-soon-heading", "Turning long-term soon"))
            .child(table);
        if !self.tax.soon_all && all.len() > SOON_SHOWN {
            card = card.child(
                div().child(
                    controls::button(
                        "tax-soon-all",
                        format!("Show all {}", all.len()),
                        Kind::Quiet,
                    )
                    .on_press(ui::pressed(cx, |p, _, cx| {
                        p.tax.soon_all = true;
                        cx.notify()
                    })),
                ),
            );
        }
        card
    }

    fn not_sold_card(
        &mut self,
        unit: &str,
        wide: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let view = self.tax.view;
        let account_column = account(&self.route).is_none();
        let header = toolbar()
            .justify_between()
            .child(card_heading("tax-unsold-heading", "Not sold yet"))
            .child(controls::segmented(
                "tax-unsold-view",
                &UNSOLD_VIEWS,
                view,
                controls::chosen(cx, |p: &mut Self, v, _, cx| p.unsold_view(v, cx)),
            ));
        let mut card = ui::surface(cx).child(header);
        if let Some((sentence, details)) = self.tax.error.clone() {
            card = card.child(Notice::error("tax-error", sentence).details(details));
        }
        if self.tax.unsold.is_null() {
            return card.child(note(
                live::waiting_words(
                    self.tax.unsold_sub.as_ref(),
                    "Loading what is not sold yet…",
                    cx,
                ),
                cx,
            ));
        }
        let lines = self.unsold_lines();
        if lines.is_empty() {
            return card.child(note(
                if view == UnsoldView::Losses {
                    "No lot is worth less than it cost."
                } else {
                    "Nothing is held in a taxable account."
                },
                cx,
            ));
        }
        let show_account = account_column && self.body_rems(window) >= ROOMY;
        // Narrow, the lots or term words move under the name.
        let narrow = self.body_rems(window) < NARROW;
        let mut columns = vec![Column::words("holding", "Holding", rems(22.))];
        if show_account {
            columns.push(Column::words("account", "Account", rems(12.)));
        }
        if wide {
            columns.push(Column::amount("basis", "Cost basis"));
        }
        columns.extend([
            Column::amount("value", "Value"),
            Column::amount("short", "Short-term"),
            Column::amount("long", "Long-term"),
        ]);
        let lots_column = fixed(
            "lots",
            if view == UnsoldView::Holding {
                "Lots"
            } else {
                "Term"
            },
            if view == UnsoldView::Holding {
                11.
            } else {
                13.
            },
        );
        if !narrow {
            columns.push(lots_column);
        }
        let muted = hsla(tokens(cx).text_secondary);
        let mut list = vec![];
        for (ix, line) in lines.iter().enumerate() {
            let press = Rc::new(ui::pressed(cx, move |p: &mut Self, w, cx| {
                p.tax.unsold_list.row = Some(ix);
                w.focus(&p.tax.unsold_list.handle, cx);
                cx.notify()
            }));
            let row = match line {
                Unsold::Holding(h) => {
                    let symbol = text(h, "symbol");
                    let counted = h["lot_count"].as_i64().unwrap_or(0) > 0;
                    let position = text(h, "position_id").to_owned();
                    let opens = counted && !position.is_empty();
                    let open = self.tax.open.contains(&position);
                    let value = if counted {
                        h["lots_value"].as_str()
                    } else {
                        h["market_value"].as_str()
                    };
                    let (kind, words) = lots_words(h);
                    let notes = holding_notes(h);
                    let label = format!(
                        "{symbol} in {}, value {}, short-term {}, long-term {}, {}",
                        text(h, "account_name"),
                        v::money(value, unit),
                        h["short_term_gain"]
                            .as_str()
                            .map_or(v::MISSING.into(), |g| v::money_signed(g, unit)),
                        h["long_term_gain"]
                            .as_str()
                            .map_or(v::MISSING.into(), |g| v::money_signed(g, unit)),
                        words.clone().unwrap_or_default()
                    );
                    let mut name = div().flex().flex_col().min_w_0().child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap_2()
                            .min_w_0()
                            .child(self.holding_link(
                                format!("unsold-{ix}-link"),
                                text(h, "account_id"),
                                symbol,
                                cx,
                            ))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .truncate()
                                    .child(text(h, "name").to_owned()),
                            ),
                    );
                    if account_column && !show_account {
                        name = name.child(note(text(h, "account_name").to_owned(), cx).text_xs());
                    }
                    if !notes.is_empty() {
                        name = name.child(div().text_xs().text_color(muted).child(notes));
                    }
                    let lots_cell = if kind == "no-lots" {
                        let (a, n, s) = (
                            text(h, "account_id").to_owned(),
                            text(h, "account_name").to_owned(),
                            symbol.to_owned(),
                        );
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(controls::state_pill("No lots", controls::Tone::Warning, cx))
                            .child(
                                controls::link(format!("unsold-{ix}-import"), "Import lots…")
                                    .accessibility_label(format!("Import lots for {symbol}"))
                                    .on_press(ui::pressed(cx, move |p, w, cx| {
                                        p.import_lots(a.clone(), n.clone(), s.clone(), w, cx)
                                    })),
                            )
                    } else {
                        note(words.unwrap_or_default(), cx)
                    };
                    let (name, lots_cell) = if narrow {
                        (name.child(lots_cell.text_xs()), None)
                    } else {
                        (name, Some(lots_cell))
                    };
                    let mut row = Row::item(format!("unsold-{ix}"), label)
                        .open(opens.then_some(open))
                        .cell(name)
                        .when(show_account, |r| {
                            r.cell(note(text(h, "account_name").to_owned(), cx).truncate())
                        })
                        .when(wide, |r| {
                            r.cell(money_cell(
                                h["lots_cost_basis"].as_str().filter(|_| counted),
                                unit,
                                cx,
                            ))
                        })
                        .cell(money_cell(value, unit, cx))
                        .cell(gain(h["short_term_gain"].as_str(), unit, cx))
                        .cell(gain(h["long_term_gain"].as_str(), unit, cx))
                        .when_some(lots_cell, |r, c| r.cell(c))
                        .end(self.more_button(false, ix, symbol, cx))
                        .on_press(press);
                    if opens {
                        let pos = position.clone();
                        row = row.on_toggle(Rc::new(ui::pressed(cx, move |p, _, cx| {
                            p.tax.unsold_list.row = Some(ix);
                            p.toggle_lots(&pos, !open, cx)
                        })));
                    }
                    row
                }
                Unsold::Lot(lot, _) => {
                    let long = text(lot, "term") == "long";
                    let g = lot["unrealized_gain"].as_str();
                    let label = format!(
                        "Lot of {}, {} shares, {}",
                        v::date(text(lot, "acquired_on")),
                        v::units(text(lot, "remaining")),
                        term_words(text(lot, "term"), lot["long_on"].as_str())
                    );
                    Row::item(format!("unsold-{ix}"), label)
                        .depth(1)
                        .cell(
                            div()
                                .flex()
                                .flex_col()
                                .text_sm()
                                .child(
                                    div()
                                        .whitespace_nowrap()
                                        .child(v::date(text(lot, "acquired_on"))),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(muted)
                                        .child(format!("{} sh", v::units(text(lot, "remaining")))),
                                )
                                .when(narrow, |d| {
                                    d.child(div().text_xs().text_color(muted).child(term_words(
                                        text(lot, "term"),
                                        lot["long_on"].as_str(),
                                    )))
                                }),
                        )
                        .when(show_account, |r| r.cell(div()))
                        .when(wide, |r| {
                            r.cell(money_cell(lot["remaining_basis"].as_str(), unit, cx))
                        })
                        .cell(money_cell(lot["market_value"].as_str(), unit, cx))
                        .cell(if long {
                            gain(None, unit, cx)
                        } else {
                            gain(g, unit, cx)
                        })
                        .cell(if long {
                            gain(g, unit, cx)
                        } else {
                            gain(None, unit, cx)
                        })
                        .when(!narrow, |r| {
                            r.cell(
                                note(term_words(text(lot, "term"), lot["long_on"].as_str()), cx)
                                    .text_xs(),
                            )
                        })
                        .on_press(press)
                }
                Unsold::NotInLot(quantity, value) => Row::item(
                    format!("unsold-{ix}"),
                    format!("Not in a lot, {} shares", v::units(quantity)),
                )
                .depth(1)
                .cell(
                    div().flex().gap_2().child("Not in a lot").child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(format!("{} sh", v::units(quantity))),
                    ),
                )
                .when(show_account, |r| r.cell(div()))
                .when(wide, |r| r.cell(note("unknown", cx)))
                .cell(money_cell(value.as_deref(), unit, cx))
                .cell(gain(None, unit, cx))
                .cell(gain(None, unit, cx))
                .when(!narrow, |r| r.cell(div()))
                .on_press(press),
                Unsold::Status(words) => Row::item(format!("unsold-{ix}"), words.clone())
                    .depth(1)
                    .cell(note(words.clone(), cx))
                    .on_press(press),
                Unsold::Every(h) => {
                    let symbol = text(h, "symbol");
                    Row::item(format!("unsold-{ix}"), format!("Every lot of {symbol}"))
                        .depth(1)
                        .cell(self.holding_link(
                            format!("unsold-{ix}-every"),
                            text(h, "account_id"),
                            &format!("Every lot of {symbol}"),
                            cx,
                        ))
                        .on_press(press)
                }
                Unsold::TaxLot(lot) => {
                    let symbol = text(lot, "symbol");
                    let long = text(lot, "term") == "long";
                    let g = lot["gain"].as_str();
                    let label = format!(
                        "{symbol} lot of {}, {} shares, {}",
                        v::date(text(lot, "acquired_on")),
                        v::units(text(lot, "quantity")),
                        g.map_or(v::MISSING.into(), |g| v::money_signed(g, unit))
                    );
                    Row::item(format!("unsold-{ix}"), label)
                        .cell(
                            div()
                                .flex()
                                .flex_col()
                                .items_start()
                                .child(self.holding_link(
                                    format!("unsold-{ix}-link"),
                                    text(lot, "account_id"),
                                    symbol,
                                    cx,
                                ))
                                .child(div().text_xs().text_color(muted).child(format!(
                                    "{} · {} sh",
                                    v::date(text(lot, "acquired_on")),
                                    v::units(text(lot, "quantity"))
                                )))
                                .when(narrow, |d| {
                                    d.child(div().text_xs().text_color(muted).child(term_words(
                                        text(lot, "term"),
                                        lot["long_from"].as_str(),
                                    )))
                                }),
                        )
                        .when(show_account, |r| {
                            r.cell(note(text(lot, "account_name").to_owned(), cx).truncate())
                        })
                        .when(wide, |r| {
                            r.cell(money_cell(lot["cost_basis"].as_str(), unit, cx))
                        })
                        .cell(money_cell(lot["value"].as_str(), unit, cx))
                        .cell(if long {
                            gain(None, unit, cx)
                        } else {
                            gain(g, unit, cx)
                        })
                        .cell(if long {
                            gain(g, unit, cx)
                        } else {
                            gain(None, unit, cx)
                        })
                        .when(!narrow, |r| {
                            r.cell(
                                note(term_words(text(lot, "term"), lot["long_from"].as_str()), cx)
                                    .text_xs(),
                            )
                        })
                        .end(self.more_button(false, ix, symbol, cx))
                        .on_press(press)
                }
            };
            list.push(row);
        }
        let totals = &self.tax.unsold["totals"];
        list.push(
            Row::total("unsold-total", "Total")
                .cell(div().font_weight(gpui::FontWeight::SEMIBOLD).child("Total"))
                .when(show_account, |r| r.cell(div()))
                .when(wide, |r| {
                    r.cell(money_cell(totals["cost_basis"].as_str(), unit, cx))
                })
                .cell(money_cell(totals["value"].as_str(), unit, cx))
                .cell(gain(totals["short_term_gain"].as_str(), unit, cx))
                .cell(gain(totals["long_term_gain"].as_str(), unit, cx))
                .when(!narrow, |r| r.cell(div())),
        );
        let n = lines.len();
        let focused = self.tax.unsold_list.shown(n, window);
        let here = self.tax.unsold_list.handle.is_focused(window);
        let table = Table::new("tax-unsold", "Not sold yet", columns)
            .rows(list)
            .focused(focused)
            .track_focus(&self.tax.unsold_list.handle)
            .end_width(rems(2.5))
            .render(window, cx)
            .rounded_md()
            .border_2()
            .border_color(ui::focus_border(here, cx));
        let table = list_keys(table, n, cx, |p| &mut p.tax.unsold_list)
            .on_action(cx.listener(|p, _: &OpenItem, w, cx| p.open_unsold(w, cx)))
            .on_action(cx.listener(|p, _: &OpenMenu, w, cx| p.open_unsold(w, cx)))
            .on_action(cx.listener(|p, _: &ExpandItem, w, cx| p.unsold_tree(true, w, cx)))
            .on_action(cx.listener(|p, _: &CollapseItem, w, cx| p.unsold_tree(false, w, cx)));
        card = card.child(table);
        let more = self
            .tax
            .unsold_more
            .last()
            .unwrap_or(&self.tax.unsold)
            .get("next_cursor")
            .is_some_and(Value::is_string);
        if more {
            card = card.child(
                div().child(
                    controls::button("tax-unsold-more", "Show more", Kind::Quiet)
                        .on_press(ui::pressed(cx, |p, _, cx| p.tax_more(true, cx))),
                ),
            );
        }
        if let Some(line) = excluded_line(&self.tax.unsold) {
            card = card.child(note(line, cx).text_xs());
        }
        card
    }

    /// A row's "⋯": its menu, under it.
    fn more_button(&self, sold: bool, ix: usize, name: &str, cx: &Context<Self>) -> Div {
        let key = format!("{}-{ix}", if sold { "sold" } else { "unsold" });
        div()
            .relative()
            .child(probe(&self.tax.probes, key.clone()))
            .child(
                controls::button(format!("{key}-more"), "⋯", Kind::Quiet)
                    .accessibility_label(format!("More actions for {name}"))
                    .on_press(ui::pressed(cx, move |p, w, cx| {
                        p.open_tax_menu(sold, ix, None, w, cx)
                    })),
            )
    }

    fn sold_card(
        &mut self,
        d: &Value,
        unit: &str,
        wide: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let year = &d["year"];
        let mut card =
            ui::surface(cx).child(card_heading("tax-sold-heading", format!("Sold in {year}")));
        let first = self.tax.sales.clone();
        for f in rows(&first["feed_accounts"]) {
            let (a, n) = (text(f, "account_id").to_owned(), text(f, "name").to_owned());
            let words = match f["lots_as_of"].as_str() {
                Some(day) => format!(
                    "{}: lots imported from the broker as of {}",
                    text(f, "name"),
                    v::date(day)
                ),
                None => format!("{}: no lots imported from the broker", text(f, "name")),
            };
            card = card.child(
                toolbar().child(div().text_sm().child(words)).child(
                    controls::link(format!("tax-feed-{a}-import"), "Import lots…")
                        .accessibility_label(format!("Import lots for {n}"))
                        .on_press(ui::pressed(cx, move |p, w, cx| {
                            p.import_lots(a.clone(), n.clone(), String::new(), w, cx)
                        })),
                ),
            );
        }
        let sales = self.sales_rows();
        if first.is_null() {
            card = card.child(note(
                live::waiting_words(self.tax.sales_sub.as_ref(), "Loading the sales…", cx),
                cx,
            ));
        } else if sales.is_empty() {
            card = card.child(
                div()
                    .text_sm()
                    .child(format!("Nothing was sold in a taxable account in {year}.")),
            );
        } else {
            card = card.child(self.sold_table(&first, &sales, unit, wide, window, cx));
            let more = self
                .tax
                .sales_more
                .last()
                .unwrap_or(&first)
                .get("next_cursor")
                .is_some_and(Value::is_string);
            if more {
                card = card.child(
                    div().child(
                        controls::button("tax-sold-more", "Show more", Kind::Quiet)
                            .on_press(ui::pressed(cx, |p, _, cx| p.tax_more(false, cx))),
                    ),
                );
            }
        }
        card.child(
            note(
                "Purser estimates no tax. File from your broker's 1099-B.",
                cx,
            )
            .text_xs(),
        )
    }

    fn sold_table(
        &mut self,
        first: &Value,
        sales: &[Value],
        unit: &str,
        wide: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let wash = TERM_TOTALS
            .iter()
            .any(|(t, _)| v::sign(text(&first["totals"][*t], "wash_sale_adjustment")) != 0);
        let account_column = account(&self.route).is_none() && self.body_rems(window) >= ROOMY;
        let mut columns = vec![
            Column::date("sold", "Sold"),
            Column::words("holding", "Holding", rems(8.)),
        ];
        if account_column {
            columns.push(Column::words("account", "Account", rems(12.)));
        }
        let narrow = self.body_rems(window) < NARROW;
        if !narrow {
            columns.extend([
                Column::number("shares", "Shares", rems(5.)),
                Column::amount("proceeds", "Proceeds"),
                Column::amount("basis", "Cost basis"),
            ]);
        }
        columns.extend([
            Column::amount("gain", "Gain"),
            Column::words("term", "Term", rems(4.)),
        ]);
        if wash && wide {
            columns.push(Column::amount("wash", "Wash sale"));
        }
        if wide {
            columns.push(Column::date("bought", "Bought"));
        }
        let muted = hsla(tokens(cx).text_secondary);
        let term_word = |t: Option<&str>| match t {
            Some("short") => "Short",
            Some("long") => "Long",
            _ => v::MISSING,
        };
        let mut list = vec![];
        for (ix, sale) in sales.iter().enumerate() {
            let symbol = text(sale, "symbol");
            let label = format!(
                "{} {symbol} sold {}, {}",
                v::units(text(sale, "quantity")),
                v::date(text(sale, "disposed_on")),
                sale["realized_gain"]
                    .as_str()
                    .map_or(v::MISSING.into(), |g| v::money_signed(g, unit))
            );
            let basis = money_cell(sale["cost_basis"].as_str(), unit, cx)
                .when(sale["cost_source"] == "average", |d| {
                    d.child(div().text_xs().text_color(muted).child("average cost"))
                });
            let row = Row::item(format!("sold-{ix}"), label)
                .cell(div().child(v::date(text(sale, "disposed_on"))))
                .cell(
                    div()
                        .flex()
                        .flex_col()
                        .items_start()
                        .child(self.holding_link(
                            format!("sold-{ix}-link"),
                            text(sale, "account_id"),
                            symbol,
                            cx,
                        ))
                        .when(narrow, |d| {
                            d.child(
                                note(
                                    format!(
                                        "{} sh · proceeds {} · cost {}",
                                        v::units(text(sale, "quantity")),
                                        v::money(sale["proceeds"].as_str(), unit),
                                        v::money(sale["cost_basis"].as_str(), unit)
                                    ),
                                    cx,
                                )
                                .text_xs(),
                            )
                        }),
                )
                .when(account_column, |r| {
                    r.cell(note(text(sale, "account_name").to_owned(), cx).truncate())
                })
                .when(!narrow, |r| {
                    r.cell(div().child(v::units(text(sale, "quantity"))))
                        .cell(money_cell(sale["proceeds"].as_str(), unit, cx))
                        .cell(basis.flex().flex_col().items_end())
                })
                .cell(gain(sale["realized_gain"].as_str(), unit, cx))
                .cell(div().child(term_word(sale["term"].as_str())))
                .when(wash && wide, |r| {
                    r.cell(money_cell(sale["wash_sale_adjustment"].as_str(), unit, cx))
                })
                .when(wide, |r| {
                    r.cell(note(v::date_opt(sale["acquired_on"].as_str()), cx))
                })
                .end(self.more_button(true, ix, symbol, cx))
                .on_press(Rc::new(ui::pressed(cx, move |p, w, cx| {
                    p.tax.sold_list.row = Some(ix);
                    w.focus(&p.tax.sold_list.handle, cx);
                    cx.notify()
                })));
            list.push(row);
        }
        for (term, total) in term_totals(first) {
            let without = total["without_gain"].as_i64().unwrap_or(0);
            let title = div()
                .flex()
                .gap_2()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(term)
                .when(without > 0, |d| {
                    d.child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::NORMAL)
                            .text_color(muted)
                            .child(v::plural(
                                without,
                                "lot without a gain",
                                "lots without a gain",
                            )),
                    )
                });
            list.push(
                Row::total(format!("sold-total-{term}"), format!("{term} totals"))
                    .cell(title)
                    .cell(div())
                    .when(account_column, |r| r.cell(div()))
                    .when(!narrow, |r| {
                        r.cell(div())
                            .cell(money_cell(total["proceeds"].as_str(), unit, cx))
                            .cell(money_cell(total["cost_basis"].as_str(), unit, cx))
                    })
                    .cell(gain(total["realized_gain"].as_str(), unit, cx))
                    .cell(div())
                    .when(wash && wide, |r| {
                        r.cell(money_cell(total["wash_sale_adjustment"].as_str(), unit, cx))
                    })
                    .when(wide, |r| r.cell(div())),
            );
        }
        let n = sales.len();
        let focused = self.tax.sold_list.shown(n, window);
        let here = self.tax.sold_list.handle.is_focused(window);
        let table = Table::new("tax-sold", "Sold", columns)
            .rows(list)
            .focused(focused)
            .track_focus(&self.tax.sold_list.handle)
            .end_width(rems(2.5))
            .render(window, cx)
            .rounded_md()
            .border_2()
            .border_color(ui::focus_border(here, cx));
        list_keys(table, n, cx, |p| &mut p.tax.sold_list)
            .on_action(cx.listener(|p, _: &OpenItem, w, cx| p.open_sold(w, cx)))
            .on_action(cx.listener(|p, _: &OpenMenu, w, cx| p.open_sold(w, cx)))
    }
}

/// j/k, the arrows, Page Up and Down, Home and End on a table of `n` rows.
pub(super) fn list_keys(
    table: gpui::Stateful<Div>,
    n: usize,
    cx: &Context<InvestmentsPage>,
    list: fn(&mut InvestmentsPage) -> &mut ListFocus,
) -> gpui::Stateful<Div> {
    let mv = move |by: isize, end: Option<u8>| {
        move |p: &mut InvestmentsPage, cx: &mut Context<InvestmentsPage>| {
            list(p).step(by, end, n);
            cx.notify()
        }
    };
    let (next, prev, down, up, first, last) = (
        mv(1, None),
        mv(-1, None),
        mv(10, None),
        mv(-10, None),
        mv(0, Some(0)),
        mv(0, Some(1)),
    );
    table
        .on_action(cx.listener(move |p, _: &SelectNext, _, cx| next(p, cx)))
        .on_action(cx.listener(move |p, _: &SelectPrev, _, cx| prev(p, cx)))
        .on_action(cx.listener(move |p, _: &SelectPageDown, _, cx| down(p, cx)))
        .on_action(cx.listener(move |p, _: &SelectPageUp, _, cx| up(p, cx)))
        .on_action(cx.listener(move |p, _: &SelectFirst, _, cx| first(p, cx)))
        .on_action(cx.listener(move |p, _: &SelectLast, _, cx| last(p, cx)))
}

/// A sale's or a lot's anchor: one identifier, never a figure.
pub(super) fn tax_anchor(row: &Value, year: Option<u64>) -> Option<Anchor> {
    use crate::agent::api::ApiAnchor;
    let mut fields = serde_json::Map::new();
    let ticker = row["symbol"].as_str()?;
    let anchor = |sale: bool, fields| {
        let label = format!("{} · {ticker}", if sale { "Sale" } else { "Lot" });
        let name = Some(label.clone());
        let api = if sale {
            ApiAnchor::Sale {
                label: name,
                fields,
            }
        } else {
            ApiAnchor::Lot {
                label: name,
                fields,
            }
        };
        Anchor { label, api }
    };
    for key in ["disposition_id", "event_id"] {
        if let Some(id) = row[key].as_str() {
            fields.insert(key.into(), json!(id));
            if let Some(year) = year {
                fields.insert("year".into(), json!(year));
            }
            return Some(anchor(true, fields));
        }
    }
    fields.insert("symbol".into(), json!(ticker));
    fields.insert("account_id".into(), json!(row["account_id"].as_str()?));
    fields.insert("lot_id".into(), json!(row["lot_id"].as_str()?));
    Some(anchor(false, fields))
}

// ---------------------------------------------------------------------------------------------
// The hub: what the frame and the page's plumbing call for the analysis tabs
// ---------------------------------------------------------------------------------------------

impl InvestmentsPage {
    /// The body of Tax, Performance or Allocation, built before the frame's `Actions` (the
    /// tables need the window); `None` on the other tabs.
    pub(super) fn analysis_body(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.state.read(cx).api.as_ref()?;
        let body = match self.view.tab {
            Tab::Tax | Tab::Sales | Tab::Unsold | Tab::Losses => self.tax_body(window, cx),
            Tab::Performance => self.perf_body(window, cx),
            Tab::Allocation | Tab::History => self.alloc_body(window, cx),
            _ => return None,
        };
        // Measure the body as drawn; a width that crosses a table's line draws again.
        let cell = self.tax.width.clone();
        let page = cx.entity().downgrade();
        let measure = gpui::canvas(
            move |bounds, window, cx| {
                let rems = bounds.size.width / window.rem_size();
                let was = cell.replace(rems);
                let crossed = |line: f32| (was >= line) != (rems >= line);
                if crossed(WIDE) || crossed(ROOMY) || crossed(NARROW) || was == 0. {
                    let page = page.clone();
                    cx.defer(move |cx| {
                        page.update(cx, |_, cx| cx.notify()).ok();
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        Some(
            div()
                .relative()
                .flex_shrink_0()
                .child(measure)
                .child(body)
                .into_any_element(),
        )
    }

    /// The body's width in rems: last frame's, or the window's less the sidebar at first.
    pub(super) fn body_rems(&self, window: &Window) -> f32 {
        match self.tax.width.get() {
            w if w > 0. => w,
            _ => window.viewport_size().width / window.rem_size() - 22.,
        }
    }

    /// The open sheet: What if I sell, Classify or the target mix.
    pub(super) fn analysis_sheet(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.sell.is_some() {
            return Some(self.sell_sheet(window, cx));
        }
        self.alloc_sheet(window, cx)
    }

    /// The reads beside the tab's own (`load`).
    pub(super) fn analysis_load(&mut self, cx: &mut Context<Self>) {
        self.tax_load(cx);
        self.alloc_load(cx);
        self.perf_load(cx);
    }

    /// A live answer for one of the analysis reads; `false` when it is not theirs.
    pub(super) fn analysis_answer(
        &mut self,
        id: &str,
        body: &Value,
        cx: &mut Context<Self>,
    ) -> bool {
        self.tax_answer(id, body)
            || self.alloc_answer(id, body, cx)
            || self.sell_answer(id, body, cx)
    }

    /// A form the analysis tabs open in their own sheet; `true` when it was theirs.
    pub(super) fn analysis_form(
        &mut self,
        form: &Form,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match form {
            Form::Estimate(position) => self.open_sell(Some(position.clone()), window, cx),
            Form::Classify(symbol) => self.open_classify(symbol.clone(), window, cx),
            Form::Target => self.open_target(window, cx),
            _ => return false,
        }
        true
    }

    /// The focused row's anchor on an analysis tab (§6: the focused item replaces pick mode).
    pub(super) fn analysis_anchor(&self, window: &Window) -> Option<Anchor> {
        self.tax_anchor_focused(window)
            .or_else(|| self.alloc_anchor_focused(window))
    }
}

#[cfg(test)]
mod page_tests {
    use super::*;
    use crate::config::Config;

    /// Not sold yet's lines and a row's menu, on a page given synthetic answers: an open
    /// holding shows its lots and its shares outside every lot under it; a holding without
    /// lots offers Import lots… and no What if I sell….
    #[gpui::test]
    fn not_sold_lines_and_menus(cx: &mut gpui::TestAppContext) {
        let state = cx.update(|cx| {
            gpui_component::init(cx);
            crate::appearance::init(false, false, cx);
            live::init(cx);
            cx.new(|_| {
                AppState::new(Config {
                    synthetic: true,
                    memory_secrets: true,
                    ..Config::default()
                })
            })
        });
        let (page, vcx) = cx.add_window_view(move |w, cx| {
            InvestmentsPage::new(state.clone(), Route::Investments, w, cx)
        });
        page.update(vcx, |p, _| {
            p.view.tab = Tab::Tax;
            p.data = Some(json!({"year": 2026}));
            p.tax.unsold = json!({"holdings": [
                {"symbol":"EXCO","name":"Example Corp","account_id":"stock","account_name":"Stock Plan",
                 "position_id":"pos-1","lot_count":2,"over_count":"0","quantity":"30","not_in_lot":"0"},
                {"symbol":"EXTM","account_id":"brk","account_name":"Example Brokerage",
                 "position_id":"pos-2","lot_count":0,"over_count":"0","quantity":"40","not_in_lot":"40"}
            ], "totals": {}});
            p.tax.open.insert("pos-1".into());
            p.tax.lots.insert(
                "pos-1".into(),
                Ok(json!({"lots":[{"id":"lot-a","acquired_on":"2025-06-15","remaining":"21","term":"long"}],
                          "summary":{"unallocated_quantity":"9.0000"},"unallocated_value":"560.16"})),
            );
            let lines = p.unsold_lines();
            let kinds: Vec<&str> = lines
                .iter()
                .map(|l| match l {
                    Unsold::Holding(_) => "holding",
                    Unsold::Lot(..) => "lot",
                    Unsold::NotInLot(..) => "not-in-lot",
                    _ => "other",
                })
                .collect();
            assert_eq!(kinds, ["holding", "lot", "not-in-lot", "holding"]);
            let names = |items: Vec<Item<TaxAction>>| {
                items.iter().map(|i| i.label.to_string()).collect::<Vec<_>>()
            };
            assert_eq!(
                names(p.tax_menu_items("Ledger Helper", Some(&lines[0]), None)),
                ["Ask Ledger Helper about this", "Open EXCO", "What if I sell…", "Import lots…"]
            );
            assert_eq!(
                names(p.tax_menu_items("Ledger Helper", Some(&lines[3]), None)),
                ["Ask Ledger Helper about this", "Open EXTM", "Import lots…"]
            );
            // The holding's anchor names the row, never a figure; a lot's names the lot.
            let holding = serde_json::to_value(p.unsold_anchor(&lines[0]).unwrap().api).unwrap();
            assert_eq!(holding["kind"], "tax_summary");
            assert_eq!(holding["part"], "unsold_holding");
            assert_eq!(holding["symbol"], "EXCO");
            assert_eq!(holding["year"], 2026);
            let lot = serde_json::to_value(p.unsold_anchor(&lines[1]).unwrap().api).unwrap();
            assert_eq!(lot["kind"], "lot");
            assert_eq!(lot["lot_id"], "lot-a");
        });
    }
}

#[cfg(test)]
mod words_tests {
    use super::*;

    #[test]
    fn the_tiles_say_what_the_web_says() {
        let d = json!({"year": 2026,
            "sold": {"gain":"0.00","short_term_gain":"0.00","long_term_gain":"0.00","unknown_term_gain":"0.00","sales":0,"without_gain":0,"without_term":2},
            "not_sold": {"gain":"1268.40","short_term_gain":"353.64","long_term_gain":"914.76","lots":7},
            "income": {"total":"12.50","dividends":"12.00","interest":"0.50","uncategorized_rows":1},
            "losses": {"gain":"0.00","lots":0}});
        let tiles = tax_tiles(&d, "USD");
        assert_eq!(tiles[0].0, "Sold in 2026");
        assert_eq!(
            tiles[0].3,
            "short-term $0.00 · long-term $0.00 · 2 lots with no term"
        );
        assert_eq!(tiles[1].1, "+$1,268.40");
        assert_eq!(tiles[1].3, "short-term +$353.64 · long-term +$914.76");
        assert_eq!(
            tiles[2].3,
            "dividends $12.00 · interest $0.50 · 1 uncategorized row not counted"
        );
        assert_eq!(tiles[3].3, "no lot is worth less than cost");
    }

    #[test]
    fn left_out_and_excluded_lines_name_accounts() {
        let d = json!({"left_out":[{"name":"Example IRA","tax_treatment":"tax_deferred","account_id":"i"}]});
        assert_eq!(
            left_out(&d).unwrap(),
            "Left out: Example IRA (tax-deferred)"
        );
        let u = json!({"accounts":[{"account_id":"b","name":"Example Brokerage"}],
            "excluded":{"not_in_lot":[{"account_id":"b","symbol":"EXTM","quantity":"40.0000000000"}],
            "over_count":[],"no_cost_lots":1,"no_price_lots":0,"without_lots":2}});
        assert_eq!(
            excluded_line(&u).unwrap(),
            "Not in the totals: 40 EXTM shares not in a lot (Example Brokerage) · 1 lot with no cost"
        );
    }

    #[test]
    fn lots_cells_and_days_until_long_term() {
        assert_eq!(
            lots_words(&json!({"lot_count":0,"over_count":"0"}))
                .1
                .unwrap(),
            "No lots"
        );
        assert_eq!(
            lots_words(&json!({"lot_count":7,"over_count":"0"}))
                .1
                .unwrap(),
            "7 lots"
        );
        assert_eq!(
            lots_words(&json!({"lot_count":2,"over_count":"1"}))
                .1
                .unwrap(),
            "not counted"
        );
        assert_eq!(days_between("2026-12-24", "2027-03-16"), Some(82));
        assert_eq!(
            term_words("short", Some("2027-03-16")),
            "long-term from Mar 16, 2027"
        );
        assert_eq!(term_words("long", None), "Long");
    }
}
