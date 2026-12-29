//! Each read lives exactly as long as its report filters. Replacing a watch
//! invalidates late responses, including those from a previous sign-in.
use crate::{
    kit::notice::{self, Notice},
    net::NetError,
    reads,
    shell::state::AppState,
    ui::{self, PressExt as _},
};
use gpui::{Context, Div, Entity, Window, div, prelude::*};
use gpui_component::button::Button;
use serde_json::Value;
use std::{collections::HashMap, rc::Rc};

pub fn row() -> Div {
    div().flex().flex_wrap().items_center().gap_2()
}
pub fn button<T: 'static>(
    id: impl Into<String>,
    label: impl Into<String>,
    cx: &mut Context<T>,
    f: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
) -> Button {
    ui::button(id.into(), label.into()).on_press(ui::pressed(cx, f))
}
pub fn money(v: &Value) -> String {
    crate::kit::values::money(v.as_str(), "USD")
}
pub fn txt<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}
pub fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

/// Live reconnects can replace the read source without changing the person.
/// Discard drafts and identifiers only when a grant actually changes.
pub fn on_session_change<T: 'static>(
    state: &Entity<AppState>,
    cx: &mut Context<T>,
    reset: impl Fn(&mut T) + 'static,
) {
    let mut grant = state.read(cx).api.as_ref().map(std::sync::Arc::downgrade);
    cx.observe(state, move |p, state, cx| {
        let current = state.read(cx).api.as_ref().map(std::sync::Arc::downgrade);
        let changed = match (&grant, &current) {
            (Some(a), Some(b)) => !a.ptr_eq(b),
            (None, _) => false,
            _ => true,
        };
        grant = current;
        if changed {
            reset(p);
            cx.notify();
        }
    })
    .detach();
}

pub trait Report: Sized + 'static {
    fn reads(&mut self) -> &mut Data;
    fn changed(&mut self, key: &str, cx: &mut Context<Self>);
    fn chart_for_update(&self, _key: &str) -> Option<&Entity<crate::charts::ChartView>> {
        None
    }
}
#[derive(Default)]
pub struct Data {
    next: u64,
    subscriptions: HashMap<&'static str, (u64, reads::Watch)>,
    data: HashMap<&'static str, reads::Body>,
}
impl Data {
    pub fn get(&self, k: &str) -> &Value {
        self.data
            .get(k)
            .and_then(|r| r.as_ref().ok())
            .unwrap_or(&Value::Null)
    }
    /// What the page says about its failed reads, under `id`: `sentence` for each with the raw
    /// text, and once for all of them that the server cannot be reached.
    pub fn problems(&self, id: &str, sentence: &'static str) -> Vec<Notice> {
        let mut out = Vec::new();
        let mut unreachable = false;
        for e in self.data.values().filter_map(|r| r.as_ref().err()) {
            let (words, raw) = match e {
                NetError::Unreachable(_) if unreachable => continue,
                NetError::Unreachable(_) => {
                    unreachable = true;
                    notice::error_sentence(e)
                }
                _ => (sentence.to_string(), e.to_string()),
            };
            out.push(Notice::error(format!("{id}-{}", out.len()), words).details(raw));
        }
        out
    }
    /// Read `k`'s failure, if its last answer was one.
    pub fn error(&self, k: &str) -> Option<&NetError> {
        self.data.get(k).and_then(|r| r.as_ref().err())
    }
    /// Set read `k`'s answer, as the read would (tests).
    #[cfg(test)]
    pub fn answer(&mut self, k: &'static str, r: reads::Body) {
        self.data.insert(k, r);
    }
    /// Whether read `k` has answered, with a body or a failure.
    pub fn answered(&self, k: &str) -> bool {
        self.data.contains_key(k)
    }
    /// Whether read `k` was asked for (it may not have answered yet).
    pub fn watches(&self, k: &str) -> bool {
        self.subscriptions.contains_key(k)
    }
    pub fn remove(&mut self, k: &str) {
        self.subscriptions.remove(k);
        self.data.remove(k);
    }
    pub fn clear(&mut self) {
        self.subscriptions.clear();
        self.data.clear();
    }
    pub fn watch<T: Report>(&mut self, key: &'static str, path: &str, cx: &mut Context<T>) {
        self.remove(key);
        self.next += 1;
        let epoch = self.next;
        let weak = cx.entity().downgrade();
        let cb: reads::OnBody = Rc::new(move |r, cx| {
            weak.update(cx, |page, cx| {
                let data = page.reads();
                if data.subscriptions.get(key).map(|v| v.0) != Some(epoch) {
                    return;
                }
                // Charts fetch their initial data when constructed. Refresh them
                // only for subsequent server changes, never on identical polls.
                let updated = r.is_ok() && data.data.get(key).is_some_and(|old| old != &r);
                data.data.insert(key, r);
                if updated && let Some(chart) = page.chart_for_update(key) {
                    chart.update(cx, |chart, cx| chart.load(chart.request().clone(), cx));
                }
                page.changed(key, cx);
                cx.notify();
            })
            .ok();
        });
        if let Some(w) = reads::watch(path, cb, cx) {
            self.subscriptions.insert(key, (epoch, w));
        }
    }
}
