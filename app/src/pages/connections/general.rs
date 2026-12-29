//! Settings › General (review findings G8, G9; the web's `pages/settings/General.tsx` and
//! `AttentionWindow.tsx`): the household time zone, how a bank row is matched to what Purser
//! already recorded, how far back uncategorized transactions count toward Needs attention, how
//! far ahead scheduled transactions are created, and the Grafana link. Each is a line with its value and the web's help; Change… (or Enter on the
//! line) opens the side sheet with its fields. Administrators only (`GET`/`PUT /config`).

use crate::commands::{EditItem, OpenItem, SelectFirst, SelectLast, SelectNext, SelectPrev};
use crate::kit::{
    self,
    field::{Choice, Field, Opt},
    notice::Notice,
    sheet::{Return, Sheet},
};
use crate::nav::Route;
use crate::pages::settings::{self, Line};
use crate::pages::spending::shared::{Data, Report, on_session_change};
use crate::pages::{Page, ViewState};
use crate::shell::{agent_panel::Anchor, state::AppState};
use crate::ui::{self, PressExt as _};
use gpui::{App, Context, Entity, FocusHandle, Focusable, Render, Window, div, prelude::*};
use gpui_component::input::{Input, InputState};
use reqwest::Method;
use serde_json::{Value, json};

/// The entry match window's range (decision 222).
const ENTRY_MATCH_MAX_DAYS: u32 = 14;
/// The range `PUT /config` accepts for `attention_uncategorized_days`.
const ATTENTION_DAYS: (u32, u32) = (1, 3650);
/// How far ahead scheduled transactions are created (purser#1674), and its range.
const SCHEDULE_DAYS_KEY: &str = "schedule_materialize_days";
const SCHEDULE_DAYS: (u32, u32) = (30, 365);

const TIME_ZONE_HELP: &str = "The household's time zone decides what \"today\" is: when a bill is \
    due or late, the week of upcoming bills, net worth for today, and when a price or a bank feed \
    is stale. The Purser UI also shows times (sign-ins, fetches, the audit log) in it. Scheduled \
    jobs keep running at their UTC times, and timestamps are stored in UTC.";
const MATCHING_TITLE: &str =
    "When a bank transaction arrives for something Purser already recorded";
const MATCHING_HELP: &str = "The other side of a transfer, a scheduled bill, a transaction you \
    entered by hand, a split entry. A match is certain when nothing else reads the bank transaction another way: for a transfer, the exact opposite amount with a transfer word or a rule; for a \
    scheduled bill, the payee, the date and an amount the schedule's own Amount setting allows \
    (the exact amount for a fixed bill unless you change it, any amount for an estimate); for a \
    transaction you entered by hand, exactly its amount inside the days set below, when the entry and the bank transaction are each other's only fit (its payee plays no part). Anything else waits as a \
    card. A scheduled bill matched at another amount than the scheduled one is listed in Needs \
    attention under Done for you, where you can send it back to review. \
    A bank transaction for a transfer you recorded yourself is added to it when it is the only one of that amount within the transfer window; under Recommend it waits for your approval too.";
const TRANSFER_HELP: &str = "Two bank transactions of exactly opposite amounts on two of your accounts \
    are paired as a transfer when they are at most this many days apart (5 by default): linked on \
    their own when certain, otherwise recommended. Those up to 7 days apart are recommended, not \
    linked on their own, unless a transfer rule you made covers them. In the register you can \
    link any two transactions yourself, whatever their dates.";
const ENTRY_HELP: &str = "A manual transaction matches the only bank transaction on its account with exactly \
    its amount inside this many days (0 to 14; 5 by default).";
const ATTENTION_HELP: &str = "How many days back a transaction with no category counts toward the \
    number of things that need your attention, shown in the sidebar and on the Overview. Older \
    ones stay listed under Uncategorized transactions; only the count changes.";
const SCHEDULES_HELP: &str =
    "How far ahead Upcoming lists them. The forecast looks a year ahead whatever this says.";
const LINKS_HELP: &str =
    "Grafana base URL for dashboard deep links on tool responses. Leave blank to omit links.";

const MODES: [(&str, &str); 2] = [
    ("when_certain", "Match on its own when certain"),
    ("recommend", "Recommend (needs approval)"),
];

/// "same day", "up to 1 day apart", "up to 5 days apart".
pub fn window_words(days: u64) -> String {
    match days {
        0 => "same day".into(),
        1 => "up to 1 day apart".into(),
        n => format!("up to {n} days apart"),
    }
}

