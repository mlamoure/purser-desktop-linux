//! What a chart says, without drawing it: the steps the keyboard moves through, the hover card
//! for each step (one layout for every chart), the one-line summary assistive technology reads,
//! the tiles above the plot and the notes under it.
//!
//! Every figure here is a field of the read, formatted by [`super::words`]: this module never
//! adds, subtracts, compares two amounts or picks an extreme (CLAUDE.md: the app computes no
//! chart figure). `app/tests/charts.rs` checks that every amount and percent it produces is one
//! the read sent.

use super::read::{
    BalanceChart, BudgetChart, BudgetState, Day, MarkerKind, Money, NetWorthChart, SpendingChart,
};
use super::words;

/// A chart read, any of the four.
#[derive(Clone, Debug)]
pub enum Chart {
    Balance(BalanceChart),
    NetWorth(NetWorthChart),
    Spending(SpendingChart),
    Budget(BudgetChart),
}

/// Which series colour a card row's swatch takes (the view maps it to a theme token).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Swatch {
    /// History, and every bar's actual: the accent.
    History,
    /// The forecast: the accent, drawn dashed.
    Forecast,
    /// The estimate range: the accent, shaded.
    Band,
    /// A budget: the border colour.
    Budget,
    /// A reference line (minimum balance, credit limit) and the even-pace tick: the warning
    /// colour.
    Reference,
    /// A brokerage account's "Starting value plus money added" (#1344): the secondary text
    /// colour, dashed.
    PutIn,
}

/// The dashed line of an investment value chart, as the web names it (decision 325), and
/// what its legend key says on hover and focus (purser#1490).
pub const PUT_IN_LABEL: &str = "Starting value plus money added";
pub const PUT_IN_HINT: &str = "The value with the market taken out: the gap above it is your gain.";

/// How a value reads: plain, or in the money-in, negative or warning colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Positive,
    Negative,
    Warning,
}

impl Tone {
    /// Negative values red (DESIGN.md §9); a positive value stays plain unless asked.
    pub fn of(m: &Money) -> Tone {
        if m.is_negative() {
            Tone::Negative
        } else {
            Tone::Plain
        }
    }

    /// A change: green up, red down.
    pub fn of_change(m: &Money) -> Tone {
        if m.is_negative() {
            Tone::Negative
        } else if m.display() == "$0.00" {
            Tone::Plain
        } else {
            Tone::Positive
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardRow {
    pub swatch: Option<Swatch>,
    pub label: String,
    pub value: String,
    pub tone: Tone,
    /// A second line under the label (a scheduled transaction's description when it differs
    /// from its payee, #36).
    pub detail: Option<String>,
}

/// The hover card: the same layout on every chart, for the pointer and the keyboard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub title: String,
    pub rows: Vec<CardRow>,
    /// A last line in the card's own words, not part of what it says aloud: the Balance chart's
    /// "Click to see it in the register" (purser#1490; the chart's name says it once).
    pub foot: Option<String>,
}

impl Card {
    /// The card as one line for a screen reader ("Dec 18, 2026, forecast, Balance $1,819.16").
    pub fn spoken(&self) -> String {
        let mut parts = vec![self.title.clone()];
        for r in &self.rows {
            let value = speak(&r.value);
            let label = match &r.detail {
                Some(d) => format!("{}, {d}", r.label),
                None => r.label.clone(),
            };
            parts.push(if value.is_empty() {
                label
            } else {
                format!("{label} {value}")
            });
        }
        parts.join(", ")
    }
}

/// `-$45.10` reads as "minus $45.10" (the register reads amounts the same way).
fn speak(s: &str) -> String {
    s.replace("-$", "minus $").replace("+$", "plus $")
}

/// A figure in the band above the plot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tile {
    pub label: String,
    pub value: String,
    pub tone: Tone,
    /// A second, smaller line: a change from the period before, a share.
    pub detail: Option<(String, Tone)>,
}

/// What Enter (or a click) opens on a step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Opened {
    /// A day: on the Balance chart, the register filters to it.
    Day(Day),
    /// A category bar (its path).
    Category(String),
    /// Spending's "Everything else" bar.
    EverythingElse,
}

