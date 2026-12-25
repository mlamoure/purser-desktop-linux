//! Where the app can go. A [`Route`] names a page; [`crate::pages`] builds its view.
//!
//! Each route opens a native page. A page that is not in the app is
//! never shown or linked, not even to the web app (L9).

use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Route {
    Overview,
    AccountHoldings {
        account_id: String,
    },
    /// Needs attention, showing every type (`None`) or one type (the web's `?type=`): the
    /// Overview's "See all N …", "Review N" and "See it" open the page on their type.
    NeedsAttention {
        type_key: Option<String>,
    },
    Selection {
        ids: Vec<String>,
        note: String,
    },
    Transactions {
        query: String,
    },
    Spending,
    Investments,
    Holding {
        account_id: String,
        symbol: String,
    },
    Budgets,
    Import,
    Settings {
        section: String,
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
    /// An account's register with Needs review on (the web's `/accounts/<id>?needs_review=true`):
    /// Needs attention's "Open in register". The page is the account page.
    AccountReview {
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
            Route::AccountHoldings { .. } => "Holdings".into(),
            Route::Overview => "Overview".into(),
            Route::NeedsAttention { .. } => "Needs attention".into(),
            Route::BillsAndIncome | Route::EditSchedule { .. } => "Bills & income".into(),
            Route::Selection { .. } => "Selected transactions".into(),
            Route::Transactions { .. } => "Transactions".into(),
            Route::Spending => "Spending".into(),
            Route::Holding { symbol, .. } => symbol.clone(),
            Route::Investments => "Investments".into(),
            Route::Budgets => "Budgets".into(),
            Route::Import => "Import".into(),
            Route::Settings { .. } => "Settings".into(),
            Route::Accounts => "Accounts".into(),
            Route::Account { name, .. } | Route::AccountReview { name, .. } => name.clone(),
            Route::Search { .. } => "Search every account".into(),
        }
    }

    /// The pages the sidebar lists at the top, in its order.
    pub const SECTIONS: [Route; 9] = [
        Route::Overview,
        Route::NeedsAttention { type_key: None },
        Route::BillsAndIncome,
        Route::Transactions {
            query: String::new(),
        },
        Route::Spending,
        Route::Investments,
        Route::Budgets,
        Route::Import,
        Route::Settings {
            section: String::new(),
        },
    ];

    /// A route without data, by its stable name (`PURSER_START`, tests).
    pub fn parse_static(s: &str) -> Option<Route> {
        Some(match s {
            "overview" => Route::Overview,
            "needs-attention" => Route::NeedsAttention { type_key: None },
            "bills" => Route::BillsAndIncome,
            "transactions" => Route::Transactions {
                query: String::new(),
            },
            "spending" => Route::Spending,
            "investments" => Route::Investments,
            "budgets" => Route::Budgets,
            "import" => Route::Import,
            "settings" => Route::Settings {
                section: String::new(),
            },
            "accounts" => Route::Accounts,
            _ => return None,
        })
    }

    /// The stable name of the route's kind (events, tests).
    pub fn kind(&self) -> &'static str {
        match self {
            Route::AccountHoldings { .. } => "account-holdings",
            Route::Overview => "overview",
            Route::NeedsAttention { .. } => "needs-attention",
            Route::BillsAndIncome | Route::EditSchedule { .. } => "bills",
            Route::Selection { .. } => "selection",
            Route::Transactions { .. } => "transactions",
            Route::Spending => "spending",
            Route::Holding { .. } => "holding",
            Route::Investments => "investments",
            Route::Budgets => "budgets",
            Route::Import => "import",
            Route::Settings { .. } => "settings",
            Route::Accounts => "accounts",
            Route::Account { .. } | Route::AccountReview { .. } => "account",
            Route::Search { .. } => "search",
        }
    }

    /// Whether the sidebar should mark `item` as the current page while `self` is shown.
    pub fn marks(&self, item: &Route) -> bool {
        match (self, item) {
            (Route::Account { id: a, .. }, Route::Account { id: b, .. }) => a == b,
            (Route::EditSchedule { .. }, Route::BillsAndIncome) => true,
            (Route::NeedsAttention { .. }, Route::NeedsAttention { .. }) => true,
            (Route::Selection { .. } | Route::Transactions { .. }, Route::Transactions { .. }) => {
                true
            }
            (Route::Holding { .. } | Route::AccountHoldings { .. }, Route::Investments) => true,
            (Route::Settings { .. }, Route::Settings { .. }) => true,
            _ => self == item,
        }
    }
}

/// Every Settings section the app has, by route name, as the Settings page names it: the
/// palette's "Settings › …" entries (L82). Your account (`security`) has a command of its own.
pub const SETTINGS_SECTIONS: &[(&str, &str)] = &[
    ("setup", "Setup"),
    ("general", "General"),
    ("connections", "Connections"),
    ("market-data", "Market data"),
    ("categories", "Categories"),
    ("categories/ai", "AI categorization"),
    ("rules", "Categorize rules"),
    ("rules/rename", "Rename rules"),
    ("rules/transfers", "Transfer rules"),
    ("agents", "API tokens"),
    ("agents/devices", "Signed-in devices"),
    ("agents/events", "Events"),
    ("agents/ask-before", "Ask before"),
    ("agents/ui-integration", "UI integration"),
    ("security/server", "Server security"),
    ("users", "Users"),
    ("audit", "Audit"),
];

/// The section's name, for a Settings route's breadcrumb and Back's tooltip.
pub fn settings_section_name(section: &str) -> Option<&'static str> {
    if section == "security" {
        return Some("Your account");
    }
    SETTINGS_SECTIONS
        .iter()
        .find(|(key, _)| *key == section)
        .map(|(_, name)| *name)
}

impl fmt::Display for Route {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.title())
    }
}
