//! "Upcoming and estimate details" (the web's `BalanceCard.tsx` disclosure): the forecast's
//! scheduled events, each with its date, name, amount, how the amount is worked out and its
//! certainty, opened in place at the foot of the Balance chart. "Update evidence…" opens the
//! evidence form in the side sheet over the page (§17.4 "Forms").
//!
//! The list uses the same chart read and range as the graph. A rule slot keeps its original
//! date even when it lands on another chart day.
use super::{AccountPage, Backend, send};
use crate::bills::api::Slot;
use crate::bills::rows::{amount_basis_label, certainty_details, certainty_label};
use crate::charts::{Chart, ChartView, words};
use crate::kit::controls::{self, Kind};
use crate::kit::date_field::DateField;
use crate::kit::field::{Field, segmented, tag};
use crate::kit::sheet::{Return, Sheet};
use crate::pages::bills::widgets::{Choice, Opt, note, status, text_input};
use crate::register::views::valid_day;
use crate::ui::{self, PressExt as _};
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable as _, IntoElement, Render, Role,
    Window, div, prelude::*,
};
use gpui_component::input::InputState;
use serde_json::{Value, json};

/// The disclosure and its evidence form, drawn at the foot of the Balance chart's card.
pub(super) struct Details {
    chart: Entity<ChartView>,
    backend: Backend,
    today: String,
    /// The disclosure is open (the web's `<details>`); it starts closed.
    open: bool,
    form: Option<Form>,
    saving: bool,
    saved: bool,
    failure: Option<String>,
    sheet_focus: FocusHandle,
    back: Return,
}

struct Form {
    slot: Slot,
    title: String,
    dimension: &'static str,
    state: &'static str,
    source: Choice,
    as_of: Entity<DateField>,
    evidence: Entity<InputState>,
}

/// Where the evidence comes from, in words (the web lists the codes).
const SOURCES: [&str; 8] = [
    "history",
    "statement",
    "payroll",
    "invoice",
    "approval",
    "user",
    "agent",
    "other",
];

impl AccountPage {
    /// Put the disclosure at the foot of the chart's card, once the chart and the backend are
    /// there (it draws nothing while the chart has no upcoming events).
    pub(super) fn attach_forecast(&mut self, cx: &mut Context<Self>) {
        if self.forecast.is_some() {
            return;
        }
        let (Some(chart), Some(backend)) = (self.chart.clone(), self.backend.clone()) else {
            return;
        };
        let today = self.today.clone();
        let details = cx.new(|cx| {
            cx.observe(&chart, |_, _, cx| cx.notify()).detach();
            Details {
                chart: chart.clone(),
                backend,
                today,
                open: false,
                form: None,
                saving: false,
                saved: false,
                failure: None,
                sheet_focus: cx.focus_handle(),
                back: Return::default(),
            }
        });
        // The page draws the evidence sheet, so it redraws with the disclosure.
        cx.observe(&details, |_, _, cx| cx.notify()).detach();
        chart.update(cx, |c, cx| c.set_footer(Some(details.clone().into()), cx));
        self.forecast = Some(details);
    }

    /// The evidence form's sheet, over the page's right side while it is open.
    pub(super) fn evidence_sheet(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let details = self.forecast.clone()?;
        details.read(cx).form.as_ref()?;
        Some(Details::sheet(details, cx))
    }

    /// The details are open: the chart's card is taller for a while, which must not fold it.
    pub(super) fn forecast_open(&self, cx: &App) -> bool {
        self.forecast.as_ref().is_some_and(|d| d.read(cx).open)
    }

    /// Esc with the evidence form open closes it.
    pub(super) fn close_evidence(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(details) = self.forecast.clone() else {
            return false;
        };
        let focus = self.focus.clone();
        details.update(cx, |d, cx| d.cancel(&focus, window, cx))
    }
}

