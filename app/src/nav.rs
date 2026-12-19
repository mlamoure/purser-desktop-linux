//! Where the app can go. A [`Route`] names a page; [`crate::pages`] builds its view.
//!
//! Only beta pages exist (DESIGN.md §5). A page that is not in the app is not a route and is
//! never shown or linked, not even to the web app (L9).

use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Route {
    Overview,
    /// Needs attention, showing every type (`None`) or one type (the web's `?type=`): the
    /// Overview's "See all N …", "Review N" and "See it" open the page on their type.
    NeedsAttention {
        type_key: Option<String>,
    },
    BillsAndIncome,
    /// Bills & income with one scheduled transaction's form open: Needs attention's "Edit
    /// schedule" on a late bill (the web's `/schedules?edit=<id>`). The page lists every status,
    /// as the web does, since a paused schedule can have a late bill too.
    EditSchedule {
        id: String,
    },
    /// The Accounts list.
    Accounts,
    /// One account's page (summary band, chart, register).
    Account {
        id: String,
        name: String,
    },
    /// "Search every account": the sidebar's field, the palette's "Search…" (issue #37).
    Search {
        query: String,
    },
}

impl Route {
    /// The page title, as the sidebar, the header bar and the window title show it.
    pub fn title(&self) -> String {
        match self {
            Route::Overview => "Overview".into(),
            Route::NeedsAttention { .. } => "Needs attention".into(),
            Route::BillsAndIncome | Route::EditSchedule { .. } => "Bills & income".into(),
            Route::Accounts => "Accounts".into(),
            Route::Account { name, .. } => name.clone(),
            Route::Search { .. } => "Search every account".into(),
        }
    }

    /// The pages the sidebar lists at the top, in its order.
    pub const SECTIONS: [Route; 3] = [
        Route::Overview,
        Route::NeedsAttention { type_key: None },
        Route::BillsAndIncome,
    ];

    /// A route without data, by its stable name (`PURSER_START`, tests).
    pub fn parse_static(s: &str) -> Option<Route> {
        Some(match s {
            "overview" => Route::Overview,
            "needs-attention" => Route::NeedsAttention { type_key: None },
            "bills" => Route::BillsAndIncome,
            "accounts" => Route::Accounts,
            _ => return None,
        })
    }

    /// The stable name of the route's kind (events, tests).
    pub fn kind(&self) -> &'static str {
        match self {
            Route::Overview => "overview",
            Route::NeedsAttention { .. } => "needs-attention",
            Route::BillsAndIncome | Route::EditSchedule { .. } => "bills",
            Route::Accounts => "accounts",
            Route::Account { .. } => "account",
            Route::Search { .. } => "search",
        }
    }

    /// Whether the sidebar should mark `item` as the current page while `self` is shown.
    pub fn marks(&self, item: &Route) -> bool {
        match (self, item) {
            (Route::Account { id: a, .. }, Route::Account { id: b, .. }) => a == b,
            (Route::EditSchedule { .. }, Route::BillsAndIncome) => true,
            (Route::NeedsAttention { .. }, Route::NeedsAttention { .. }) => true,
            _ => self == item,
        }
    }
}

impl fmt::Display for Route {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.title())
    }
}