/// A whole number from `lo` to `hi`, or the sentence that says what to type.
pub fn whole_days(text: &str, lo: u32, hi: u32, what: &str) -> Result<u32, String> {
    text.trim()
        .parse::<u32>()
        .ok()
        .filter(|d| (lo..=hi).contains(d))
        .ok_or_else(|| format!("Enter a whole number of days from {lo} to {hi}{what}."))
}

/// This computer's time zone, by its IANA name, if the desktop says one.
pub fn local_zone() -> Option<String> {
    jiff::tz::TimeZone::system()
        .iana_name()
        .map(str::to_string)
        .filter(|z| !z.is_empty())
}

/// The zones to choose from: UTC first, then every zone this computer knows.
fn zones(current: &str) -> Vec<Opt> {
    let mut names: Vec<String> = jiff::tz::db()
        .available()
        .map(|n| n.to_string())
        .filter(|n| n != "UTC" && n.contains('/'))
        .collect();
    names.sort();
    let mut out = vec![Opt::new("UTC", "UTC")];
    if !current.is_empty() && current != "UTC" && !names.iter().any(|n| n == current) {
        out.push(Opt::new(current, current.to_string()));
    }
    out.extend(names.into_iter().map(|n| Opt::new(n.clone(), n)));
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    TimeZone,
    Matching,
    Attention,
    Schedules,
    Links,
}

/// The lines the server's settings have. A server of the release before does not send how far
/// ahead it creates scheduled transactions: no line for it.
fn kinds(values: &Value) -> Vec<Kind> {
    [
        Kind::TimeZone,
        Kind::Matching,
        Kind::Attention,
        Kind::Schedules,
        Kind::Links,
    ]
    .into_iter()
    .filter(|k| *k != Kind::Schedules || values[SCHEDULE_DAYS_KEY].is_u64())
    .collect()
}

/// The open sheet's fields.
struct Edit {
    kind: Kind,
    choices: Vec<Choice>,
    inputs: Vec<Entity<InputState>>,
    error: Option<String>,
    busy: bool,
}

pub struct GeneralPage {
    state: Entity<AppState>,
    focus: FocusHandle,
    sheet_focus: FocusHandle,
    back: Return,
    data: Data,
    focused: Kind,
    edit: Option<Edit>,
    saved: Option<Kind>,
}

impl Report for GeneralPage {
    fn reads(&mut self) -> &mut Data {
        &mut self.data
    }
    fn changed(&mut self, _: &str, _: &mut Context<Self>) {}
}

/// What General keeps for Back and Forward: the focused line.
struct View(Kind);

impl GeneralPage {
    pub fn new(state: Entity<AppState>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut page = GeneralPage {
            state: state.clone(),
            focus: cx.focus_handle().tab_stop(true),
            sheet_focus: cx.focus_handle(),
            back: Return::default(),
            data: Data::default(),
            focused: Kind::TimeZone,
            edit: None,
            saved: None,
        };
        on_session_change(&state, cx, |p: &mut Self| {
            p.data.clear();
            p.edit = None;
        });
        cx.observe_global::<crate::reads::Reads>(|p, cx| p.data.watch("config", "/config", cx))
            .detach();
        page.data.watch("config", "/config", cx);
        page
    }

    fn values(&self) -> &Value {
        &self.data.get("config")["values"]
    }

    /// The focused line's place.
    fn focused_ix(&self) -> usize {
        kinds(self.values())
            .iter()
            .position(|k| *k == self.focused)
            .unwrap_or(0)
    }

    /// Focus the line at `ix`, or the last one.
    fn focus_line(&mut self, ix: usize, cx: &mut Context<Self>) {
        let kinds = kinds(self.values());
        self.focused = kinds[ix.min(kinds.len() - 1)];
        cx.notify();
    }

