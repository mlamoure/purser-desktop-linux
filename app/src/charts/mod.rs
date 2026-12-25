//! The chart kit (DESIGN.md §9, L13): every chart in the app is drawn here, from the server's
//! chart reads (purser #1333). No view draws a chart outside this module, and the app computes
//! no chart figure: points, extremes, markers, alerts and tile values are the read's.
//!
//! - [`read`]: the four reads as the app receives them (money as validated decimal strings).
//! - [`source`]: what to ask for ([`source::Request`]), the fetch (with the forecast's 503
//!   retry), and the synthetic answers used without a server.
//! - [`model`]: what a chart says, UI-free: keyboard steps, the hover card (one layout for all
//!   charts), the one-line summary, tiles and notes. [`words`]: the vocabulary as words.
//! - [`axis`]: the value axis (the read's high and low, and one round step between).
//! - [`geometry`]: pixel positions on `gpui-component`'s plot scales (exact decimals).
//! - [`draw`]: the plots on `gpui-component`'s plot layer, with GPUI paths for the dashed
//!   forecast, the estimate band and the below-zero colouring.
//! - [`view`]: [`ChartView`], the chart a page embeds: loading, range switches, keyboard,
//!   pointer, the screen reader's summary and point, and the agent anchor.
//!
//! # Putting a chart on a page
//!
//! ```ignore
//! let chart = cx.new(|cx| ChartView::new(Request::NetWorth { range: None }, state.clone(), cx));
//! cx.subscribe(&chart, |page, _, ChartEvent::Opened(opened), cx| { /* filter, navigate */ }).detach();
//! // render: .child(chart.clone()); anchor: chart.read(cx).anchor(window, cx)
//! ```

pub mod axis;
pub mod draw;
pub mod equity;
pub mod geometry;
pub mod investments;
pub mod model;
pub mod payoff;
pub mod read;
pub mod source;
pub mod view;
pub mod words;

pub use investments::allocation_bar;
pub use model::{Chart, Opened};
pub use source::Request;
pub use view::{ChartEvent, ChartView};