fn row(
    swatch: Option<Swatch>,
    label: impl Into<String>,
    value: impl Into<String>,
    tone: Tone,
) -> CardRow {
    CardRow {
        swatch,
        label: label.into(),
        value: value.into(),
        tone,
        detail: None,
    }
}

/// The most forecast events a card lists before "and N more".
pub const CARD_EVENTS: usize = 4;

impl Chart {
    /// The stable name of the chart (events, element ids).
    pub fn kind(&self) -> &'static str {
        match self {
            Chart::Balance(_) => "balance",
            Chart::NetWorth(_) => "net-worth",
            Chart::Spending(_) => "spending",
            Chart::Budget(_) => "budget",
        }
    }

    /// The server's ledger day, on the reads that carry it.
    pub fn today(&self) -> Option<&Day> {
        match self {
            Chart::Balance(b) => Some(&b.today),
            Chart::NetWorth(n) => Some(&n.today),
            _ => None,
        }
    }

    pub fn title(&self) -> &'static str {
        match self {
            Chart::Balance(b) if b.owed => "Amount owed",
            Chart::Balance(_) => "Balance",
            Chart::NetWorth(_) => "Net worth",
            Chart::Spending(_) => "Spending by category",
            Chart::Budget(_) => "Budget against actual",
        }
    }

    /// How many items the chart draws (points, or bars).
    fn item_count(&self) -> usize {
        match self {
            Chart::Balance(b) => b.points.len(),
            Chart::NetWorth(n) => n.points.len(),
            Chart::Spending(s) => s.bars.len() + usize::from(s.everything_else.is_some()),
            Chart::Budget(b) => b.groups.iter().map(|g| g.bars.len()).sum(),
        }
    }

    /// The items the keyboard steps through, in order. On the Balance chart Today is two
    /// points (today's balance, then the forecast's day 0 after what is due today); the step,
    /// like the pointer, takes the later.
    pub fn steps(&self) -> Vec<usize> {
        match self {
            Chart::Balance(b) => (0..b.points.len())
                .filter(|&i| {
                    b.points
                        .get(i + 1)
                        .is_none_or(|n| n.date != b.points[i].date)
                })
                .collect(),
            _ => (0..self.item_count()).collect(),
        }
    }

    /// Where the focus starts: today on a dated chart (the last history point, or the
    /// forecast's day 0), the first bar otherwise.
    pub fn initial_item(&self) -> Option<usize> {
        let steps = self.steps();
        match self {
            Chart::Balance(b) => {
                let today = b
                    .points
                    .iter()
                    .rposition(|p| p.date == b.today)
                    .or_else(|| steps.last().copied());
                today.filter(|i| steps.contains(i))
            }
            Chart::NetWorth(_) => steps.last().copied(),
            _ => steps.first().copied(),
        }
    }

    /// What opening `item` opens.
    pub fn opened(&self, item: usize) -> Option<Opened> {
        match self {
            Chart::Balance(b) => b.points.get(item).map(|p| Opened::Day(p.date.clone())),
            Chart::NetWorth(n) => n.points.get(item).map(|p| Opened::Day(p.date.clone())),
            Chart::Spending(s) => match s.bars.get(item) {
                Some(bar) => Some(Opened::Category(bar.key.clone())),
                None => s.everything_else.as_ref().map(|_| Opened::EverythingElse),
            },
            Chart::Budget(b) => b
                .groups
                .iter()
                .flat_map(|g| &g.bars)
                .nth(item)
                .map(|bar| Opened::Category(bar.category.clone())),
        }
    }

    /// Whether the chart marks scheduled days (#36): a Balance chart showing its forecast. Such
    /// a chart rings them, rows them under the axis, snaps the pointer to them, jumps between
    /// them with `[` and `]`, and pins a day's card. Every other chart behaves as before.
    pub fn marks_scheduled(&self) -> bool {
        matches!(self, Chart::Balance(b) if b.forecast.is_some())
    }

    /// The scheduled days, in order (empty on a chart that marks none).
    pub fn scheduled_days(&self) -> Vec<usize> {
        match self {
            Chart::Balance(b) => scheduled_days(b),
            _ => Vec::new(),
        }
    }

    /// Whether `item`'s card says more than the day's balance, so a click or Enter keeps it
    /// open (#36): a day with scheduled transactions, or the extreme the chart labels. As on the
    /// web, only a chart that marks scheduled days pins.
    pub fn pins(&self, item: usize) -> bool {
        let Chart::Balance(b) = self else {
            return false;
        };
        if !self.marks_scheduled() {
            return false;
        }
        let events = b
            .points
            .get(item)
            .and_then(|p| p.events.as_ref())
            .is_some_and(|e| !e.is_empty());
        events || b.extreme().and_then(|m| m.index) == Some(item)
    }

    /// The one-line summary a screen reader hears for the whole chart (DESIGN.md §9).
    pub fn summary(&self) -> String {
        match self {
            Chart::Balance(b) => balance_summary(b),
            Chart::NetWorth(n) => {
                let mut s = format!(
                    "Net worth, {}, {} today",
                    words::history_phrase(&n.range).to_lowercase(),
                    n.tiles.net_worth.display()
                );
                s.push_str(&format!(", change {}", words::signed(&n.tiles.change)));
                if let Some(p) = &n.tiles.change_pct {
                    s.push_str(&format!(" ({})", words::percent(p)));
                }
                s
            }
            Chart::Spending(sp) => {
                let mut s = format!(
                    "Spending by category, {} to {}, {} in total",
                    words::day(&sp.start),
                    words::day(&sp.end),
                    sp.total.display()
                );
                // The server sends the bars largest first.
                if let Some(first) = sp.bars.first() {
                    s.push_str(&format!(
                        ", most on {} at {}",
                        first.name,
                        first.total.display()
                    ));
                    if let Some(share) = words::share(first.share_pct, &first.total) {
                        s.push_str(&format!(" ({share})"));
                    }
                }
                s
            }
            Chart::Budget(b) => {
                let period = b.period.clone().unwrap_or_else(|| {
                    format!("{} to {}", words::day(&b.start), words::day(&b.end))
                });
                format!(
                    "Budget against actual, {period}, {} spending {}, {} over budget, {} projected over",
                    b.counts.bars,
                    if b.counts.bars == 1 { "line" } else { "lines" },
                    b.counts.over,
                    b.counts.projected_over
                )
            }
        }
    }

    /// The hover card for `item` (a point or a bar).
    pub fn card(&self, item: usize) -> Option<Card> {
        match self {
            Chart::Balance(b) => balance_card(b, item),
            Chart::NetWorth(n) => {
                let p = n.points.get(item)?;
                let mut title = words::day(&p.date);
                if p.date == n.today {
                    title.push_str(" (today)");
                }
                Some(Card {
                    foot: None,
                    title,
                    rows: vec![row(
                        Some(Swatch::History),
                        "Net worth",
                        p.value.display(),
                        Tone::of(&p.value),
                    )],
                })
            }
            Chart::Spending(s) => spending_card(s, item),
            Chart::Budget(b) => {
                let bar = b.groups.iter().flat_map(|g| &g.bars).nth(item)?;
                let mut rows = vec![
                    row(
                        Some(Swatch::History),
                        "Actual",
                        bar.actual.display(),
                        Tone::Plain,
                    ),
                    row(
                        Some(Swatch::Budget),
                        "Budget",
                        bar.budget.display(),
                        Tone::Plain,
                    ),
                    row(
                        None,
                        "Variance",
                        words::signed(&bar.variance),
                        Tone::of(&bar.variance),
                    ),
                ];
                if let Some(s) = &bar.scheduled_remaining {
                    rows.push(row(
                        None,
                        "Scheduled still to come",
                        s.display(),
                        Tone::Plain,
                    ));
                }
                if let Some(e) = &bar.expected_to_date {
                    rows.push(row(
                        Some(Swatch::Reference),
                        "Even pace to date",
                        e.display(),
                        Tone::Plain,
                    ));
                }
                let (state, tone) = match bar.state {
                    BudgetState::OnTrack => ("On track", Tone::Positive),
                    BudgetState::Over => ("Over budget", Tone::Negative),
                    BudgetState::ProjectedOver => ("Projected over budget", Tone::Warning),
                    BudgetState::AbovePlan => ("Above plan", Tone::Positive),
                    BudgetState::Other => ("", Tone::Plain),
                };
                if !state.is_empty() {
                    rows.push(row(None, state, "", tone));
                }
                Some(Card {
                    title: bar.name.clone(),
                    rows,
                    foot: None,
                })
            }
        }
    }

    /// The figures in the band above the plot.
    pub fn tiles(&self) -> Vec<Tile> {
        match self {
            Chart::Balance(b) => balance_tiles(b),
            Chart::NetWorth(n) => {
                let t = &n.tiles;
                let mut change = words::signed(&t.change);
                if let Some(p) = &t.change_pct {
                    change.push_str(&format!(" ({})", words::percent(p)));
                }
                vec![
                    Tile {
                        detail: None,
                        label: "Net worth".into(),
                        value: t.net_worth.display(),
                        tone: Tone::of(&t.net_worth),
                    },
                    Tile {
                        detail: None,
                        label: "Assets".into(),
                        value: t.assets.display(),
                        tone: Tone::Plain,
                    },
                    Tile {
                        detail: None,
                        label: "Liabilities".into(),
                        value: t.liabilities.display(),
                        tone: Tone::of(&t.liabilities),
                    },
                    Tile {
                        detail: None,
                        label: words::history_phrase(&n.range),
                        value: change,
                        tone: Tone::of_change(&t.change),
                    },
                ]
            }
            Chart::Spending(s) => {
                let t = &s.tiles;
                let prev = t.previous.as_ref();
                // A change from the period before; more spending is not good news.
                let change = |c: Option<&Money>, more_is_good: bool| {
                    c.map(|c| {
                        let tone = Tone::of_change(c);
                        (
                            format!("{} from the period before", words::signed(c)),
                            if more_is_good { tone } else { tone.invert() },
                        )
                    })
                };
                let mut left_detail = change(prev.map(|p| &p.left_over_change), true);
                if let Some(p) = t.left_over_pct {
                    let share = format!("{p}% of income");
                    left_detail = Some(match left_detail {
                        Some((words, tone)) => (format!("{share}, {words}"), tone),
                        None => (share, Tone::Plain),
                    });
                }
                vec![
                    Tile {
                        detail: change(prev.map(|p| &p.spending_change), false),
                        label: "Spending".into(),
                        value: t.spending.display(),
                        tone: Tone::Plain,
                    },
                    Tile {
                        detail: change(prev.map(|p| &p.income_change), true),
                        label: "Income".into(),
                        value: t.income.display(),
                        tone: Tone::Plain,
                    },
                    Tile {
                        detail: left_detail,
                        label: "Left over".into(),
                        value: t.left_over.display(),
                        tone: Tone::of(&t.left_over),
                    },
                ]
            }
            Chart::Budget(b) => vec![
                Tile {
                    detail: None,
                    label: "Over budget".into(),
                    value: b.counts.over.to_string(),
                    tone: if b.counts.over > 0 {
                        Tone::Negative
                    } else {
                        Tone::Plain
                    },
                },
                Tile {
                    detail: None,
                    label: "Projected over".into(),
                    value: b.counts.projected_over.to_string(),
                    tone: if b.counts.projected_over > 0 {
                        Tone::Warning
                    } else {
                        Tone::Plain
                    },
                },
            ],
        }
    }

    /// The sentences under the plot: the Balance chart's alerts (decision 334).
    pub fn notes(&self) -> Vec<String> {
        let Chart::Balance(b) = self else {
            return Vec::new();
        };
        b.alerts
            .iter()
            .filter_map(|a| words::alert(a, b.credit_limit.as_ref()))
            .collect()
    }

    /// The Balance chart's worst case as its own warning line, and the condition its tooltip
    /// gives (purser#1490): "Could dip to $X on <date>".
    pub fn could_dip(&self) -> Option<(String, &'static str)> {
        let Chart::Balance(b) = self else {
            return None;
        };
        let dip = b.footnote.as_ref()?.could_dip.as_ref()?;
        Some((
            format!(
                "Could dip to {} on {}",
                dip.value.display(),
                words::day(&dip.date)
            ),
            "If estimated amounts come in at the edge of their range.",
        ))
    }

    /// The Balance chart's legend (purser#1490, decision 416): only what the plot draws, each
    /// key explaining itself. Shown with the forecast (the read's footnote).
    pub fn legend(&self) -> Vec<LegendKey> {
        let b = match self {
            Chart::Balance(b) => b,
            Chart::Budget(b) => return budget_legend(b),
            _ => return Vec::new(),
        };
        // A brokerage account names its two lines, with or without the forecast (#1344).
        let mut keys = if b.has_put_in() {
            vec![
                LegendKey {
                    id: "balance",
                    swatch: LegendSwatch::Line(Swatch::History),
                    label: "Value".into(),
                    hint: String::new(),
                },
                LegendKey {
                    id: "put-in",
                    swatch: LegendSwatch::Line(Swatch::PutIn),
                    label: PUT_IN_LABEL.into(),
                    hint: PUT_IN_HINT.into(),
                },
            ]
        } else {
            Vec::new()
        };
        let Some(f) = &b.footnote else {
            return keys;
        };
        if keys.is_empty() {
            keys.push(LegendKey {
                id: "balance",
                swatch: LegendSwatch::Line(Swatch::History),
                label: if b.owed { "Amount owed" } else { "Balance" }.into(),
                hint: if b.owed {
                    "What is owed at the end of each day."
                } else {
                    "The balance at the end of each day."
                }
                .into(),
            });
        }
        if f.flat {
            keys.push(LegendKey {
                id: "forecast",
                swatch: LegendSwatch::Line(Swatch::Forecast),
                label: "No scheduled transactions".into(),
                hint: "Nothing is scheduled on this account, so the forecast stays flat.".into(),
            });
        } else {
            let n = f.scheduled_count;
            keys.push(LegendKey {
                id: "forecast",
                swatch: LegendSwatch::Line(Swatch::Forecast),
                label: format!("Forecast · {n} scheduled"),
                hint: format!(
                    "What your {n} scheduled {} to the {}.",
                    if n == 1 {
                        "transaction does"
                    } else {
                        "transactions do"
                    },
                    if b.owed { "amount owed" } else { "balance" }
                ),
            });
        }
        if f.banded {
            keys.push(LegendKey {
                id: "band",
                swatch: LegendSwatch::Line(Swatch::Band),
                label: "Estimate range".into(),
                hint: "Bills with estimated amounts could land anywhere in the band.".into(),
            });
        }
        keys
    }
}