fn request(
    slot: &Slot,
    dimension: &str,
    state: &str,
    source: &str,
    as_of: &str,
    evidence: &str,
) -> Result<(String, Value), &'static str> {
    let (as_of, evidence) = (as_of.trim(), evidence.trim());
    if as_of.is_empty() || !valid_day(as_of) {
        return Err("Choose the day of the evidence.");
    }
    if !(1..=500).contains(&evidence.chars().count()) {
        return Err("Describe the evidence in 1 to 500 characters.");
    }
    let path = format!(
        "/schedules/{}/occurrences/{}/certainty",
        slot.schedule_id, slot.occurrence_date
    );
    // The slot endpoint accepts metadata. Values stay in the transaction editor.
    let body =
        json!({(dimension): {"state":state, "source":source, "as_of":as_of, "note":evidence}});
    Ok((path, body))
}

impl Details {
    fn edit(&mut self, slot: Slot, title: String, w: &mut Window, cx: &mut Context<Self>) {
        let options = SOURCES
            .iter()
            .map(|s| Opt::new(*s, crate::kit::values::humanize(s)))
            .collect();
        let source = Choice::new(options, "user", false, w, cx, |_, _, _, cx| cx.notify());
        let today = self.today.clone();
        // "As of" starts on today, as a date field (§17.4).
        let as_of = cx.new(|cx| {
            DateField::new(
                "As of",
                (!today.is_empty()).then(|| today.clone()),
                &today,
                w,
                cx,
            )
        });
        let evidence = cx.new(|cx| InputState::new(w, cx));
        self.back.remember(w, cx);
        evidence.update(cx, |s, cx| s.focus(w, cx));
        self.failure = None;
        self.saved = false;
        self.form = Some(Form {
            slot,
            title,
            dimension: "amount",
            state: "estimated",
            source,
            as_of,
            evidence,
        });
        cx.notify();
    }

    /// Close the form (Cancel, Esc); false when none is open.
    fn cancel(
        &mut self,
        fallback: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.saving || self.form.take().is_none() {
            return false;
        }
        self.failure = None;
        self.back.restore(fallback, window, cx);
        cx.notify();
        true
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let Some(f) = &self.form else { return };
        let Some(source) = f.source.value(cx) else {
            self.failure = Some("Choose where the evidence comes from.".into());
            cx.notify();
            return;
        };
        let as_of = match f.as_of.read(cx).current(cx) {
            Ok(day) => day.unwrap_or_default(),
            Err(e) => {
                self.failure = Some(e);
                cx.notify();
                return;
            }
        };
        let (path, body) = match request(
            &f.slot,
            f.dimension,
            f.state,
            &source,
            &as_of,
            &f.evidence.read(cx).value(),
        ) {
            Ok(req) => req,
            Err(message) => {
                self.failure = Some(message.into());
                cx.notify();
                return;
            }
        };
        self.saving = true;
        self.failure = None;
        cx.notify();
        send(
            self.backend.clone(),
            "PATCH",
            path,
            Some(body),
            cx,
            |this, result, cx| {
                this.saving = false;
                match result {
                    Err(e) => this.failure = Some(super::sentence(&e)),
                    Ok(_) => {
                        this.saved = true;
                        this.form = None;
                        this.chart
                            .update(cx, |view, cx| view.load(view.request().clone(), cx));
                    }
                }
                cx.notify();
            },
        );
    }

    /// The evidence form in the side sheet: Dimension and Certainty as segments, Source, As
    /// of (a date field) and Evidence; the web's note in the footer.
    fn sheet(this: Entity<Self>, cx: &mut App) -> AnyElement {
        let d = this.read(cx);
        let Some(f) = &d.form else {
            return div().into_any_element();
        };
        let save = {
            let this = this.clone();
            move |_: &mut Window, cx: &mut App| this.update(cx, |d, cx| d.save(cx))
        };
        let cancel = {
            let this = this.clone();
            move |w: &mut Window, cx: &mut App| {
                this.update(cx, |d, cx| {
                    let focus = d.sheet_focus.clone();
                    d.cancel(&focus, w, cx);
                })
            }
        };
        let can_save = !f.evidence.read(cx).value().trim().is_empty();
        let next = [f.evidence.focus_handle(cx)];
        let body = this.update(cx, |d, cx| d.fields(cx));
        let d = this.read(cx);
        let f = d.form.as_ref().expect("the form is open");
        Sheet::new("evidence-form", "Update evidence")
            .buttons("evidence")
            .context(f.title.clone())
            .focus(&d.sheet_focus)
            .next_on_enter(next)
            .child(body)
            .note(note(
                "The forecast amount and date stay unchanged. Only this dimension of this occurrence changes. Confirmation does not post a transaction.",
                cx,
            ))
            .error(d.failure.clone())
            .save("Save evidence", can_save, d.saving)
            .on_save(save)
            .on_cancel(cancel)
            .over_page()
            .render(cx)
            .into_any_element()
    }

