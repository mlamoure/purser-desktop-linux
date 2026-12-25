//! Event history: the event feed (a read-scope endpoint, independent of managing webhooks), read
//! fifty at a time, oldest first, with an event's payload opening in place.
use super::*;
use crate::{
    appearance::{hsla, tokens},
    kit::{
        controls,
        date_field::{DateField, DateFieldEvent},
        field::{Field, Opt, tag},
        table::{Column, Row, Table},
    },
    pages::access::rows::{help, section},
    ui::{self, PressExt as _},
};
use gpui::{AnyElement, Div, div, rems};
use gpui_component::input::Input as TextInput;
use std::rc::Rc;

const LIMIT: usize = 50;

pub(super) struct Replay {
    kind: Choice,
    since: Entity<DateField>,
    after_id: Entity<InputState>,
    pub rows: Vec<Value>,
    pub loaded: bool,
    pub has_more: bool,
    pub expanded: BTreeSet<usize>,
    applied: [String; 3],
}

/// The feed's address: the type, the day after which (its start, in the desktop's time zone),
/// and the event after which to resume.
fn feed_url(filters: &[String; 3], cursor: Option<&str>) -> String {
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    query.append_pair("limit", &LIMIT.to_string());
    for (k, v) in [
        ("type", filters[0].as_str()),
        ("since", filters[1].as_str()),
        ("since_id", cursor.unwrap_or(&filters[2])),
    ] {
        if !v.is_empty() {
            query.append_pair(k, v);
        }
    }
    format!("/events?{}", query.finish())
}

/// The start of `day` (`YYYY-MM-DD`) in the desktop's time zone, as the feed's `since` wants it.
fn start_of(day: &str) -> String {
    use chrono::TimeZone as _;
    let Some((y, m, d)) = crate::kit::values::ymd(day) else {
        return String::new();
    };
    chrono::Local
        .with_ymd_and_hms(y, m, d, 0, 0, 0)
        .earliest()
        .map(|t| t.to_rfc3339())
        .unwrap_or_default()
}

impl EventsPage {
    pub(super) fn open_replay(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(w, cx);
        self.banner = None;
        let mut options = vec![Opt::new("", "Every event type")];
        options.extend(
            list(self.data(TYPES))
                .iter()
                .map(|t| Opt::new(text(t, "type"), text(t, "type").to_string())),
        );
        let today = crate::bills::dates::today();
        let since = cx.new(|cx| DateField::new("After", None, &today, w, cx));
        cx.subscribe(&since, |_, _, _: &DateFieldEvent, cx| cx.notify())
            .detach();
        self.replay = Some(Replay {
            kind: Choice::new(options, "", true, w, cx, |_, _, _, cx| cx.notify()),
            since,
            after_id: cx.new(|cx| InputState::new(w, cx).placeholder("An event's ID")),
            rows: vec![],
            loaded: false,
            has_more: false,
            expanded: BTreeSet::new(),
            applied: Default::default(),
        });
        cx.notify();
    }