impl Chart {
    /// Why the chart has nothing to draw, in the web's sentence for that chart; `None` when
    /// it has something. A line needs two days; a bar chart one bar.
    pub fn empty(&self) -> Option<&'static str> {
        match self {
            Chart::Balance(b) if b.points.len() < 2 => Some("No balance history yet."),
            Chart::NetWorth(n) if n.points.len() < 2 => Some(if n.history_start.is_none() {
                "No transactions yet: net worth history starts with the first one."
            } else {
                "Not enough history yet to draw a trend."
            }),
            Chart::Spending(s) if s.bars.is_empty() && s.everything_else.is_none() => {
                Some("No spending in this period.")
            }
            Chart::Budget(b) if b.groups.iter().all(|g| g.bars.is_empty()) => {
                Some("No lines for this period yet.")
            }
            _ => None,
        }
    }

    /// A brokerage account's gain, labelled at the plot's right edge between the value and the
    /// "Starting value plus money added" line, as the web's: "+$3,629 gain" in whole units,
    /// green up and red down. Only while no forecast follows the history (#1344).
    pub fn gain_label(&self) -> Option<(String, Tone)> {
        let Chart::Balance(b) = self else {
            return None;
        };
        if !b.has_put_in() || b.points.iter().any(|p| p.forecast) {
            return None;
        }
        let gain = b.tiles.gain.as_ref()?;
        Some((
            format!("{} gain", words::whole_signed(gain, &b.currency)),
            Tone::of_change(gain),
        ))
    }
}

