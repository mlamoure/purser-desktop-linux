//! The command registry: one table, [`COMMANDS`], holds every action the app offers.
//!
//! Each [`Spec`] gives the command's **shared name** (the same words in every Purser app; the
//! list is server #1334's until the server's "Clients" section publishes it), its keys
//! (DESIGN.md §6), the GPUI key context the keys work in, whether the command palette lists it,
//! and its **pointer path** (L4: every action has a key and a pointer path). Everything that
//! shows or binds a key reads this table:
//!
//! - [`key_bindings`] → the GPUI keymap (`main.rs` binds it once);
//! - the command palette (`shell/palette.rs`) lists the [`Spec::palette`] commands;
//! - the `?` key list (`shell/keys_help.rs`) prints every spec, grouped;
//! - the status line's key hints and each control's `aria-keyshortcuts` use [`display_keys`]
//!   and [`aria_keys`].
//!
//! # Adding a command
//!
//! 1. Add the action to the [`actions!`] list and a variant to [`CommandId`] (same name).
//! 2. Add its [`Spec`] to [`COMMANDS`]: name, keys, context, palette, pointer path, help text.
//!    A key not in DESIGN.md §6 is a Linux-specific decision: record it in the decision log.
//! 3. Handle the action with `.on_action(...)` on the element that owns it: the shell for
//!    app-wide commands, the page for page commands (and list it in [`crate::pages::Page::commands`]).
//! 4. `cargo test` checks that the table is consistent (unique names and keys, a key or a
//!    palette entry for every command, a pointer path for every command).
//!
//! # Key contexts
//!
//! Single-letter keys use [`NOT_TYPING`] so they never fire while a text field has focus; every
//! text field must therefore be a `gpui-component` input (its key context is `Input`). List
//! movement uses [`LIST`], which every list-like element sets (the sidebar's pages, a register,
//! a page's items).

use gpui::{Action, App, KeyBinding, KeyBindingContextPredicate, actions};
use serde::Deserialize;
use std::rc::Rc;

actions!(
    purser,
    [
        GoToOverview,
        GoToNeedsAttention,
        GoToBillsAndIncome,
        GoToTransactions,
        GoToSpending,
        GoToInvestments,
        GoToBudgets,
        GoToImport,
        GoToSettings,
        GoToAccounts,
        SearchEveryAccount,
        Ask,
        HaveChange,
        AskAboutPage,
        ToggleAgentPanel,
        Search,
        AddItem,
        SyncNow,
        OpenPalette,
        ShowKeys,
        Dismiss,
        CopyLogs,
        SignOut,
        SignInAgain,
        SelectNext,
        SelectPrev,
        SelectFirst,
        SelectLast,
        SelectPageDown,
        SelectPageUp,
        OpenItem,
        ExtendNext,
        SelectAll,
        ExtendPrev,
        Send,
        FocusNext,
        FocusPrev,
        WidenPanel,
        NarrowPanel,
        NextDay,
        PrevDay,
        NextScheduled,
        PrevScheduled,
        ShowOccurrences,
        EditItem,
        PauseResume,
        EndSchedule,
        DetectNow,
        ToggleChart,
        ToggleFavorite,
        ExpandItem,
        CollapseItem,
        PrevPeriod,
        NextPeriod,
        OpenMenu,
        CopyRows,
        GoBack,
        GoForward,
        AddAccount,
        AddAsset,
        AccountOptions,
        Reconcile,
        RenameAccount,
        RecordBalance,
        WhatIfSell,
        SetTarget,
        ExportSales,
        YourAccount,
        About,
        Quit,
    ]
);

/// One Settings section by its route name (`general`, `rules/rename`): the palette lists one
/// entry per section of [`crate::nav::SETTINGS_SECTIONS`], all under this command.
#[derive(Clone, Debug, PartialEq, Deserialize, gpui::Action)]
#[action(namespace = purser, no_json)]
pub struct GoToSettingsSection(pub String);

/// The focused item's own actions, by number: `1` is its first button (Needs attention, issue
/// #10, L33). One action whose number is its payload, so nine keys share one command.
#[derive(Clone, Debug, PartialEq, Deserialize, gpui::Action)]
#[action(namespace = purser, no_json)]
pub struct ItemAction(pub usize);

