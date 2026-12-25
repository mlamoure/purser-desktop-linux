//! Purser for Linux: a native desktop window onto the person's own Purser server and their own
//! agent (DESIGN.md §1). This crate is the whole app: the binary in `main.rs` only starts GPUI and
//! opens the window.
//!
//! # Module map (DESIGN.md §16)
//!
//! UI-free logic, tested without a display:
//!
//! - [`commands`]: the **command registry**, the one table of every action: its shared name
//!   (server #1334), its keys, its key context, whether the palette lists it, and its pointer
//!   path. The keymap, the command palette, the `?` key list, the status line's key hints and the
//!   accessible key shortcuts are all built from it.
//! - [`nav`]: where the app can go ([`nav::Route`]) and the back/forward history.
//! - [`model`]: what the shell shows about the session (server line, account groups with
//!   subtotals, the Needs attention count).
//! - [`theme`]: Purser's semantic colour tokens, their sources (Omarchy, the Settings portal,
//!   the fallback) and the contrast rules. [`fonts`]: which font the desktop uses.
//! - [`money`], [`data`]: decimal-string money and register rows. [`splits`]: a split row's
//!   words and the grouped split card (decision 210) the register and the Overview show. [`accounts`]: the Accounts
//!   list's groups, investment sub-groups, subtotals, Sync now words and live-balance glow.
//! - Connecting and signing in (DESIGN.md §3): [`auth`] (the link or address, PKCE, the
//!   loopback redirect), [`tls`] (the pinned-CA verifier, system trust), [`net`] (discovery,
//!   the token endpoint, reads), [`grant`] (the signed-in device: refresh one at a time, 401
//!   retry, the credential the `/live` socket follows), [`secrets`] (the keyring),
//!   [`pairing`] (the paired server), [`connect`] (the Connect screen's steps and words),
//!   [`version`] (the server version window), [`instance`] (one app; links reach it).
//! - [`attention`]: Needs attention (issue #10): the server's attention reads and writes, every
//!   sentence the page says, and the page's state machine ([`attention::model::Model`]), plus
//!   an in-memory stand-in for synthetic data.
//! - [`bench`]: frame timing for the 50,000-row scroll.
//! - [`charts`]: the chart kit: the server's chart reads, what each chart says (summary, hover
//!   card, steps) and, as GPUI views, how it is drawn. Every chart lives here (DESIGN.md §9).
//! - [`live`]: live updates over the `/live` socket: protocol, subscriptions, reconnect and the
//!   polling fallback, the register merge and the glow of changed rows; [`live::LiveHub`] is
//!   the app-wide entity views subscribe through.
//! - [`overview`]: the Overview (issue #9): its reads, every sentence it says and synthetic
//!   answers; its charts are the chart kit's and its Needs attention card the attention model's.
//! - [`totals`]: what a selection of transactions adds up to (server #1590): the request, the
//!   server's answer and the words; `pages::selection_total` asks and draws.
//! - [`payees`]: completing a payee as it is typed (server #1591): the read and where a form
//!   reads it from; the field is `kit::payee_field`.
//! - [`search`]: Search every account (issue #37): the web's transaction search read, a row
//!   read across every account, and the page's words.
//!
//! GPUI views:
//!
//! - [`appearance`]: the app-wide [`appearance::Appearance`] global (current theme + font), fed by
//!   the desktop watchers in [`desktop`]. Views read colours only through it.
//! - [`shell`]: the window: chrome, sidebar, agent bar, page area, docked agent panel slot,
//!   status line, and the overlays (command palette, `?` key list).
//! - [`pages`]: one view per page behind the [`pages::Page`] trait. `pages/mod.rs` documents how
//!   to add one.
//! - [`ui`]: small shared widgets (buttons, key caps, headings) that keep focus rings and
//!   accessible names consistent.
//! - [`report`]: the app's event log (JSON lines) that the desktop suite reads as evidence.

pub mod accounts;
pub mod agent;
pub mod appearance;
pub mod attention;
pub mod auth;
pub mod bench;
pub mod bills;
pub mod charts;
pub mod commands;
pub mod config;
pub mod connect;
pub mod data;
pub mod desktop;
pub mod fonts;
pub mod grant;
pub mod instance;
pub mod kit;
pub mod live;
pub mod model;
pub mod money;
pub mod nav;
pub mod net;
pub mod overview;
pub mod pages;
pub mod pairing;
pub mod payees;
pub mod reads;
pub mod register;
pub mod report;
pub mod search;
pub mod secrets;
pub mod shell;
pub mod splits;
pub mod theme;
pub mod tls;
pub mod totals;
pub mod ui;
/// The server-version window (DESIGN.md §12): `purser-release`'s, shared with the packages.
pub use purser_release::version;

/// The binary's name and the Wayland app ID / X11 WM_CLASS (`io.github.mlamoure.Purser`), shared
/// with the packages: they live in `purser-release`, whose tests keep the desktop file, the
/// metainfo and the Flatpak manifest in step with them.
pub use purser_release::{APP_ID, BINARY};