/// The Balance chart's day card ends with what selecting a day does (purser#1490).
pub const PICK_HINT: &str = "Click to see it in the register";

/// How a legend key is drawn: a short line (dashed for the forecast, a shaded box for the
/// band) in the series' swatch, or a budget bar's part or mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LegendSwatch {
    Line(Swatch),
    /// A budget bar's part, as a small filled box.
    Part(BarPart),
    /// A budget bar's mark: the even pace (dashed, warning) or where the budget ends.
    Tick(BarTick),
}

/// The parts of a budget bar (the web's `BudgetChart`): the budget's track, the actual, what
/// is scheduled still to come, and the actual of a line over its budget or projected over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarPart {
    Track,
    Actual,
    Scheduled,
    Over,
    Projected,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarTick {
    Pace,
    End,
}

/// A budget line's figures as its bar says them: "$106 of $75", in whole units (the web's).
pub fn budget_amounts(bar: &super::read::BudgetBar) -> String {
    format!(
        "{} of {}",
        words::whole(&bar.actual, "USD"),
        words::whole(&bar.budget, "USD")
    )
}

/// Whether a budget line is spending over its budget (drawn in the negative colour) or
/// projected over it (its scheduled part in the warning colour), as the web's bars.
pub fn budget_over(bar: &super::read::BudgetBar) -> (bool, bool) {
    let expense = bar.kind == "expense";
    (
        expense && bar.state == BudgetState::Over,
        expense && bar.state == BudgetState::ProjectedOver,
    )
}