    fn open(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.data.get("config").is_null() {
            return;
        }
        self.focus_line(ix, cx);
        let kind = self.focused;
        self.saved = None;
        self.back.remember(window, cx);
        let v = self.values().clone();
        let text = |value: String, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut i = InputState::new(window, cx);
                i.set_value(value, window, cx);
                i
            })
        };
        let mut edit = Edit {
            kind,
            choices: vec![],
            inputs: vec![],
            error: None,
            busy: false,
        };
        let noop = |_: &mut Self, _: String, _: &mut Window, cx: &mut Context<Self>| cx.notify();
        match kind {
            Kind::TimeZone => {
                let zone = v["timezone"].as_str().unwrap_or("UTC").to_string();
                edit.choices
                    .push(Choice::new(zones(&zone), &zone, true, window, cx, noop));
            }
            Kind::Matching => {
                edit.choices.push(Choice::new(
                    Opt::list(&MODES),
                    v["auto_match"].as_str().unwrap_or("when_certain"),
                    false,
                    window,
                    cx,
                    noop,
                ));
                let windows: Vec<Opt> = (0..=7u64)
                    .map(|n| Opt::new(n.to_string(), window_words(n)))
                    .collect();
                edit.choices.push(Choice::new(
                    windows,
                    &v["transfer_window_days"].as_u64().unwrap_or(5).to_string(),
                    false,
                    window,
                    cx,
                    noop,
                ));
                let days = v["entry_match_days"].as_u64().unwrap_or(5).to_string();
                edit.inputs.push(text(days, window, cx));
            }
            Kind::Attention | Kind::Schedules => {
                let key = match kind {
                    Kind::Schedules => SCHEDULE_DAYS_KEY,
                    _ => "attention_uncategorized_days",
                };
                let days = v[key].as_u64().map(|d| d.to_string()).unwrap_or_default();
                edit.inputs.push(text(days, window, cx));
            }
            Kind::Links => {
                let url = v["grafana_url"].as_str().unwrap_or_default().to_string();
                edit.inputs.push(text(url, window, cx));
            }
        }
        match (edit.choices.first(), edit.inputs.first()) {
            (Some(c), _) => c.focus(window, cx),
            (None, Some(i)) => i.update(cx, |i, cx| i.focus(window, cx)),
            _ => window.focus(&self.sheet_focus, cx),
        }
        self.edit = Some(edit);
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edit = None;
        self.back.restore(&self.focus, window, cx);
        cx.notify();
    }

    /// What the open sheet sends, or the sentence that says what to fix.
    fn body(&self, cx: &App) -> Result<Value, String> {
        let Some(edit) = &self.edit else {
            return Err(String::new());
        };
        let input = |i: usize| {
            edit.inputs
                .get(i)
                .map(|e| e.read(cx).value().trim().to_string())
                .unwrap_or_default()
        };
        let choice = |i: usize| {
            edit.choices
                .get(i)
                .and_then(|c| c.value(cx))
                .unwrap_or_default()
        };
        Ok(match edit.kind {
            Kind::TimeZone => {
                let zone = choice(0);
                if zone.is_empty() {
                    return Err("Choose the household's time zone.".into());
                }
                json!({ "timezone": zone })
            }
            Kind::Matching => json!({
                "auto_match": choice(0),
                "transfer_window_days": choice(1).parse::<u32>().unwrap_or(5),
                "entry_match_days": whole_days(&input(0), 0, ENTRY_MATCH_MAX_DAYS, "")?,
            }),
            Kind::Attention => json!({
                "attention_uncategorized_days":
                    whole_days(&input(0), ATTENTION_DAYS.0, ATTENTION_DAYS.1, "")?,
            }),
            Kind::Schedules => json!({
                SCHEDULE_DAYS_KEY: whole_days(&input(0), SCHEDULE_DAYS.0, SCHEDULE_DAYS.1, "")?,
            }),
            Kind::Links => {
                let url = input(0);
                json!({ "grafana_url": if url.is_empty() { Value::Null } else { json!(url) } })
            }
        })
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.edit.as_ref().is_none_or(|e| e.busy) {
            return;
        }
        let body = match self.body(cx) {
            Ok(b) => b,
            Err(e) => {
                if let Some(edit) = &mut self.edit {
                    edit.error = Some(e);
                }
                cx.notify();
                return;
            }
        };
        let Some(api) = self.state.read(cx).api.clone() else {
            return;
        };
        let kind = self.edit.as_ref().map(|e| e.kind);
        if let Some(edit) = &mut self.edit {
            edit.busy = true;
            edit.error = None;
        }
        cx.notify();
        let rx =
            crate::net::spawn(
                async move { api.send_json(Method::PUT, "/config", Some(&body)).await },
            );
        cx.spawn_in(window, async move |weak, cx| {
            let answer = rx.recv().await;
            weak.update_in(cx, |p, window, cx| {
                match answer {
                    Ok(Ok(_)) => {
                        p.saved = kind;
                        p.edit = None;
                        p.back.restore(&p.focus, window, cx);
                        for path in ["/config", "/clock", "/attention"] {
                            crate::reads::refresh(path, cx);
                        }
                        if kind == Some(Kind::Schedules) {
                            // Planned transactions came or went at once. The register, Bills &
                            // income and the Overview read theirs when they are shown again;
                            // these are read for every page.
                            for path in ["/attention/summary", "/accounts", "/matching/proposed"] {
                                crate::reads::refresh(path, cx);
                            }
                        }
                    }
                    Ok(Err(e)) => {
                        p.state.update(cx, |s, cx| s.request_failed(&e, cx));
                        if let Some(edit) = &mut p.edit {
                            edit.busy = false;
                            edit.error = Some(kit::notice::error_sentence(&e).0);
                        }
                    }
                    Err(_) => {
                        if let Some(edit) = &mut p.edit {
                            edit.busy = false;
                            edit.error = Some("No answer from the server. Try again.".into());
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn lines(&self, cx: &App) -> Vec<Line> {
        let v = self.values();
        let loaded = !v.is_null();
        let words = |s: String| {
            div().child(if loaded {
                s
            } else {
                settings::not_loaded().into()
            })
        };
        let saved = |k: Kind| {
            (self.saved == Some(k))
                .then(|| Notice::success(format!("saved-{k:?}"), "Saved.").into_any_element())
        };
        let zone = v["timezone"].as_str().unwrap_or_default().to_string();
        let mode = kit::values::choice(&MODES, v["auto_match"].as_str());
        let window = window_words(v["transfer_window_days"].as_u64().unwrap_or(5));
        let entry = v["entry_match_days"].as_u64().unwrap_or(5);
        let attention = v["attention_uncategorized_days"].as_u64().unwrap_or(0);
        let ahead = v[SCHEDULE_DAYS_KEY].as_u64();
        let grafana = match v["grafana_url"].as_str() {
            Some(u) if !u.is_empty() => u.to_string(),
            _ => "No links".into(),
        };
        let _ = cx;
        let mut lines = vec![
            Line {
                id: "timezone",
                title: "Time zone".into(),
                help: Some(TIME_ZONE_HELP.into()),
                value: words(zone).into_any_element(),
                notice: saved(Kind::TimeZone),
                editable: loaded,
            },
            Line {
                id: "matching",
                title: MATCHING_TITLE.into(),
                help: Some(
                    "The other side of a transfer, a scheduled bill, a transaction you entered \
                     by hand, a split entry."
                        .into(),
                ),
                value: words(format!(
                    "{mode} · Transfers {window} · Manual entries within {}",
                    kit::values::plural(entry as i64, "day", "days")
                ))
                .into_any_element(),
                notice: saved(Kind::Matching),
                editable: loaded,
            },
            Line {
                id: "attention",
                title: "Needs attention".into(),
                help: Some(ATTENTION_HELP.into()),
                value: words(format!(
                    "Count uncategorized transactions from the last {}",
                    kit::values::plural(attention as i64, "day", "days")
                ))
                .into_any_element(),
                notice: saved(Kind::Attention),
                editable: loaded,
            },
        ];
        if let Some(days) = ahead {
            lines.push(Line {
                id: "schedules",
                title: "Scheduled transactions".into(),
                help: Some(SCHEDULES_HELP.into()),
                value: words(format!(
                    "Create them for the next {}",
                    kit::values::plural(days as i64, "day", "days")
                ))
                .into_any_element(),
                notice: saved(Kind::Schedules),
                editable: loaded,
            });
        }
        lines.push(Line {
            id: "links",
            title: "Links".into(),
            help: Some(LINKS_HELP.into()),
            value: words(grafana).into_any_element(),
            notice: saved(Kind::Links),
            editable: loaded,
        });
        lines
    }

    fn sheet(&self, window: &Window, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let edit = self.edit.as_ref()?;
        let input = |i: usize, id: &str, label: &str| {
            crate::kit::field::tag(
                id.to_string(),
                Input::new(&edit.inputs[i]).aria_label(label.to_string()),
            )
            .w_full()
        };
        let (title, sheet) = match edit.kind {
            Kind::TimeZone => {
                let local = local_zone();
                let chosen = edit.choices[0].value(cx).unwrap_or_default();
                let use_local = local.filter(|z| *z != chosen).map(|z| {
                    let zone = z.clone();
                    kit::controls::button(
                        "use-local-zone",
                        format!("Use this computer's time zone ({z})"),
                        kit::controls::Kind::Standard,
                    )
                    .on_press(ui::pressed(cx, move |p: &mut Self, w, cx| {
                        if let Some(e) = &mut p.edit {
                            let zone = zone.clone();
                            let options = zones(&zone);
                            e.choices[0].sync(options, &zone, w, cx);
                        }
                        cx.notify();
                    }))
                });
                (
                    "Time zone",
                    Sheet::new("general-sheet", "Time zone")
                        .child(
                            Field::new("timezone-field", "Household time zone")
                                .help("Type to find a zone, such as America/New_York.")
                                .child(crate::kit::field::tag(
                                    "timezone-choice",
                                    edit.choices[0].element(
                                        "timezone-choice",
                                        "Household time zone",
                                        false,
                                    ),
                                )),
                        )
                        .children_opt(use_local)
                        .child(help_text(TIME_ZONE_HELP, cx)),
                )
            }
            Kind::Matching => (
                "Matching",
                Sheet::new("general-sheet", "Matching")
                    .subtitle(MATCHING_TITLE)
                    .child(
                        Field::new("matching-field", "Matching").child(crate::kit::field::tag(
                            "matching-choice",
                            edit.choices[0].element("matching-choice", "Matching", false),
                        )),
                    )
                    .child(help_text(MATCHING_HELP, cx))
                    .child(
                        Field::new("window-field", "Transfer window")
                            .help(TRANSFER_HELP)
                            .child(crate::kit::field::tag(
                                "window-choice",
                                edit.choices[1].element("window-choice", "Transfer window", false),
                            )),
                    )
                    .child(
                        Field::new(
                            "entry-field",
                            "Match a manual transaction to a bank transaction within (days)",
                        )
                        .help(ENTRY_HELP)
                        .child(input(
                            0,
                            "entry-days",
                            "Match a manual transaction to a bank transaction within (days)",
                        )),
                    ),
            ),
            Kind::Attention => (
                "Needs attention",
                Sheet::new("general-sheet", "Needs attention").child(
                    Field::new(
                        "attention-field",
                        "Count uncategorized transactions from the last (days)",
                    )
                    .help(format!(
                        "{ATTENTION_HELP} From {} to {} days.",
                        ATTENTION_DAYS.0, ATTENTION_DAYS.1
                    ))
                    .child(input(0, "attention-days", "Days")),
                ),
            ),
            Kind::Schedules => (
                "Scheduled transactions",
                Sheet::new("general-sheet", "Scheduled transactions").child(
                    Field::new(
                        "schedules-field",
                        "Create scheduled transactions for the next (days)",
                    )
                    .help(format!(
                        "{SCHEDULES_HELP} From {} to {} days.",
                        SCHEDULE_DAYS.0, SCHEDULE_DAYS.1
                    ))
                    .child(input(0, "schedule-days", "Days")),
                ),
            ),
            Kind::Links => (
                "Links",
                Sheet::new("general-sheet", "Links").child(
                    Field::new("grafana-field", "Grafana URL")
                        .optional()
                        .help(LINKS_HELP)
                        .child(input(0, "grafana-url", "Grafana URL")),
                ),
            ),
        };
        let _ = (title, window);
        let fields: Vec<FocusHandle> = edit
            .inputs
            .iter()
            .map(|i| i.read(cx).focus_handle(cx))
            .collect();
        Some(
            sheet
                .context("General")
                .focus(&self.sheet_focus)
                .next_on_enter(fields)
                .error(edit.error.clone())
                .save("Save", true, edit.busy)
                .on_save(ui::pressed(cx, |p: &mut Self, w, cx| p.save(w, cx)))
                .on_cancel(ui::pressed(cx, |p: &mut Self, w, cx| p.close(w, cx)))
                .over_page()
                .render(cx)
                .into_any_element(),
        )
    }
}

/// A paragraph of help in a sheet.
pub fn help_text(words: &str, cx: &App) -> gpui::Div {
    let words = words.to_string();
    div()
        .text_sm()
        .text_color(crate::appearance::hsla(
            crate::appearance::tokens(cx).text_secondary,
        ))
        .child(words)
}

/// `Sheet::child` for an optional part.
trait ChildrenOpt {
    fn children_opt(self, el: Option<impl IntoElement>) -> Self;
}

impl ChildrenOpt for Sheet {
    fn children_opt(self, el: Option<impl IntoElement>) -> Self {
        match el {
            Some(el) => self.child(el),
            None => self,
        }
    }
}

impl Focusable for GeneralPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Page for GeneralPage {
    fn route(&self) -> Route {
        Route::Settings {
            section: "general".into(),
        }
    }
    fn draws_header(&self) -> bool {
        true
    }
    fn save_view(&self, _: &Window, _: &App) -> Option<ViewState> {
        Some(ViewState::new(View(self.focused)))
    }
    fn restore_view(&mut self, view: ViewState, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(View(kind)) = view.take() {
            self.focused = kind;
            cx.notify();
        }
    }
    fn hints(&self) -> &'static [crate::commands::CommandId] {
        &[
            crate::commands::CommandId::SelectNext,
            crate::commands::CommandId::OpenItem,
        ]
    }
    fn anchor(&self, _: &Window, _: &App) -> Option<Anchor> {
        Some(Anchor::page(&self.route()))
    }
}

impl Render for GeneralPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let failed = self.data.error("config").map(|e| {
            Notice::failed("general-error", "Could not load the settings.", e).into_any_element()
        });
        let on_change: settings::OnIndex =
            settings::with_ix(cx, |p: &mut Self, ix, w, cx| p.open(ix, w, cx));
        let on_focus: settings::OnIndex = settings::with_ix(cx, |p: &mut Self, ix, w, cx| {
            p.focus_line(ix, cx);
            w.focus(&p.focus, cx);
        });
        let list = settings::lines(
            "general-lines",
            "General settings",
            self.lines(cx),
            Some(self.focused_ix()),
            &self.focus,
            on_change,
            on_focus,
            window,
            cx,
        )
        .on_action(cx.listener(|p, _: &SelectNext, _, cx| {
            p.focus_line(p.focused_ix() + 1, cx);
        }))
        .on_action(cx.listener(|p, _: &SelectPrev, _, cx| {
            p.focus_line(p.focused_ix().saturating_sub(1), cx);
        }))
        .on_action(cx.listener(|p, _: &SelectFirst, _, cx| {
            p.focus_line(0, cx);
        }))
        .on_action(cx.listener(|p, _: &SelectLast, _, cx| {
            p.focus_line(usize::MAX, cx);
        }))
        .on_action(cx.listener(|p, _: &OpenItem, w, cx| p.open(p.focused_ix(), w, cx)))
        .on_action(cx.listener(|p, _: &EditItem, w, cx| p.open(p.focused_ix(), w, cx)));
        div()
            .id("general")
            .relative()
            .size_full()
            .child(
                kit::layout::page("general-page")
                    .child(settings::header("general", window))
                    .child(
                        kit::layout::scroll("general-scroll")
                            .child(kit::layout::reading().children(failed).child(list)),
                    ),
            )
            .children(self.sheet(window, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_are_whole_and_in_range() {
        assert_eq!(whole_days(" 30 ", 1, 3650, ""), Ok(30));
        assert_eq!(
            whole_days("0", 1, 3650, ""),
            Err("Enter a whole number of days from 1 to 3650.".into())
        );
        assert!(whole_days("2.5", 0, 14, "").is_err());
        assert_eq!(whole_days("0", 0, 14, ""), Ok(0));
    }

    #[test]
    fn scheduled_transactions_follow_needs_attention_where_the_server_has_them() {
        let old = json!({"timezone": "UTC", "attention_uncategorized_days": 90});
        assert!(!kinds(&old).contains(&Kind::Schedules));
        assert_eq!(kinds(&Value::Null), kinds(&old));
        let new = kinds(&json!({"schedule_materialize_days": 60}));
        assert_eq!(new[2..4], [Kind::Attention, Kind::Schedules]);
        for out in ["29", "366", "60.5", ""] {
            assert_eq!(
                whole_days(out, SCHEDULE_DAYS.0, SCHEDULE_DAYS.1, ""),
                Err("Enter a whole number of days from 30 to 365.".into())
            );
        }
        assert_eq!(whole_days("365", 30, 365, ""), Ok(365));
    }

    #[test]
    fn window_in_words() {
        assert_eq!(window_words(0), "same day");
        assert_eq!(window_words(1), "up to 1 day apart");
        assert_eq!(window_words(5), "up to 5 days apart");
    }

    #[test]
    fn zones_lead_with_utc_and_keep_an_unknown_current_zone() {
        let z = zones("Etc/Example");
        assert_eq!(z[0].value, "UTC");
        assert!(z.iter().any(|o| o.value == "Etc/Example"));
    }
}