/// The whole window (the shell's root element).
pub const SHELL: &str = "Shell";
/// The whole window, except while a text field has focus.
pub const NOT_TYPING: &str = "Shell && !Input";
/// A list of rows or items that moves its focus with j/k and the arrows.
pub const LIST: &str = "List";
/// A list whose items carry actions of their own (number keys), never while a text field in it
/// has focus.
pub const LIST_NOT_TYPING: &str = "List && !Input";
/// A text field (`gpui-component`'s input sets this context).
pub const INPUT: &str = "Input";
/// The Connect screen (inside the shell's root): only Esc, Tab, Shift+Tab and `?` act there;
/// the page and agent commands have no handler until the person is signed in.
pub const CONNECT: &str = "Connect";
/// The agent panel's resize handle.
pub const PANEL_SEPARATOR: &str = "PanelSeparator";
/// A chart (the `charts` module): a [`LIST`] of days or bars that also steps with ← and →.
/// A chart's element sets both (`"List Chart"`).
pub const CHART: &str = "Chart";
/// A table whose rows open in place (the kit's table, `kit::table`): → opens the focused row,
/// ← closes it. Its element sets both (`"List Tree"`).
pub const TREE: &str = "Tree";
/// A report with a period (Spending): `[` and `]` step it, never while typing. The page's
/// element sets `"Period"`.
pub const PERIOD: &str = "Period";
pub const PERIOD_NOT_TYPING: &str = "Period && !Input";

/// How the key list and the palette group commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Group {
    GoTo,
    Agent,
    Page,
    App,
    Move,
}

impl Group {
    pub const ALL: [Group; 5] = [
        Group::GoTo,
        Group::Agent,
        Group::Page,
        Group::App,
        Group::Move,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Group::GoTo => "Go to",
            Group::Agent => "Agent",
            Group::Page => "This page",
            Group::App => "App",
            Group::Move => "Moving around",
        }
    }
}

/// One variant per action above, so the table can name actions without boxing them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CommandId {
    GoToOverview,
    GoToNeedsAttention,
    GoToBillsAndIncome,
    GoToTransactions,
    GoToSpending,
    GoToInvestments,
    GoToBudgets,
    GoToImport,
    GoToSettings,
    GoToAccounts,
    SearchEveryAccount,
    Ask,
    HaveChange,
    AskAboutPage,
    ToggleAgentPanel,
    Search,
    AddItem,
    SyncNow,
    OpenPalette,
    ShowKeys,
    Dismiss,
    CopyLogs,
    SignOut,
    SignInAgain,
    SelectNext,
    SelectPrev,
    SelectFirst,
    SelectLast,
    SelectPageDown,
    SelectPageUp,
    OpenItem,
    ExtendNext,
    ExtendPrev,
    SelectAll,
    ItemAction,
    Send,
    FocusNext,
    FocusPrev,
    WidenPanel,
    NarrowPanel,
    NextDay,
    PrevDay,
    NextScheduled,
    PrevScheduled,
    ShowOccurrences,
    EditItem,
    PauseResume,
    EndSchedule,
    DetectNow,
    ToggleChart,
    ToggleFavorite,
    ExpandItem,
    CollapseItem,
    PrevPeriod,
    NextPeriod,
    OpenMenu,
    CopyRows,
    GoBack,
    GoForward,
    GoToSettingsSection,
    AddAccount,
    AddAsset,
    AccountOptions,
    Reconcile,
    RenameAccount,
    RecordBalance,
    WhatIfSell,
    SetTarget,
    ExportSales,
    YourAccount,
    About,
    Quit,
}

/// A command's entry in the registry.
#[derive(Debug)]
pub struct Spec {
    pub id: CommandId,
    pub group: Group,
    /// The shared name. `{agent}` stands for the agent's name (see [`Spec::title`]).
    pub name: &'static str,
    /// GPUI keystrokes; the first is the one hints show.
    pub keys: &'static [&'static str],
    /// The key context the keys work in.
    pub context: &'static str,
    /// Listed in the command palette.
    pub palette: bool,
    /// What a mouse user clicks instead.
    pub pointer: &'static str,
    /// The key list's description (DESIGN.md §6 wording).
    pub help: &'static str,
}

impl Spec {
    /// The name with the agent's name filled in.
    pub fn title(&self, agent: &str) -> String {
        self.name
            .replace("{agent}", agent)
            .replace("{section}", "…")
    }

    pub fn action(&self) -> Box<dyn Action> {
        action(self.id)
    }
}

use CommandId as C;