/// The shapes of a budget chart's bars, in order, on their one scale.
pub fn budget_shapes(b: &BudgetChart) -> Vec<super::geometry::BudgetShape> {
    use super::geometry::BudgetShape;
    let bars: Vec<_> = b.groups.iter().flat_map(|g| &g.bars).collect();
    let figures: Vec<_> = bars
        .iter()
        .map(|bar| {
            (
                bar.budget.decimal(),
                bar.actual.decimal(),
                bar.scheduled_remaining.as_ref().map(Money::decimal),
                bar.expected_to_date.as_ref().map(Money::decimal),
            )
        })
        .collect();
    let scale = BudgetShape::scale(figures.iter().map(|(b, a, s, _)| (b, a, s.as_ref())));
    figures
        .iter()
        .map(|(b, a, s, p)| BudgetShape::of(b, a, s.as_ref(), p.as_ref(), scale))
        .collect()
}

/// The budget chart's legend, in the web's words and order: only what the bars draw (the
/// read's `legend` facts, and the counts).
fn budget_legend(b: &BudgetChart) -> Vec<LegendKey> {
    let key = |id, swatch, label: &str| LegendKey {
        id,
        swatch,
        label: label.into(),
        hint: String::new(),
    };
    let mut keys = vec![
        key("budget", LegendSwatch::Part(BarPart::Track), "Budget"),
        key("actual", LegendSwatch::Part(BarPart::Actual), "Actual"),
    ];
    if b.legend.scheduled {
        keys.push(key(
            "scheduled",
            LegendSwatch::Part(BarPart::Scheduled),
            "Scheduled to come",
        ));
    }
    if b.legend.paced {
        keys.push(key(
            "pace",
            LegendSwatch::Tick(BarTick::Pace),
            "Where spending would be at an even pace",
        ));
    }
    keys.push(key(
        "over",
        LegendSwatch::Part(BarPart::Over),
        "Over budget",
    ));
    if b.counts.projected_over > 0 {
        keys.push(key(
            "projected",
            LegendSwatch::Part(BarPart::Projected),
            "Projected over: scheduled bills would take it past the budget",
        ));
    }
    if budget_shapes(b).iter().any(|s| s.beyond()) {
        keys.push(key(
            "end",
            LegendSwatch::Tick(BarTick::End),
            "Where the budget ends, on a bar that runs past it",
        ));
    }
    keys
}