    fn fields(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(f) = &self.form else {
            return div().into_any_element();
        };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                Field::new("evidence-dimension-field", "Dimension").child(segmented(
                    "evidence-dimension",
                    "Dimension",
                    &[("amount", "Amount"), ("date", "Date")],
                    f.dimension,
                    cx,
                    |this: &mut Self, key, _, cx| {
                        if let Some(f) = &mut this.form {
                            f.dimension = key;
                        }
                        cx.notify();
                    },
                )),
            )
            .child(
                Field::new("evidence-state-field", "Certainty").child(segmented(
                    "evidence-state",
                    "Certainty",
                    &[
                        ("estimated", "Estimated"),
                        ("confirmed", "Confirmed by evidence"),
                    ],
                    f.state,
                    cx,
                    |this: &mut Self, key, _, cx| {
                        if let Some(f) = &mut this.form {
                            f.state = key;
                        }
                        cx.notify();
                    },
                )),
            )
            .child(
                Field::new("evidence-source-field", "Source").child(f.source.element(
                    "evidence-source",
                    "Source",
                    false,
                )),
            )
            .child(
                Field::new("evidence-as-of-field", "As of")
                    .help(crate::kit::date_field::KEYS_HELP)
                    .child(tag("evidence-as-of", f.as_of.clone()).w_full()),
            )
            .child(
                Field::new("evidence-note-field", "Evidence").child(text_input(
                    "evidence-note",
                    "Evidence",
                    &f.evidence,
                )),
            )
            .into_any_element()
    }
}