pub const COMMANDS: &[Spec] = &[
    // ---- Go to: the sidebar's pages (the palette adds one "Open" per account) ----------------
    Spec {
        id: C::GoToOverview,
        group: Group::GoTo,
        name: "Overview",
        keys: &[],
        context: SHELL,
        palette: true,
        pointer: "Sidebar: Overview",
        help: "Go to Overview",
    },
    Spec {
        id: C::GoToNeedsAttention,
        group: Group::GoTo,
        name: "Needs attention",
        keys: &[],
        context: SHELL,
        palette: true,
        pointer: "Sidebar: Needs attention",
        help: "Go to Needs attention",
    },
    Spec {
        id: C::GoToBillsAndIncome,
        group: Group::GoTo,
        name: "Bills & income",
        keys: &[],
        context: SHELL,
        palette: true,
        pointer: "Sidebar: Bills & income",
        help: "Go to Bills & income",
    },
    Spec {
        id: C::GoToTransactions,
        group: Group::GoTo,
        name: "Transactions",
        keys: &[],
        context: SHELL,
        palette: true,
        pointer: "Sidebar: Transactions",
        help: "Go to Transactions",
    },
    Spec {
        id: C::GoToSpending,
        group: Group::GoTo,
        name: "Spending",
        keys: &[],
        context: SHELL,
        palette: true,
        pointer: "Sidebar: Spending",
        help: "Go to Spending",
    },
    Spec {
        id: C::GoToInvestments,
        group: Group::GoTo,
        name: "Investments",
        keys: &[],
        context: SHELL,
        palette: true,
        pointer: "Sidebar: Investments",
        help: "Go to Investments",
    },
    Spec {
        id: C::GoToBudgets,
        group: Group::GoTo,
        name: "Budgets",
        keys: &[],
        context: SHELL,
        palette: true,
        pointer: "Sidebar: Budgets",
        help: "Go to Budgets",
    },
    Spec {
        id: C::GoToImport,
        group: Group::GoTo,
        name: "Import",
        keys: &[],
        context: SHELL,
        palette: true,
        pointer: "Sidebar: Import",
        help: "Go to Import",
    },
    Spec {
        id: C::GoToSettings,
        group: Group::GoTo,
        name: "Settings",
        keys: &["ctrl-,"],
        context: SHELL,
        palette: true,
        pointer: "Sidebar: Settings",
        help: "Go to Settings",
    },
    Spec {
        id: C::GoToAccounts,
        group: Group::GoTo,
        name: "Accounts",
        keys: &[],
        context: SHELL,
        palette: true,
        pointer: "Sidebar: All accounts",
        help: "Go to the Accounts list",
    },
    Spec {
        id: C::SearchEveryAccount,
        group: Group::GoTo,
        name: "Search…",
        keys: &[],
        context: SHELL,
        palette: true,
        pointer: "Sidebar: the Search every account field",
        help: "Search every account",
    },
    // One palette entry per section ("Settings › Connections"), L82.
    Spec {
        id: C::GoToSettingsSection,
        group: Group::GoTo,
        name: "Settings › {section}",
        keys: &[],
        context: SHELL,
        palette: true,
        pointer: "Sidebar: Settings, then the section",
        help: "Go to one Settings section",
    },
    Spec {
        id: C::YourAccount,
        group: Group::GoTo,
        name: "Your account",
        keys: &[],
        context: SHELL,
        palette: true,
        pointer: "Sidebar: your e-mail address, then Your account",
        help: "Your account: your password and sign-in",
    },
    Spec {
        id: C::AddAccount,
        group: Group::GoTo,
        name: "Add account…",
        keys: &[],
        context: SHELL,
        palette: true,
        pointer: "Accounts list: Add account…",
        help: "Add an account (opens the Accounts list with its form)",
    },
    Spec {
        id: C::AddAsset,
        group: Group::GoTo,
        name: "Add asset…",
        keys: &[],
        context: SHELL,
        palette: true,
        pointer: "Accounts list: Add asset…",
        help: "Add an asset (opens the Accounts list with its form)",
    },
    // Back and Forward (DESIGN.md §17.4, L80): the page header's buttons and the mouse's side
    // buttons; Alt+Left and Alt+Right as in every desktop app with a history.
    Spec {
        id: C::GoBack,
        group: Group::GoTo,
        name: "Back",
        keys: &["alt-left"],
        context: SHELL,
        palette: true,
        pointer: "Page header: Back; the mouse's back button",
        help: "Back to the page before, as it was left",
    },
    Spec {
        id: C::GoForward,
        group: Group::GoTo,
        name: "Forward",
        keys: &["alt-right"],
        context: SHELL,
        palette: true,
        pointer: "Page header: Forward; the mouse's forward button",
        help: "Forward again, after Back",
    },
    // ---- Agent ---------------------------------------------------------------------------------
    Spec {
        id: C::Ask,
        group: Group::Agent,
        name: "Ask {agent}",
        keys: &["a"],
        context: NOT_TYPING,
        palette: true,
        pointer: "Agent bar: Ask",
        help: "Ask {agent} about the focused item",
    },
    Spec {
        id: C::HaveChange,
        group: Group::Agent,
        name: "Have {agent} change…",
        keys: &["c"],
        context: NOT_TYPING,
        palette: true,
        pointer: "Agent bar: Have it change",
        help: "Have {agent} change the focused item",
    },
    Spec {
        id: C::AskAboutPage,
        group: Group::Agent,
        name: "Ask about this page",
        keys: &["p"],
        context: NOT_TYPING,
        palette: true,
        pointer: "Agent bar: Ask about this page",
        help: "Ask about this page",
    },
    Spec {
        id: C::ToggleAgentPanel,
        group: Group::Agent,
        name: "Show or hide the agent panel",
        keys: &["ctrl-."],
        context: SHELL,
        palette: true,
        pointer: "Agent bar: Agent panel button; the panel's Close button",
        help: "Show or hide the agent panel",
    },
    // ---- This page (listed when the page offers them) ------------------------------------------
    Spec {
        id: C::Search,
        group: Group::Page,
        name: "Search",
        keys: &["/", "ctrl-f"],
        context: NOT_TYPING,
        palette: true,
        pointer: "The search field (the register's on an account page, the page's on Search, else the sidebar's)",
        help: "Search (the register on an account page, else every account)",
    },
    Spec {
        id: C::AddItem,
        group: Group::Page,
        name: "Add transaction",
        keys: &["n", "ctrl-n"],
        context: NOT_TYPING,
        palette: true,
        pointer: "The page's Add button",
        help: "Add transaction / New scheduled transaction, on pages that have one",
    },
    Spec {
        id: C::ShowOccurrences,
        group: Group::Page,
        name: "Occurrences",
        keys: &["o"],
        context: NOT_TYPING,
        palette: true,
        pointer: "The row's ⋯ menu: Show occurrences",
        help: "Show or hide the focused scheduled transaction's occurrences",
    },
    Spec {
        id: C::EditItem,
        group: Group::Page,
        name: "Edit",
        keys: &["e"],
        context: NOT_TYPING,
        palette: true,
        pointer: "The row's ⋯ menu: Edit…, or its name",
        help: "Edit the focused item (a scheduled transaction's form)",
    },
    Spec {
        id: C::PauseResume,
        group: Group::Page,
        name: "Pause or resume",
        keys: &[],
        context: SHELL,
        palette: true,
        pointer: "The row's ⋯ menu: Pause or Resume",
        help: "Pause or resume the focused scheduled transaction",
    },
    Spec {
        id: C::EndSchedule,
        group: Group::Page,
        name: "End scheduled transaction",
        keys: &[],
        context: SHELL,
        palette: true,
        pointer: "The row's ⋯ menu: End…",
        help: "End the focused scheduled transaction (asks first)",
    },
    Spec {
        id: C::DetectNow,
        group: Group::Page,
        name: "Detect now",
        keys: &[],
        context: SHELL,
        palette: true,
        pointer: "The page header's Detect now button",
        help: "Look for new recurring transactions (suggestions go to Needs attention)",
    },
    // The account page's chart folds, so the register below it has the window (#50, L55).
    Spec {
        id: C::ToggleChart,
        group: Group::Page,
        name: "Show or hide the chart",
        keys: &["g"],
        context: NOT_TYPING,
        palette: true,
        pointer: "The account page header's Show chart or Hide chart button",
        help: "Show or hide the account's balance chart (the choice is remembered)",
    },
    // The household's favorites (server #1580, L122).
    Spec {
        id: C::ToggleFavorite,
        group: Group::Page,
        name: "Add to or remove from favorites",
        keys: &["f"],
        context: NOT_TYPING,
        palette: true,
        pointer: "The star after the account's name in the account page header",
        help: "Make the account a favorite, first in its group, or stop, on an account's page",
    },
    Spec {
        id: C::SyncNow,
        group: Group::Page,
        name: "Sync now",
        keys: &[],
        context: SHELL,
        palette: true,
        pointer: "The page header's Sync now button",
        help: "Sync now, on pages that have it",
    },
    // The account page's menu, reached from the palette too (L82).
    Spec {
        id: C::AccountOptions,
        group: Group::Page,
        name: "Account options…",
        keys: &[],
        context: SHELL,
        palette: true,
        pointer: "The account page header's Account options button",
        help: "Account options, on an account's page",
    },
    Spec {
        id: C::Reconcile,
        group: Group::Page,
        name: "Reconcile…",
        keys: &[],
        context: SHELL,
        palette: true,
        pointer: "The account page header's Account options, then Reconcile",
        help: "Reconcile the account to its online balance or a statement, on an account's page",
    },
    // The standard desktop key for Rename (§17.4), on an account's page.
    Spec {
        id: C::RenameAccount,
        group: Group::Page,
        name: "Rename account…",
        keys: &["f2"],
        context: NOT_TYPING,
        palette: true,
        pointer: "The account page header's Account options, then Rename",
        help: "Rename the account, on an account's page",
    },
    // A loan's or an asset's main action (P2, L91).
    Spec {
        id: C::RecordBalance,
        group: Group::Page,
        name: "Record balance or value…",
        keys: &["r"],
        context: NOT_TYPING,
        palette: true,
        pointer: "The Record balance or Record value button in a loan's or an asset's card",
        help: "Record a loan's balance or an asset's value, on its page",
    },
    // Investments' sheets and export (L96–L98), from the palette.
    Spec {
        id: C::WhatIfSell,
        group: Group::Page,
        name: "What if I sell…",
        keys: &[],
        context: SHELL,
        palette: true,
        pointer: "Tax's What if I sell…, a holding's ⋯, or a holding row's ⋯",
        help: "Estimate a sale: its proceeds, gain and tax term, on Investments",
    },
    Spec {
        id: C::SetTarget,
        group: Group::Page,
        name: "Set a target…",
        keys: &[],
        context: SHELL,
        palette: true,
        pointer: "Allocation's Set a target…",
        help: "Set the target mix of asset classes, on Investments' Allocation",
    },
    Spec {
        id: C::ExportSales,
        group: Group::Page,
        name: "Export sales…",
        keys: &[],
        context: SHELL,
        palette: true,
        pointer: "Tax's Export sales…",
        help: "Save the year's sales as a CSV file, on Investments' Tax",
    },
    // ---- App -----------------------------------------------------------------------------------
    Spec {
        id: C::OpenPalette,
        group: Group::App,
        name: "Command palette",
        keys: &["ctrl-k"],
        context: SHELL,
        palette: false,
        pointer: "Sidebar: Commands button",
        help: "Command palette: every command by name",
    },
    Spec {
        id: C::ShowKeys,
        group: Group::App,
        name: "All keys",
        keys: &["?", "f1"],
        context: NOT_TYPING,
        palette: true,
        pointer: "Status line: All keys button",
        help: "All keys (this list)",
    },
    Spec {
        id: C::Dismiss,
        group: Group::App,
        name: "Close",
        keys: &["escape"],
        context: SHELL,
        palette: false,
        pointer: "The popover's Close button; click outside it",
        help: "Close the topmost popover, cancel pick mode, close the agent panel lying over the page",
    },
    // Native apps only (the web app's logs are the server's): DESIGN.md §13, L32.
    Spec {
        id: C::CopyLogs,
        group: Group::App,
        name: "Copy logs",
        keys: &[],
        context: SHELL,
        palette: true,
        pointer: "Command palette: Copy logs",
        help: "Copy the app's logs, to paste into a bug report",
    },
    Spec {
        id: C::SignOut,
        group: Group::App,
        name: "Sign out",
        keys: &[],
        context: SHELL,
        palette: true,
        pointer: "Sidebar: your e-mail address, then Sign out",
        help: "Sign out of this server",
    },
    // Native apps only: a browser's sign-in always has the person's role (L113).
    Spec {
        id: C::SignInAgain,
        group: Group::App,
        name: "Sign in again…",
        keys: &[],
        context: SHELL,
        palette: true,
        pointer: "The notice where this device may not use your account's permissions: Sign in again…",
        help: "Sign this device out and in again, to let it use your account's permissions",
    },
    Spec {
        id: C::About,
        group: Group::App,
        name: "About Purser",
        keys: &[],
        context: SHELL,
        palette: true,
        pointer: "Sidebar: your e-mail address, then About Purser",
        help: "The app's version, licence, source and third-party notices",
    },
    Spec {
        id: C::Quit,
        group: Group::App,
        name: "Quit",
        keys: &["ctrl-q"],
        context: SHELL,
        palette: true,
        pointer: "The window's Close button",
        help: "Quit Purser",
    },
    // ---- Moving around ---------------------------------------------------------------------------
    Spec {
        id: C::SelectNext,
        group: Group::Move,
        name: "Next item",
        keys: &["j", "down"],
        context: LIST,
        palette: false,
        pointer: "Click the item",
        help: "Move the focus to the next row, item or chart day",
    },
    Spec {
        id: C::SelectPrev,
        group: Group::Move,
        name: "Previous item",
        keys: &["k", "up"],
        context: LIST,
        palette: false,
        pointer: "Click the item",
        help: "Move the focus to the previous row, item or chart day",
    },
    Spec {
        id: C::SelectFirst,
        group: Group::Move,
        name: "First item",
        keys: &["home"],
        context: LIST,
        palette: false,
        pointer: "Scroll to the top and click",
        help: "First row or item",
    },
    Spec {
        id: C::SelectLast,
        group: Group::Move,
        name: "Last item",
        keys: &["end"],
        context: LIST,
        palette: false,
        pointer: "Scroll to the end and click",
        help: "Last row or item",
    },
    Spec {
        id: C::SelectPageDown,
        group: Group::Move,
        name: "Page down",
        keys: &["pagedown"],
        context: LIST,
        palette: false,
        pointer: "Scroll",
        help: "One screen of rows down",
    },
    Spec {
        id: C::SelectPageUp,
        group: Group::Move,
        name: "Page up",
        keys: &["pageup"],
        context: LIST,
        palette: false,
        pointer: "Scroll",
        help: "One screen of rows up",
    },
    Spec {
        id: C::OpenItem,
        group: Group::Move,
        name: "Open",
        keys: &["enter"],
        context: LIST,
        palette: false,
        pointer: "Click the item",
        help: "Open the focused item; on a chart day, filter the register to that day",
    },
    // The desktop's menu keys and copy (DESIGN.md §17.4 "Menus and selection", L78).
    Spec {
        id: C::OpenMenu,
        group: Group::Move,
        name: "Open the menu",
        keys: &["menu", "shift-f10"],
        context: LIST,
        palette: false,
        pointer: "Right-click the row, or its ⋯ button",
        help: "The focused row's menu, as its ⋯ button or a right-click",
    },
    Spec {
        id: C::CopyRows,
        group: Group::Move,
        name: "Copy rows",
        keys: &["ctrl-c"],
        context: LIST_NOT_TYPING,
        palette: false,
        pointer: "The row's menu: Copy",
        help: "Copy the selected rows (or the focused row) as tab-separated text",
    },
    Spec {
        id: C::ExtendNext,
        group: Group::Move,
        name: "Add the next row",
        keys: &["shift-j"],
        context: LIST,
        palette: false,
        pointer: "Shift-click a row",
        help: "Add rows to the selection (up to 20)",
    },
    Spec {
        id: C::ExtendPrev,
        group: Group::Move,
        name: "Add the previous row",
        keys: &["shift-k"],
        context: LIST,
        palette: false,
        pointer: "Shift-click a row",
        help: "Add rows to the selection, upward (up to 20)",
    },
    Spec {
        id: C::SelectAll,
        group: Group::Move,
        name: "Select All",
        keys: &["ctrl-a"],
        context: LIST,
        palette: false,
        pointer: "Select All, beside how many rows are selected",
        help: "Select every transaction the filters match, on a register, Transactions and Search",
    },
    Spec {
        id: C::ItemAction,
        group: Group::Move,
        name: "Item action",
        keys: &["1", "2", "3", "4", "5", "6", "7", "8", "9"],
        context: LIST_NOT_TYPING,
        palette: false,
        pointer: "The item's buttons",
        help: "The focused item's actions by number (1 is its first button), on Needs attention",
    },
    Spec {
        id: C::Send,
        group: Group::Move,
        name: "Send",
        keys: &["ctrl-enter"],
        context: INPUT,
        palette: false,
        pointer: "The Send button",
        help: "Send (Ask popover, follow-up)",
    },
    Spec {
        id: C::FocusNext,
        group: Group::Move,
        name: "Next control",
        keys: &["tab"],
        context: SHELL,
        palette: false,
        pointer: "Click the control",
        help: "Next control or region",
    },
    Spec {
        id: C::FocusPrev,
        group: Group::Move,
        name: "Previous control",
        keys: &["shift-tab"],
        context: SHELL,
        palette: false,
        pointer: "Click the control",
        help: "Previous control or region",
    },
    Spec {
        id: C::WidenPanel,
        group: Group::Move,
        name: "Widen the agent panel",
        keys: &["left"],
        context: PANEL_SEPARATOR,
        palette: false,
        pointer: "Drag the panel's edge",
        help: "On the agent panel's edge: widen the panel",
    },
    Spec {
        id: C::NarrowPanel,
        group: Group::Move,
        name: "Narrow the agent panel",
        keys: &["right"],
        context: PANEL_SEPARATOR,
        palette: false,
        pointer: "Drag the panel's edge",
        help: "On the agent panel's edge: narrow the panel",
    },
    Spec {
        id: C::NextDay,
        group: Group::Move,
        name: "Next day",
        keys: &["right"],
        context: CHART,
        palette: false,
        pointer: "Point at the day on the chart",
        help: "On a chart: the next day (or bar)",
    },
    Spec {
        id: C::PrevDay,
        group: Group::Move,
        name: "Previous day",
        keys: &["left"],
        context: CHART,
        palette: false,
        pointer: "Point at the day on the chart",
        help: "On a chart: the previous day (or bar)",
    },
    // The balance projection's scheduled days (#36, purser decision 379; the web's keys).
    Spec {
        id: C::NextScheduled,
        group: Group::Move,
        name: "Next scheduled day",
        keys: &["]"],
        context: CHART,
        palette: false,
        pointer: "Point at the day's mark under the chart",
        help: "On a balance forecast: the next day with scheduled transactions",
    },
    Spec {
        id: C::PrevScheduled,
        group: Group::Move,
        name: "Previous scheduled day",
        keys: &["["],
        context: CHART,
        palette: false,
        pointer: "Point at the day's mark under the chart",
        help: "On a balance forecast: the previous day with scheduled transactions",
    },
    // Rows that open in place and a report's period (issue #81, L75).
    Spec {
        id: C::ExpandItem,
        group: Group::Move,
        name: "Open in place",
        keys: &["right"],
        context: TREE,
        palette: false,
        pointer: "The row's ▸",
        help: "In a table whose rows open in place (Spending's categories): show the row's own rows",
    },
    Spec {
        id: C::CollapseItem,
        group: Group::Move,
        name: "Close in place",
        keys: &["left"],
        context: TREE,
        palette: false,
        pointer: "The row's ▾",
        help: "In a table whose rows open in place: hide the row's own rows, or go to its parent",
    },
    Spec {
        id: C::PrevPeriod,
        group: Group::Page,
        name: "Previous period",
        keys: &["["],
        context: PERIOD_NOT_TYPING,
        palette: true,
        pointer: "A month's bar, or Custom dates",
        help: "On Spending: the period before this one, of the same length",
    },
    Spec {
        id: C::NextPeriod,
        group: Group::Page,
        name: "Next period",
        keys: &["]"],
        context: PERIOD_NOT_TYPING,
        palette: true,
        pointer: "A month's bar, or Custom dates",
        help: "On Spending: the period after this one, up to today",
    },
];