/// One legend key: its words, and the tooltip it explains itself with (hover and keyboard
/// focus, L57); a key with an empty hint is a plain label, as the web's "Value".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LegendKey {
    /// Stable for element ids and the report: balance, put-in, forecast, band, matches.
    pub id: &'static str,
    pub swatch: LegendSwatch,
    pub label: String,
    pub hint: String,
}

fn balance_summary(b: &BalanceChart) -> String {
    let mut parts = vec![Chart::Balance(b.clone()).title().to_string()];
    if let Some(h) = &b.history {
        let mut s = words::history_phrase(h).to_lowercase();
        if let Some(c) = &b.tiles.change {
            s.push_str(&format!(" {}", words::signed(c)));
            if let Some(p) = &b.tiles.change_pct {
                s.push_str(&format!(" ({})", words::percent(p)));
            }
        }
        parts.push(s);
    }
    if let Some(days) = b.forecast {
        parts.push(format!(
            "forecast {}",
            words::forecast_phrase(days).to_lowercase()
        ));
    }
    if let Some(l) = &b.tiles.lowest {
        parts.push(format!(
            "{} {} on {}{}",
            words::extreme(b.owed).to_lowercase(),
            l.value.display(),
            words::day(&l.date),
            if l.forecast { ", forecast" } else { "" }
        ));
    }
    let mut s = parts.join(", ");
    s.push('.');
    for a in &b.alerts {
        if let Some(words) = words::alert(a, b.credit_limit.as_ref()) {
            s.push(' ');
            s.push_str(&words);
        }
    }
    // Opening a day filters the register to it (the account page draws this chart, #1490).
    s.push_str(" Select a day to see it in the register.");
    if !scheduled_days(b).is_empty() {
        s.push_str(
            " Press [ and ] to jump between scheduled days, Enter to keep a day's card open.",
        );
    }
    s
}

