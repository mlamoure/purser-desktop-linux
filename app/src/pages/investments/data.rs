//! The reads of the holdings view and the holding page, and the view a person leaves them in.
//!
//! Every read here is a [`crate::reads::watch`]: the body now and again whenever it changes, from
//! the live socket when signed in and from the installed source in tests (DESIGN.md §4). A read
//! that depends on another (a holding's lots on its position, its realized gains on the ledger
//! year) starts when the read it needs arrives.
use super::*;
use crate::reads;
use std::collections::HashMap;
use std::rc::Rc;

/// The reads a holdings page keeps.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum Read {
    /// `GET /holdings/portfolio` for the scope (or the holding's account).
    Portfolio,
    /// `GET /accounts/{id}/holdings/summary`: the account's lines with their positions.
    Summary,
    /// `GET /accounts/{id}/positions?symbol`: the holding's positions, closed ones included.
    Positions,
    /// `GET /positions/{id}/lots`: the holding's lots.
    Lots,
    /// `GET /accounts/{id}/awards?symbol`: its equity awards and their vests.
    Awards,
    /// `GET /accounts/{id}/realized-gains?year&symbol`.
    Realized,
    /// `GET /holdings/portfolio?group_by=holding`: the other accounts that hold it.
    Also,
    /// `GET /clock`: the ledger day.
    Clock,
    /// `GET /investments/performance?chart=true`: the chart.
    Hero,
    /// `GET /lots/{id}`: the lot whose details are open.
    Lot,
    /// `GET /accounts/{id}/captures?kind=lots`: when each broker lot list was captured.
    Captures,
    /// `GET /positions/{id}/events`: the position's events, opened from the holding's menu.
    Events,
}

/// A body, or the server's words for why the read failed.
pub(super) type Body = crate::reads::Body;

#[derive(Default)]
pub(super) struct Reads {
    watches: HashMap<Read, reads::Watch>,
    pub bodies: HashMap<Read, Body>,
    /// The lots under a holding opened in the table, by position.
    pub row_lots: HashMap<String, (Option<reads::Watch>, Option<Body>)>,
}

impl Reads {
    pub fn get(&self, read: Read) -> Option<&Value> {
        self.bodies.get(&read).and_then(|b| b.as_ref().ok())
    }

    pub fn failed(&self, read: Read) -> Option<String> {
        self.bodies
            .get(&read)
            .and_then(|b| b.as_ref().err())
            .map(ToString::to_string)
    }

    pub fn clear(&mut self) {
        self.watches.clear();
        self.bodies.clear();
        self.row_lots.clear();
    }

    pub fn stop(&mut self, read: Read) {
        self.watches.remove(&read);
        self.bodies.remove(&read);
    }
}

/// `path?query` from the pairs, as a read is watched.
pub(super) fn url(path: &str, pairs: &[(String, String)]) -> String {
    let query = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(pairs)
        .finish();
    if query.is_empty() {
        path.to_owned()
    } else {
        format!("{path}?{query}")
    }
}

/// The Investments page's view, kept between visits (DESIGN.md §17.3, the web's
/// `purser.investments.view`): the scope, the grouping, the column set and the period.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct Remembered {
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub grouping: String,
    #[serde(default)]
    pub columns: String,
    #[serde(default)]
    pub period: String,
}

pub(super) const VIEW_FILE: &str = "investment-view.json";

impl Remembered {
    pub fn load(dir: &std::path::Path) -> Option<Remembered> {
        serde_json::from_slice(&std::fs::read(dir.join(VIEW_FILE)).ok()?).ok()
    }

    pub fn save(&self, dir: &std::path::Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let tmp = dir.join(format!("{VIEW_FILE}.tmp"));
        std::fs::write(&tmp, serde_json::to_vec(self)?)?;
        std::fs::rename(tmp, dir.join(VIEW_FILE))
    }
}

/// The period choices of a holdings view, as the web's `PERIODS`.
pub(super) const PERIODS: [(&str, &str); 8] = [
    ("1m", "1M"),
    ("3m", "3M"),
    ("6m", "6M"),
    ("ytd", "YTD"),
    ("1y", "1Y"),
    ("3y", "3Y"),
    ("5y", "5Y"),
    ("all", "All"),
];

impl InvestmentsPage {
    /// Watch `path`; its bodies reach [`Self::arrived`] until the next load.
    pub(super) fn watch(&mut self, read: Read, path: String, cx: &mut Context<Self>) {
        let generation = self.generation;
        let weak = cx.entity().downgrade();
        let cb: reads::OnBody = Rc::new(move |body, cx| {
            weak.update(cx, |p, cx| {
                if p.generation == generation {
                    p.arrived(read, body, cx);
                    cx.notify();
                }
            })
            .ok();
        });
        self.reads.bodies.remove(&read);
        match reads::watch(&path, cb, cx) {
            Some(w) => {
                self.reads.watches.insert(read, w);
            }
            None => {
                self.reads.watches.remove(&read);
            }
        }
    }

