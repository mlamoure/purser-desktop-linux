//! The Agent Purser UI integration (server #1266, DESIGN.md §1): the person asks their own agent
//! about what they are looking at, or has it change something, and sees the answers and changes
//! live. The app never talks to the agent; it reads and writes the person's server's
//! `/agent-requests…` routes, and the agent works the same queue with its own token.
//!
//! UI-free, tested without a display:
//!
//! - [`api`]: the server's request, thread, summary and change shapes, and the routes.
//! - [`backend`]: where reads and writes go (the server over HTTPS, or [`fake`]).
//! - [`fake`]: an in-memory server with a scripted agent, for synthetic data and tests.
//! - [`words`]: every sentence the integration shows, shared by the views and the tests.
//! - [`markdown`]: the limited Markdown subset answers use.
//! - [`time`]: the server's timestamps and relative words.
//!
//! Rows an agent's change request names glow through the live client's `live::glow` (#5).
//!
//! GPUI:
//!
//! - [`store`]: the [`store::AgentStore`] entity every agent view reads.
//! - The views live in `shell/`: the agent group (`agent_bar`), the Ask popover (`ask`), the
//!   cards and popovers (`agent_cards`) and the docked panel (`agent_panel`).

pub mod api;
pub mod backend;
pub mod fake;
pub mod markdown;
pub mod store;
pub mod time;
pub mod words;