/// The forecast days that carry scheduled transactions, in order (the read's `scheduled`
/// markers): none without a forecast, where the chart marks no scheduled days.
fn scheduled_days(b: &BalanceChart) -> Vec<usize> {
    if b.forecast.is_none() {
        return Vec::new();
    }
    let mut days: Vec<usize> = b
        .markers
        .iter()
        .filter(|m| m.kind == MarkerKind::Scheduled)
        .filter_map(|m| m.index)
        .filter(|&i| i < b.points.len())
        .collect();
    days.sort_unstable();
    days.dedup();
    days
}

/// The scheduled day `[` (`forward` false) or `]` moves to from `current` (#36, as the web's
/// `scheduledStep`): the previous or next one; from no day, the first or the last; at either
/// end it stays. `None` when there are none.
pub fn scheduled_step(days: &[usize], current: Option<usize>, forward: bool) -> Option<usize> {
    let (first, last) = (*days.first()?, *days.last()?);
    let Some(current) = current else {
        return Some(if forward { first } else { last });
    };
    Some(if forward {
        days.iter().copied().find(|&i| i > current).unwrap_or(last)
    } else {
        days.iter()
            .rev()
            .copied()
            .find(|&i| i < current)
            .unwrap_or(first)
    })
}

fn balance_tiles(b: &BalanceChart) -> Vec<Tile> {
    let t = &b.tiles;
    let mut tiles = Vec::new();
    if let (Some(h), Some(c)) = (&b.history, &t.change) {
        let mut value = words::signed(c);
        if let Some(p) = &t.change_pct {
            value.push_str(&format!(" ({})", words::percent(p)));
        }
        tiles.push(Tile {
            detail: None,
            label: words::history_phrase(h),
            value,
            tone: if b.owed {
                // What is owed going up is not good news.
                Tone::of_change(c).invert()
            } else {
                Tone::of_change(c)
            },
        });
    }
    if let Some(l) = &t.lowest {
        let mut value = format!("{} on {}", l.value.display(), words::day(&l.date));
        let mut tone = Tone::of(&l.value);
        if let Some(under) = &l.below_minimum {
            value.push_str(&format!(", {} under the minimum", under.display()));
            tone = Tone::Warning;
        }
        if let Some(over) = &l.over_limit {
            value.push_str(&format!(", {} over the limit", over.display()));
            tone = Tone::Warning;
        }
        tiles.push(Tile {
            detail: None,
            label: words::extreme(b.owed).into(),
            value,
            tone,
        });
    }
    if let Some(end) = &t.at_end {
        tiles.push(Tile {
            detail: None,
            label: format!("By {}", words::day(&end.date)),
            value: end.value.display(),
            tone: Tone::of(&end.value),
        });
    }
    tiles
}

impl Tone {
    fn invert(self) -> Tone {
        match self {
            Tone::Positive => Tone::Negative,
            Tone::Negative => Tone::Positive,
            t => t,
        }
    }
}