/// The registry entry for `id`.
pub fn spec(id: CommandId) -> &'static Spec {
    COMMANDS
        .iter()
        .find(|s| s.id == id)
        .expect("every CommandId has a Spec (checked by the registry tests)")
}

/// The GPUI action for `id`.
pub fn action(id: CommandId) -> Box<dyn Action> {
    match id {
        C::GoToOverview => Box::new(GoToOverview),
        C::GoToNeedsAttention => Box::new(GoToNeedsAttention),
        C::GoToBillsAndIncome => Box::new(GoToBillsAndIncome),
        C::GoToTransactions => Box::new(GoToTransactions),
        C::GoToSpending => Box::new(GoToSpending),
        C::GoToInvestments => Box::new(GoToInvestments),
        C::GoToBudgets => Box::new(GoToBudgets),
        C::GoToImport => Box::new(GoToImport),
        C::GoToSettings => Box::new(GoToSettings),
        C::GoToAccounts => Box::new(GoToAccounts),
        C::SearchEveryAccount => Box::new(SearchEveryAccount),
        C::Ask => Box::new(Ask),
        C::HaveChange => Box::new(HaveChange),
        C::AskAboutPage => Box::new(AskAboutPage),
        C::ToggleAgentPanel => Box::new(ToggleAgentPanel),
        C::Search => Box::new(Search),
        C::AddItem => Box::new(AddItem),
        C::SyncNow => Box::new(SyncNow),
        C::OpenPalette => Box::new(OpenPalette),
        C::ShowKeys => Box::new(ShowKeys),
        C::Dismiss => Box::new(Dismiss),
        C::CopyLogs => Box::new(CopyLogs),
        C::SignOut => Box::new(SignOut),
        C::SignInAgain => Box::new(SignInAgain),
        C::SelectNext => Box::new(SelectNext),
        C::SelectPrev => Box::new(SelectPrev),
        C::SelectFirst => Box::new(SelectFirst),
        C::SelectLast => Box::new(SelectLast),
        C::SelectPageDown => Box::new(SelectPageDown),
        C::SelectPageUp => Box::new(SelectPageUp),
        C::OpenItem => Box::new(OpenItem),
        C::ExtendNext => Box::new(ExtendNext),
        C::SelectAll => Box::new(SelectAll),
        C::ExtendPrev => Box::new(ExtendPrev),
        C::ItemAction => Box::new(ItemAction(1)),
        C::Send => Box::new(Send),
        C::FocusNext => Box::new(FocusNext),
        C::FocusPrev => Box::new(FocusPrev),
        C::WidenPanel => Box::new(WidenPanel),
        C::NarrowPanel => Box::new(NarrowPanel),
        C::NextDay => Box::new(NextDay),
        C::PrevDay => Box::new(PrevDay),
        C::NextScheduled => Box::new(NextScheduled),
        C::PrevScheduled => Box::new(PrevScheduled),
        C::ShowOccurrences => Box::new(ShowOccurrences),
        C::EditItem => Box::new(EditItem),
        C::PauseResume => Box::new(PauseResume),
        C::EndSchedule => Box::new(EndSchedule),
        C::DetectNow => Box::new(DetectNow),
        C::ToggleChart => Box::new(ToggleChart),
        C::ToggleFavorite => Box::new(ToggleFavorite),
        C::ExpandItem => Box::new(ExpandItem),
        C::CollapseItem => Box::new(CollapseItem),
        C::PrevPeriod => Box::new(PrevPeriod),
        C::NextPeriod => Box::new(NextPeriod),
        C::OpenMenu => Box::new(OpenMenu),
        C::CopyRows => Box::new(CopyRows),
        C::GoBack => Box::new(GoBack),
        C::GoForward => Box::new(GoForward),
        C::GoToSettingsSection => Box::new(GoToSettingsSection(String::new())),
        C::AddAccount => Box::new(AddAccount),
        C::AddAsset => Box::new(AddAsset),
        C::AccountOptions => Box::new(AccountOptions),
        C::Reconcile => Box::new(Reconcile),
        C::RenameAccount => Box::new(RenameAccount),
        C::RecordBalance => Box::new(RecordBalance),
        C::WhatIfSell => Box::new(WhatIfSell),
        C::SetTarget => Box::new(SetTarget),
        C::ExportSales => Box::new(ExportSales),
        C::YourAccount => Box::new(YourAccount),
        C::About => Box::new(About),
        C::Quit => Box::new(Quit),
    }
}