impl Render for Details {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = self.chart.read(cx);
        let mut events: Vec<(String, String, Vec<String>, Option<Slot>)> = Vec::new();
        if let Some(Chart::Balance(b)) = view.chart() {
            for day in b.points.iter().filter(|day| day.forecast) {
                for event in day.events.iter().flatten() {
                    let estimated = event.certainty.as_ref().is_some_and(|c| c.amount_estimated);
                    let title = format!(
                        "{} · {} · {}{}",
                        words::day_long(&day.date),
                        event.label,
                        if estimated { "≈ " } else { "" },
                        event.amount.amount().display_in(&b.currency)
                    );
                    let basis = event
                        .basis
                        .as_deref()
                        .map(amount_basis_label)
                        .unwrap_or_else(|| "not recorded".into());
                    let mut lines = vec![format!("Amount calculation: {basis}")];
                    let mut slot = None;
                    if let Some(c) = &event.certainty {
                        lines.push(certainty_label(c));
                        lines.extend(certainty_details(c));
                        slot = c.slot.clone();
                    }
                    events.push((title, String::new(), lines, slot));
                }
            }
        }
        if events.is_empty() {
            return div().id("forecast-details");
        }
        let open = self.open;
        // Closed, the disclosure sits at the end of the legend's line; open, its list takes the
        // whole width under it.
        let mut d = div()
            .id("forecast-details")
            .when(open, |d| d.w_full())
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div().flex().child(tag(
                    "forecast-details-toggle",
                    controls::button(
                        "forecast-details-toggle",
                        format!(
                            "{} Upcoming and estimate details",
                            if open { "▾" } else { "▸" }
                        ),
                        Kind::Quiet,
                    )
                    .accessibility_label(if open {
                        "Upcoming and estimate details, expanded"
                    } else {
                        "Upcoming and estimate details, collapsed"
                    })
                    .on_press(ui::pressed(cx, |this: &mut Self, _, cx| {
                        this.open = !this.open;
                        cx.notify();
                    })),
                )),
            );
        if !open {
            return d;
        }
        if self.saved {
            d = d.child(status("slot-saved", "Evidence saved.", cx));
        }
        let mut list = div()
            .id("forecast-events")
            .debug_selector(|| "forecast-events".to_string())
            .role(Role::List)
            .aria_label("Upcoming and estimate details")
            .max_h(gpui::rems(12.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2()
            .text_sm();
        for (index, (title, _, lines, slot)) in events.into_iter().enumerate() {
            let spoken = crate::kit::values::sentences(std::iter::once(&title).chain(&lines));
            list = list.child(
                div()
                    .id(gpui::SharedString::from(format!("forecast-event-{index}")))
                    .role(Role::ListItem)
                    .aria_label(spoken)
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .child(title.clone())
                    .children(lines.into_iter().map(|l| note(l, cx)))
                    .when_some(slot, |row, slot| {
                        let title = title.clone();
                        row.child(
                            div().flex().child(
                                controls::button(
                                    format!("slot-edit-{index}"),
                                    "Update evidence…",
                                    Kind::Quiet,
                                )
                                .on_press(ui::pressed(
                                    cx,
                                    move |this: &mut Self, w, cx| {
                                        this.edit(slot.clone(), title.clone(), w, cx)
                                    },
                                )),
                            ),
                        )
                    }),
            );
        }
        d.child(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::charts::read::BalancePoint;

    #[test]
    fn slot_evidence_uses_the_rule_date_and_no_transaction_or_value() {
        let point: BalancePoint = serde_json::from_value(json!({
            "date":"2027-02-01","value":"300.00","forecast":true,
            "events":[{"label":"Invoice","amount":"-24.1250","basis":"fixed","transaction_id":null,
             "certainty":{"status":"estimated","amount_estimated":true,
                "amount":{"state":"estimated","source":"history"},"date":{"state":"confirmed","source":"user"},
                "slot":{"schedule_id":"abc","occurrence_date":"2027-01-31","transaction_id":null,"projected":true}}},
                {"label":"One-off","amount":"13.00"}]
        })).unwrap();
        let events = point.events.unwrap();
        assert!(events[1].certainty.is_none());
        assert_eq!(events[0].amount.as_str(), "-24.1250");
        let slot = events[0].certainty.as_ref().unwrap().slot.as_ref().unwrap();
        let (path, body) = request(
            slot,
            "amount",
            "confirmed",
            "invoice",
            "2027-01-20",
            "  Invoice received  ",
        )
        .unwrap();
        assert_eq!(path, "/schedules/abc/occurrences/2027-01-31/certainty");
        assert_eq!(
            body,
            json!({"amount":{"state":"confirmed","source":"invoice","as_of":"2027-01-20","note":"Invoice received"}})
        );
        let (_, body) = request(
            slot,
            "date",
            "estimated",
            "user",
            "2027-01-21",
            "Check in February",
        )
        .unwrap();
        assert_eq!(
            body,
            json!({"date":{"state":"estimated","source":"user","as_of":"2027-01-21","note":"Check in February"}})
        );
    }

    #[test]
    fn evidence_checks_dates_and_counts_characters_not_bytes() {
        let slot = Slot {
            schedule_id: "abc".into(),
            occurrence_date: "2027-01-31".into(),
        };
        let check = |date, text: &str| request(&slot, "date", "confirmed", "user", date, text);
        assert!(check("", "Notice").is_err());
        assert!(check("2027-02-29", "Notice").is_err());
        assert!(check("2028-02-29", "  ").is_err());
        assert!(check("2028-02-29", &"é".repeat(500)).is_ok());
        assert!(check("2028-02-29", &"é".repeat(501)).is_err());
    }
}