fn balance_card(b: &BalanceChart, item: usize) -> Option<Card> {
    let p = b.points.get(item)?;
    let mut title = words::day(&p.date);
    if p.date == b.today {
        title.push_str(" (today)");
    }
    // A brokerage account's day: its value, what was put in, and the gain (#1344), as the web.
    if let (false, Some(put_in), Some(gain)) = (p.forecast, &p.put_in, &p.gain) {
        return Some(Card {
            title,
            rows: vec![
                row(
                    Some(Swatch::History),
                    "Value",
                    p.value.display(),
                    Tone::of(&p.value),
                ),
                row(
                    Some(Swatch::PutIn),
                    PUT_IN_LABEL,
                    put_in.display(),
                    Tone::Plain,
                ),
                row(None, "Gain", words::signed(gain), Tone::of_change(gain)),
            ],
            foot: Some(PICK_HINT.into()),
        });
    }
    if p.forecast {
        title.push_str(", forecast");
    }
    let mut rows = vec![row(
        Some(if p.forecast {
            Swatch::Forecast
        } else {
            Swatch::History
        }),
        if b.owed { "Owed" } else { "Balance" },
        p.value.display(),
        if b.owed {
            Tone::Plain
        } else {
            Tone::of(&p.value)
        },
    )];
    if let (Some(lo), Some(hi)) = (&p.low, &p.high) {
        rows.push(row(
            Some(Swatch::Band),
            "Estimate range",
            format!("{} to {}", lo.display(), hi.display()),
            Tone::Plain,
        ));
    }
    if b.extreme().and_then(|m| m.index) == Some(item) {
        rows.push(row(
            None,
            format!("{} on the chart", words::extreme(b.owed)),
            "",
            Tone::Plain,
        ));
    }
    for a in b.alerts.iter().filter(|a| a.date == p.date) {
        if let Some(tag) = words::alert_tag(a) {
            let line = a.threshold.as_ref().or(b.credit_limit.as_ref());
            rows.push(row(
                Some(Swatch::Reference),
                tag,
                line.map(Money::display).unwrap_or_default(),
                Tone::Warning,
            ));
        }
    }
    if let Some(events) = &p.events {
        // Each occurrence by its payee (its description where it has none, and under it when
        // it differs), with the signed amount as the register shows it (#36, purser 379).
        for e in events.iter().take(CARD_EVENTS) {
            let mut label = e.name().to_string();
            if e.overdue {
                label.push_str(" (overdue)");
            }
            let mut value = e.amount.display();
            if let Some(r) = &e.range {
                value.push_str(&format!(
                    ", estimate {} to {}",
                    r.low.display(),
                    r.high.display()
                ));
            }
            let mut r = row(None, label, value, Tone::of(&e.amount));
            r.detail = e.detail().map(str::to_string);
            rows.push(r);
        }
        if events.len() > CARD_EVENTS {
            rows.push(row(
                None,
                format!("and {} more scheduled", events.len() - CARD_EVENTS),
                "",
                Tone::Plain,
            ));
        }
    }
    Some(Card {
        title,
        rows,
        foot: Some(PICK_HINT.into()),
    })
}

fn spending_card(s: &SpendingChart, item: usize) -> Option<Card> {
    let (name, total, share, count, previous, change) = match s.bars.get(item) {
        Some(b) => (
            b.name.clone(),
            &b.total,
            b.share_pct,
            Some(b.transaction_count),
            b.previous.as_ref(),
            b.change.as_ref(),
        ),
        None => {
            let rest = s.everything_else.as_ref()?;
            if item != s.bars.len() {
                return None;
            }
            (
                "Everything else".to_string(),
                &rest.total,
                rest.share_pct,
                None,
                None,
                None,
            )
        }
    };
    let mut rows = vec![row(
        Some(Swatch::History),
        "Spent",
        total.display(),
        Tone::Plain,
    )];
    if let Some(share) = words::share(share, total) {
        rows.push(row(None, "Share of spending", share, Tone::Plain));
    }
    if let Some(n) = count {
        rows.push(row(
            None,
            if n == 1 {
                "Transaction"
            } else {
                "Transactions"
            },
            n.to_string(),
            Tone::Plain,
        ));
    }
    if let Some(p) = previous {
        rows.push(row(None, "The period before", p.display(), Tone::Plain));
    }
    if let Some(c) = change {
        // More spending is not good news.
        rows.push(row(
            None,
            "Change",
            words::signed(c),
            Tone::of_change(c).invert(),
        ));
    }
    Some(Card {
        title: name,
        rows,
        foot: None,
    })
}