/// Every key binding in the registry, for `cx.bind_keys` at start-up.
pub fn key_bindings(cx: &App) -> Vec<KeyBinding> {
    COMMANDS
        .iter()
        .flat_map(|s| {
            let parse = |context: &str| {
                let p = KeyBindingContextPredicate::parse(context)
                    .unwrap_or_else(|e| panic!("bad key context {context:?}: {e}"));
                Rc::new(p)
            };
            let anywhere = parse(s.context);
            // A key that types a character is text while a field in the list has the focus.
            let not_typing = parse(&format!("({}) && !Input", s.context));
            s.keys.iter().map(move |k| {
                let types = k.strip_prefix("shift-").unwrap_or(k).chars().count() == 1;
                let predicate = if types { &not_typing } else { &anywhere };
                // The number keys share one command; each carries its own number.
                let action = match (s.id, k.parse::<usize>()) {
                    (C::ItemAction, Ok(n)) => Box::new(ItemAction(n)) as Box<dyn Action>,
                    _ => s.action(),
                };
                KeyBinding::load(k, action, Some(predicate.clone()), false, None, cx)
                    .unwrap_or_else(|e| panic!("bad keystroke {k:?} for {:?}: {e}", s.id))
            })
        })
        .collect()
}

/// One GPUI keystroke as people read it: `ctrl-k` → `Ctrl+K`, `shift-j` → `Shift+J`,
/// `escape` → `Esc`.
pub fn display_key(k: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut rest = k;
    for (prefix, word) in [
        ("ctrl-", "Ctrl"),
        ("alt-", "Alt"),
        ("shift-", "Shift"),
        ("super-", "Super"),
    ] {
        if let Some(r) = rest.strip_prefix(prefix) {
            parts.push(word.into());
            rest = r;
        }
    }
    let key = match rest {
        "escape" => "Esc".to_string(),
        "enter" => "Enter".into(),
        "tab" => "Tab".into(),
        "up" => "↑".into(),
        "down" => "↓".into(),
        "left" => "←".into(),
        "right" => "→".into(),
        "home" => "Home".into(),
        "end" => "End".into(),
        "pageup" => "Page Up".into(),
        "pagedown" => "Page Down".into(),
        "space" => "Space".into(),
        "f1" => "F1".into(),
        k if k.chars().count() == 1 && !parts.is_empty() => k.to_uppercase(),
        k => k.to_string(),
    };
    parts.push(key);
    parts.join("+")
}