    /// The holdings view's and the holding page's reads (Tab::Holdings).
    pub(super) fn load_holdings(&mut self, cx: &mut Context<Self>) {
        let mut portfolio = self.view.clone();
        portfolio.tab = Tab::Holdings;
        let (path, pairs) = portfolio.query(&self.route);
        self.watch(Read::Portfolio, url(&path, &pairs), cx);
        // An account's Positions and Vesting tabs: their list, beside the account's portfolio
        // (whether its holdings are entered in Purser).
        if matches!(self.view.tab, Tab::Positions | Tab::Vesting) {
            let (path, pairs) = self.view.query(&self.route);
            let read = if self.view.tab == Tab::Positions {
                Read::Positions
            } else {
                Read::Awards
            };
            self.watch(read, url(&path, &pairs), cx);
            self.watch(Read::Clock, "/clock".into(), cx);
            return;
        }
        let mut perf = self.view.clone();
        perf.tab = Tab::Performance;
        perf.grouping.clear();
        let (path, pairs) = perf.query(&self.route);
        self.watch(Read::Hero, url(&path, &pairs), cx);
        if let Route::Holding { account_id, symbol } = self.route.clone() {
            self.view.position.clear();
            let base = format!("/accounts/{}", segment(&account_id));
            self.watch(Read::Summary, format!("{base}/holdings/summary"), cx);
            let sym = |extra: &[(&str, &str)]| {
                let mut pairs = vec![("symbol".to_string(), symbol.clone())];
                pairs.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
                pairs
            };
            self.watch(
                Read::Positions,
                url(
                    &format!("{base}/positions"),
                    &sym(&[("include_closed", "true")]),
                ),
                cx,
            );
            self.watch(
                Read::Awards,
                url(
                    &format!("{base}/awards"),
                    &sym(&[("include_vests", "true"), ("include_zero", "true")]),
                ),
                cx,
            );
            self.watch(
                Read::Also,
                "/holdings/portfolio?group_by=holding".into(),
                cx,
            );
            self.watch(
                Read::Captures,
                format!(
                    "{}?kind=lots&limit=200",
                    positions::capture_path(&account_id)
                ),
                cx,
            );
            self.watch(Read::Clock, "/clock".into(), cx);
        }
    }

    /// The holding's lots, for the position chosen, closed lots shown or not.
    pub(super) fn watch_lots(&mut self, cx: &mut Context<Self>) {
        if self.view.position.is_empty() {
            self.reads.stop(Read::Lots);
            return;
        }
        let mut pairs = vec![
            ("returns".to_string(), "true".to_string()),
            ("limit".to_string(), "200".to_string()),
        ];
        if self.holding.show_closed {
            pairs.push(("show_closed".into(), "true".into()));
        }
        if let Some(b) = self.view.benchmark.split(',').next().map(str::trim)
            && !b.is_empty()
        {
            pairs.push(("benchmark".into(), b.into()));
        }
        if let Some(c) = self.holding.lot_cursor.last() {
            pairs.push(("cursor".into(), c.clone()));
        }
        let path = format!("/positions/{}/lots", segment(&self.view.position));
        self.watch(Read::Lots, url(&path, &pairs), cx);
    }

    /// The position's events (the holding page's Events section).
    pub(super) fn watch_events(&mut self, cx: &mut Context<Self>) {
        if self.view.position.is_empty() {
            return;
        }
        let path = format!("/positions/{}/events", segment(&self.view.position));
        self.watch(Read::Events, path, cx);
    }

    /// A lot's details, opened beside the lots table.
    pub(super) fn open_lot(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.sheet_return.remember(window, cx);
        self.holding.lot_open = Some(id.clone());
        self.watch(Read::Lot, format!("/lots/{}", segment(&id)), cx);
        window.focus(&self.sheet_focus, cx);
        cx.notify();
    }