    pub(super) fn read_events(&mut self, append: bool, cx: &mut Context<Self>) {
        let Some(api) = self.state.read(cx).api.clone() else {
            return;
        };
        let Some(replay) = self.replay.as_mut() else {
            return;
        };
        if !append {
            let since = match replay.since.read(cx).current(cx) {
                Ok(day) => day.map(|d| start_of(&d)).unwrap_or_default(),
                Err(e) => {
                    self.banner = Some((crate::kit::notice::Kind::Error, e, String::new()));
                    cx.notify();
                    return;
                }
            };
            replay.applied = [
                replay.kind.value(cx).unwrap_or_default(),
                since,
                replay.after_id.read(cx).value().trim().to_string(),
            ];
            replay.rows.clear();
            replay.expanded.clear();
            replay.has_more = false;
            replay.loaded = false;
        }
        let cursor = replay.rows.last().and_then(|e| e["id"].as_str());
        let url = feed_url(&replay.applied, cursor);
        self.busy = true;
        let generation = self.generation;
        let rx = crate::net::spawn(async move { api.get_json::<Vec<Value>>(&url).await });
        cx.spawn(async move |this, cx| {
            let result = rx
                .recv()
                .await
                .unwrap_or_else(|e| Err(NetError::Other(e.to_string())));
            this.update(cx, |p, cx| {
                p.busy = false;
                if p.generation != generation {
                    return;
                }
                match result {
                    Ok(rows) => {
                        if let Some(r) = &mut p.replay {
                            r.has_more = rows.len() == LIMIT
                                && rows.last().is_some_and(|v| v["id"].is_string());
                            r.loaded = true;
                            r.rows.extend(rows)
                        }
                    }
                    Err(e) => p.failure(e, cx),
                }
                cx.notify()
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(super) fn replay_panel(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let Some(replay) = &self.replay else {
            return div();
        };
        let t = tokens(cx);
        let now = crate::agent::time::now();
        let mut rows = Vec::new();
        for (ix, event) in replay.rows.iter().enumerate() {
            let open = replay.expanded.contains(&ix);
            let entity = format!(
                "{} {}",
                text(event, "entity_type"),
                text(event, "entity_id")
            );
            let toggle = Rc::new(ui::pressed(cx, move |this: &mut Self, _, cx| {
                if let Some(r) = &mut this.replay
                    && !r.expanded.remove(&ix)
                {
                    r.expanded.insert(ix);
                }
                cx.notify();
            }));
            rows.push(
                Row::item(
                    format!("e{ix}"),
                    format!("{}, {}", text(event, "type"), entity),
                )
                .open(Some(open))
                .cell(crate::pages::access::words_clock(event["at"].as_str(), now))
                .cell(text(event, "type").to_string())
                .cell(div().overflow_hidden().text_ellipsis().child(entity))
                .on_toggle(toggle.clone())
                .on_press(toggle),
            );
            if open {
                for key in ["payload", "correction"] {
                    for (name, value) in event[key].as_object().into_iter().flatten() {
                        let shown = match value {
                            Value::String(s) => s.clone(),
                            other => other.to_string(),
                        };
                        rows.push(
                            Row::item(format!("e{ix}-{key}-{name}"), format!("{name}: {shown}"))
                                .depth(1)
                                .cell(div().text_color(hsla(t.text_secondary)).child(
                                    if key == "correction" {
                                        format!("correction · {name}")
                                    } else {
                                        name.clone()
                                    },
                                ))
                                .cell(div().whitespace_normal().child(shown))
                                .cell(""),
                        );
                    }
                }
                if !list(&event["undeclared"]).is_empty() {
                    rows.push(
                        Row::item(
                            format!("e{ix}-withheld"),
                            "Purser withheld undeclared fields from this event.",
                        )
                        .depth(1)
                        .cell(help(
                            "Purser withheld undeclared fields from this event.",
                            cx,
                        ))
                        .cell("")
                        .cell(""),
                    );
                }
            }
        }
        let table: AnyElement = Table::new(
            "event-history",
            "Event history",
            vec![
                Column::words("at", "When", rems(12.)),
                Column::words("type", "Event", rems(14.)),
                Column::fill("entity", "About"),
            ],
        )
        .rows(rows)
        .end_width(rems(0.))
        .empty(if replay.loaded {
            "No events match."
        } else {
            "Choose the events to read, then press Read events."
        })
        .render(window, cx)
        .into_any_element();
        let mut d = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(section("history-title", "Event history").flex_1())
                    .child(tag(
                        "replay-close",
                        controls::button(
                            "replay-close",
                            "Back to Events",
                            controls::Kind::Standard,
                        )
                        .on_press(ui::pressed(cx, |this, _, cx| {
                            this.replay = None;
                            cx.notify();
                        })),
                    )),
            )
            .child(help("Events appear oldest first, fifty at a time.", cx))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .gap_3()
                    .child(
                        div().w(rems(16.)).child(
                            Field::new("replay-type", "Event type").child(replay.kind.element(
                                "replay-type-select",
                                "Event type",
                                false,
                            )),
                        ),
                    )
                    .child(
                        div().w(rems(12.)).child(
                            Field::new("replay-since", "After")
                                .optional()
                                .child(replay.since.clone()),
                        ),
                    )
                    .child(
                        div().w(rems(14.)).child(
                            Field::new("replay-after", "After event ID")
                                .optional()
                                .child(
                                    tag(
                                        "replay-after-input",
                                        TextInput::new(&replay.after_id)
                                            .aria_label("After event ID"),
                                    )
                                    .w_full(),
                                ),
                        ),
                    )
                    .child(tag(
                        "replay-run",
                        controls::button("replay-run", "Read events", controls::Kind::Standard)
                            .on_press(ui::pressed(cx, |this, _, cx| this.read_events(false, cx))),
                    )),
            )
            .child(table);
        if replay.has_more {
            d = d.child(
                div().flex().child(tag(
                    "replay-more",
                    controls::button(
                        "replay-more",
                        "Read the next fifty",
                        controls::Kind::Standard,
                    )
                    .on_press(ui::pressed(cx, |this, _, cx| this.read_events(true, cx))),
                )),
            );
        } else if replay.loaded {
            d = d.child(help(format!("{} matching events.", replay.rows.len()), cx));
        }
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn event_cursor_uses_id_to_keep_same_timestamp_siblings() {
        let q = [
            "test&type".into(),
            "2026-01-01T00:00:00+03:00".into(),
            "initial".into(),
        ];
        assert!(feed_url(&q, None).ends_with("since_id=initial"));
        assert_eq!(
            feed_url(&q, Some("next")),
            "/events?limit=50&type=test%26type&since=2026-01-01T00%3A00%3A00%2B03%3A00&since_id=next"
        );
    }
}