/// All of a command's keys, as the key list shows them (`j`, `↓`).
pub fn display_keys(keys: &[&str]) -> String {
    keys.iter()
        .map(|k| display_key(k))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The `aria-keyshortcuts` value for a command's keys (WAI-ARIA names: `Control+K`).
pub fn aria_keys(keys: &[&str]) -> String {
    keys.iter()
        .map(|k| {
            let mut out = Vec::new();
            let mut rest = *k;
            for (prefix, word) in [
                ("ctrl-", "Control"),
                ("alt-", "Alt"),
                ("shift-", "Shift"),
                ("super-", "Meta"),
            ] {
                if let Some(r) = rest.strip_prefix(prefix) {
                    out.push(word.to_string());
                    rest = r;
                }
            }
            out.push(match rest {
                "escape" => "Escape".to_string(),
                "enter" => "Enter".into(),
                "tab" => "Tab".into(),
                "up" => "ArrowUp".into(),
                "down" => "ArrowDown".into(),
                "left" => "ArrowLeft".into(),
                "right" => "ArrowRight".into(),
                "home" => "Home".into(),
                "end" => "End".into(),
                "pageup" => "PageUp".into(),
                "pagedown" => "PageDown".into(),
                "?" => "Shift+?".into(),
                "f1" => "F1".into(),
                k if k.chars().count() == 1 => k.to_uppercase(),
                k => k.to_string(),
            });
            out.join("+")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The command a GPUI action stands for, if it is one of ours.
pub fn id_of(action: &dyn Action) -> Option<CommandId> {
    if action.as_any().downcast_ref::<ItemAction>().is_some() {
        return Some(C::ItemAction);
    }
    if action
        .as_any()
        .downcast_ref::<GoToSettingsSection>()
        .is_some()
    {
        return Some(C::GoToSettingsSection);
    }
    COMMANDS
        .iter()
        .find(|s| s.action().partial_eq(action))
        .map(|s| s.id)
}
