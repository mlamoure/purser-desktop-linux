//! The app's event log: one JSON object per line, appended to the file named by `PURSER_REPORT`.
//! The desktop suite reads it as evidence (theme applied, window chrome, page shown, command
//! run). Nothing is written when the variable is unset, and nothing ever leaves the machine.

use gpui::{App, Global};
use std::io::Write as _;
use std::path::PathBuf;

#[derive(Clone, Default)]
pub struct Report(Option<PathBuf>);

impl Global for Report {}

impl Report {
    pub fn new(path: Option<PathBuf>) -> Self {
        Report(path)
    }

    /// Whether events are written (`PURSER_REPORT` is set).
    pub fn enabled(&self) -> bool {
        self.0.is_some()
    }

    pub fn event(&self, event: &str, data: serde_json::Value) {
        let Some(path) = &self.0 else { return };
        let line = serde_json::json!({
            "t": std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs_f64())
                .unwrap_or(0.0),
            "event": event,
            "data": data,
        });
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = writeln!(f, "{line}");
        }
    }
}

/// Log an event through the app's [`Report`] global (a no-op before it is set).
pub fn event(cx: &App, event: &str, data: serde_json::Value) {
    if let Some(r) = cx.try_global::<Report>() {
        r.event(event, data);
    }
}

/// Whether the app writes its event log (`PURSER_REPORT` is set).
pub fn enabled(cx: &App) -> bool {
    cx.try_global::<Report>().is_some_and(Report::enabled)
}

/// [`event`] from an async task.
pub fn event_async(cx: &mut gpui::AsyncApp, name: &str, data: serde_json::Value) {
    cx.update(|cx| event(cx, name, data));
}