    /// The lots under a holding opened in the table (the web's `LotRows`): up to 200, with their
    /// return since bought when the column set shows returns.
    pub(super) fn watch_row_lots(&mut self, position: String, cx: &mut Context<Self>) {
        let returns = self.column_sets[&self.active_columns]
            .iter()
            .any(|k| k == "return");
        let mut pairs = vec![("limit".to_string(), "200".to_string())];
        if returns {
            pairs.extend([
                ("returns".to_string(), "true".to_string()),
                ("benchmark".to_string(), "none".to_string()),
            ]);
        }
        let path = url(&format!("/positions/{}/lots", segment(&position)), &pairs);
        let generation = self.generation;
        let weak = cx.entity().downgrade();
        let key = position.clone();
        let cb: reads::OnBody = Rc::new(move |body, cx| {
            weak.update(cx, |p, cx| {
                if p.generation == generation
                    && let Some(entry) = p.reads.row_lots.get_mut(&key)
                {
                    entry.1 = Some(body);
                    cx.notify();
                }
            })
            .ok();
        });
        self.reads.row_lots.insert(position.clone(), (None, None));
        let watch = reads::watch(&path, cb, cx);
        if let Some(entry) = self.reads.row_lots.get_mut(&position) {
            entry.0 = watch;
        }
    }

    /// A read's body arrived (or its read failed).
    fn arrived(&mut self, read: Read, body: Body, cx: &mut Context<Self>) {
        match (&read, &body) {
            (Read::Portfolio, Ok(v)) => {
                self.data = Some(v.clone());
                self.shown = Some(Tab::Holdings);
                self.stale = false;
                self.error = None;
            }
            (Read::Portfolio, Err(e)) => {
                self.error = Some(format!(
                    "Could not load the holdings. {}",
                    crate::kit::notice::read_failure(e)
                ));
            }
            (Read::Summary, Ok(v)) => self.summary = v.clone(),
            (Read::Positions, Ok(v)) => self.history = v.clone(),
            (Read::Captures, Ok(v)) => self.captures = v.clone(),
            (Read::Hero, Ok(v)) => {
                self.plot = InvestmentPlot::new(v, self.currency(cx), false).map(|p| cx.new(|_| p))
            }
            (Read::Clock, Ok(v)) => {
                self.today = v["ledger_today"].as_str().unwrap_or_default().to_owned();
            }
            _ => {}
        }
        self.reads.bodies.insert(read, body);
        match read {
            Read::Portfolio | Read::Summary | Read::Positions => {
                let before = self.view.position.clone();
                self.pick_position();
                if self.view.position != before && matches!(self.route, Route::Holding { .. }) {
                    self.holding.lot_cursor.clear();
                    self.watch_lots(cx);
                    if self.holding.events {
                        self.watch_events(cx);
                    }
                }
                // Holdings left open (Back, a new read) read their lots again.
                if read == Read::Portfolio {
                    let open: Vec<String> = self
                        .lines(cx)
                        .into_iter()
                        .filter(|l| l.open == Some(true) && l.account.is_object())
                        .filter_map(|l| l.row["position_id"].as_str().map(str::to_owned))
                        .filter(|p| !self.reads.row_lots.contains_key(p))
                        .collect();
                    for position in open {
                        self.watch_row_lots(position, cx);
                    }
                }
            }
            Read::Clock => {
                if let (Route::Holding { account_id, symbol }, Some(year)) =
                    (self.route.clone(), self.today.get(..4).map(str::to_owned))
                    && !self.reads.watches.contains_key(&Read::Realized)
                {
                    let path = url(
                        &format!("/accounts/{}/realized-gains", segment(&account_id)),
                        &[("year".into(), year), ("symbol".into(), symbol)],
                    );
                    self.watch(Read::Realized, path, cx);
                }
            }
            _ => {}
        }
    }

    /// Keep the scope, grouping, column set and period for the next visit.
    pub(super) fn remember(&self, cx: &App) {
        if matches!(self.route, Route::Holding { .. }) {
            return;
        }
        let Some(dir) = &self.state.read(cx).config.config_dir else {
            return;
        };
        let view = Remembered {
            scope: self.view.group.clone(),
            grouping: self.view.grouping.clone(),
            columns: self.active_columns.clone(),
            period: self.view.period.clone(),
        };
        if Remembered::load(dir).as_ref() != Some(&view) {
            // Best effort: the view lasts for this visit when the file cannot be written.
            let _ = view.save(dir);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_is_its_path_and_query() {
        assert_eq!(url("/clock", &[]), "/clock");
        assert_eq!(
            url(
                "/accounts/a%20b/positions",
                &[("symbol".into(), "EX CO".into())]
            ),
            "/accounts/a%20b/positions?symbol=EX+CO"
        );
    }

    #[test]
    fn the_view_is_remembered_in_the_config_directory() {
        let dir = std::env::temp_dir().join(format!("purser-view-{}", std::process::id()));
        let view = Remembered {
            scope: "retirement".into(),
            grouping: "tax_treatment".into(),
            columns: "Tax".into(),
            period: "3y".into(),
        };
        view.save(&dir).unwrap();
        assert_eq!(Remembered::load(&dir), Some(view));
        std::fs::remove_dir_all(dir).ok();
    }
}
