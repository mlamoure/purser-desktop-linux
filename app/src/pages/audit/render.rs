//! Drawing the audit log: views as tabs, the period and filters above one table of entries, an
//! entry's details in the side sheet.
use super::*;
use crate::{
    appearance::{hsla, tokens},
    commands::{
        CopyRows, Dismiss, OpenItem, OpenMenu, SelectFirst, SelectLast, SelectNext, SelectPageDown,
        SelectPageUp, SelectPrev,
    },
    kit::{
        controls::{self, Kind, Tone},
        field::{Field, tag},
        layout,
        notice::Notice,
        sheet::Sheet,
        table::{Column, Row, Table},
    },
    pages::access::{
        rows::{help, section},
        words_clock,
    },
    ui::{self, PressExt as _},
};
use gpui::{AnyElement, Div, IntoElement, Render, Role, SharedString, div, rems};
use gpui_component::{checkbox::Checkbox, input::Input};
use std::rc::Rc;

/// The choices of one filter: fixed words, or the server's list (`/audit/options`).
pub(super) fn options(data: &Value, key: &str) -> Vec<(String, String)> {
    let fixed: &[(&str, &str)] = match key {
        "privacy" => &[
            ("requested", "Privacy used (fields withheld on request)"),
            ("identifiable", "Identifiable data returned"),
        ],
        "outcome" => &OUTCOMES,
        _ => &[],
    };
    if !fixed.is_empty() {
        return fixed
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
    }
    let names = match key {
        "account_id" => "accounts",
        "integration_id" => "integrations",
        _ => "data_types",
    };
    list(&data[names])
        .iter()
        .map(|v| match v.as_str() {
            Some(name) => (name.into(), words(name)),
            None => (text(v, "id").to_string(), text(v, "name").to_string()),
        })
        .collect()
}

/// A row's cells in words, in the table's order (and Ctrl+C's).
pub(super) fn row_cells(view: &str, r: &Value, now: i64) -> Vec<String> {
    if view == "sessions" {
        let actor = if r["actor_token_id"].is_null() {
            "System".to_string()
        } else {
            r["token_name"]
                .as_str()
                .unwrap_or("Unknown credential")
                .to_string()
        };
        let n = |k: &str| r[k].as_u64().unwrap_or(0).to_string();
        return vec![
            actor,
            words_clock(r["started_at"].as_str(), now),
            words_clock(r["ended_at"].as_str(), now),
            n("reads"),
            n("writes"),
            n("changes"),
        ];
    }
    let (who, kind) = who(r);
    vec![
        words_clock(r["at"].as_str(), now),
        format!("{who} ({kind})"),
        what(r),
        contents(r),
        outcome(text(r, "outcome")),
    ]
}

fn tone(code: &str) -> Tone {
    match code {
        "denied" | "failed" => Tone::Negative,
        "uncertain" => Tone::Warning,
        "shared" | "changed" => Tone::Positive,
        _ => Tone::Neutral,
    }
}

/// A label and its value, one line each.
fn fact(label: &str, value: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .flex()
        .flex_wrap()
        .gap_x_3()
        .text_sm()
        .child(
            div()
                .w(rems(10.))
                .flex_shrink_0()
                .text_color(hsla(tokens(cx).text_secondary))
                .child(label.to_string()),
        )
        .child(div().flex_1().min_w(rems(10.)).child(value.into()))
}

impl AuditPage {
    fn toolbar(&self, cx: &mut Context<Self>) -> Div {
        let view = self.view().to_string();
        let views: Vec<(&'static str, &str)> = VIEWS.to_vec();
        let mut bar = div().flex().flex_col().gap_3().child(controls::tabs(
            "audit-views",
            &views,
            VIEWS
                .iter()
                .map(|(k, _)| *k)
                .find(|k| *k == view)
                .unwrap_or("system"),
            controls::chosen(cx, |p: &mut Self, key: &'static str, _, cx| {
                let mut q = p.filters.clone();
                if key == "sessions" {
                    q.retain(|k, _| matches!(*k, "since" | "until" | "actor_token_id"));
                    if !q.contains_key("since") {
                        q.extend(preset(7));
                    }
                }
                q.insert("view", key.into());
                p.replace(q, cx)
            }),
        ));
        let mut tools = div().flex().flex_wrap().items_center().gap_2();
        if view != "system" {
            for (days, label) in [
                (1, "Last 24 hours"),
                (7, "Last 7 days"),
                (30, "Last 30 days"),
            ] {
                tools = tools.child(tag(
                    format!("range-{days}"),
                    controls::button(
                        SharedString::from(format!("range-{days}")),
                        label,
                        Kind::Standard,
                    )
                    .on_press(ui::pressed(cx, move |p, _, cx| {
                        p.filters.extend(preset(days));
                        p.load(false, cx)
                    })),
                ));
            }
            tools = tools.child(tag(
                "audit-filters",
                controls::button("audit-filters", "Filters…", Kind::Standard)
                    .on_press(ui::pressed(cx, |p, w, cx| p.edit(w, cx))),
            ));
        }
        tools = tools
            .child(tag(
                "audit-reset",
                controls::button("audit-reset", "Reset filters", Kind::Quiet)
                    .on_press(ui::pressed(cx, |p, _, cx| p.replace(initial(), cx))),
            ))
            .child(tag(
                "audit-refresh",
                controls::button("audit-refresh", "Refresh to now", Kind::Quiet).on_press(
                    ui::pressed(cx, |p, _, cx| {
                        p.filters.insert("until", chrono::Local::now().to_rfc3339());
                        p.load(false, cx)
                    }),
                ),
            ));
        if self.loaded && !matches!(view.as_str(), "sessions" | "system") {
            for fmt in ["csv", "json"] {
                tools = tools.child(tag(
                    format!("export-{fmt}"),
                    controls::button(
                        SharedString::from(format!("export-{fmt}")),
                        format!("Export {}…", fmt.to_uppercase()),
                        Kind::Standard,
                    )
                    .on_press(ui::pressed(cx, move |p, _, cx| p.export(fmt, cx))),
                ));
            }
        }
        bar = bar.child(tools);
        // The filters in force, each with its Clear.
        let mut chips = div().flex().flex_wrap().items_center().gap_2().text_sm();
        let mut any = false;
        for (&key, v) in &self.filters {
            if key == "view" {
                continue;
            }
            any = true;
            let label = match key {
                "since" => "From".to_string(),
                "until" => "Through".to_string(),
                "extra" => "Only calls with external identifiers".to_string(),
                k => CHOICES
                    .iter()
                    .chain(IDS.iter())
                    .find(|(c, _)| *c == k)
                    .map(|(_, l)| l.to_string())
                    .unwrap_or_else(|| crate::kit::values::humanize(k)),
            };
            let value = match key {
                "since" | "until" => words_clock(Some(v), crate::agent::time::now()),
                "extra" => String::new(),
                _ => options(&self.options, key)
                    .into_iter()
                    .find(|(id, _)| id == v)
                    .map(|(_, name)| name)
                    .unwrap_or_else(|| v.clone()),
            };
            let words = if value.is_empty() {
                label.clone()
            } else {
                format!("{label}: {value}")
            };
            let mut chip = div()
                .flex()
                .items_center()
                .gap_1()
                .pl_2()
                .rounded_full()
                .border_1()
                .border_color(hsla(tokens(cx).border))
                .child(words);
            if !matches!(key, "since" | "until") {
                chip = chip.child(tag(
                    format!("clear-{key}"),
                    controls::button(SharedString::from(format!("clear-{key}")), "×", Kind::Quiet)
                        .accessibility_label(format!("Clear {label}"))
                        .on_press(ui::pressed(cx, move |p, _, cx| {
                            p.filters.remove(key);
                            p.load(false, cx)
                        })),
                ));
            } else {
                chip = chip.pr_2();
            }
            chips = chips.child(chip);
        }
        if any {
            bar = bar.child(chips);
        }
        bar
    }

    fn table(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let view = self.view().to_string();
        let now = crate::agent::time::now();
        let focused_here = self.list.contains_focused(window, cx);
        let columns = if view == "sessions" {
            vec![
                Column::fill("actor", "Who"),
                Column::words("from", "From", rems(13.)),
                Column::words("until", "Until", rems(13.)),
                Column::number("reads", "Reads", rems(4.5)),
                Column::number("writes", "Writes", rems(4.5)),
                Column::number("changes", "Changes", rems(5.)),
            ]
        } else {
            // A time is measured in the UI font so it never wraps or cuts (L52), monospace too.
            let when = crate::kit::table::text_width(
                "Dec 31, 12:59 PM UTC",
                rems(1.),
                rems(11.),
                window,
                cx,
            );
            vec![
                Column::new(
                    "at",
                    "When",
                    crate::kit::table::Width::Fixed(when),
                    crate::kit::table::Align::Start,
                ),
                Column::words("who", "Who", rems(14.)),
                Column::words("what", "What", rems(14.)),
                Column::fill("data", "Data"),
                // The pill whole, in any font: the word columns give way first.
                Column::new(
                    "outcome",
                    "Outcome",
                    crate::kit::table::Width::Fixed(crate::kit::table::text_width(
                        "Returned by Purser",
                        rems(0.75),
                        rems(9.),
                        window,
                        cx,
                    )),
                    crate::kit::table::Align::Start,
                ),
            ]
        };
        let mut rows = Vec::new();
        for (ix, r) in self.rows.iter().enumerate() {
            let cells = row_cells(&view, r, now);
            let label = cells.join(", ");
            let mut row = Row::item(format!("a{ix}"), label.clone());
            let n = cells.len();
            for (c, words) in cells.into_iter().enumerate() {
                row = if view != "sessions" && c + 1 == n {
                    let mut pills = div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1()
                        .child(controls::state_pill(words, tone(text(r, "outcome")), cx));
                    if !list(&r["privacy"]["requested"]).is_empty() {
                        pills =
                            pills.child(controls::state_pill("Privacy used", Tone::Positive, cx));
                    }
                    if !list(&r["privacy"]["identifiable"]).is_empty() {
                        pills =
                            pills.child(controls::state_pill("Identifiable", Tone::Warning, cx));
                    }
                    row.cell(pills)
                } else {
                    row.cell(div().overflow_hidden().text_ellipsis().child(words))
                };
            }
            let open = view != "sessions";
            row = row
                .end(self.anchors.more(
                    format!("audit-{ix}-more"),
                    ix,
                    &label,
                    cx,
                    |p, ix, w, cx| p.open_menu(ix, None, w, cx),
                ))
                .on_press(Rc::new(ui::pressed(cx, move |p, w, cx| {
                    w.focus(&p.list, cx);
                    p.select(ix, cx);
                    if open {
                        p.act(ix, Entry::Details, w, cx);
                    }
                })))
                .on_focus(Rc::new(ui::pressed(cx, move |p, w, cx| {
                    w.focus(&p.list, cx);
                    p.select(ix, cx);
                })))
                .on_menu(Rc::new({
                    let this = cx.entity().downgrade();
                    move |at, w, cx| {
                        this.update(cx, |p, cx| {
                            w.focus(&p.list, cx);
                            p.open_menu(ix, Some(crate::kit::menu::At::Pointer(at)), w, cx)
                        })
                        .ok();
                    }
                }));
            rows.push(row);
        }
        let empty = if self.busy {
            "Loading audit entries…"
        } else if self.loaded {
            "No recorded activity matches these filters. Try a wider date range or reset the filters. This does not establish that no sharing occurred outside the retained history."
        } else {
            "The audit log could not be read."
        };
        Table::new("audit-entries", "Audit entries", columns)
            .rows(rows)
            .focused((!self.rows.is_empty()).then_some(self.focused))
            .track_focus(&self.list)
            .row_selector("audit-row")
            .end_width(rems(2.5))
            .empty(empty)
            .render(window, cx)
            .on_action(cx.listener(|p, _: &SelectNext, _, cx| p.select(p.focused + 1, cx)))
            .on_action(
                cx.listener(|p, _: &SelectPrev, _, cx| p.select(p.focused.saturating_sub(1), cx)),
            )
            .on_action(cx.listener(|p, _: &SelectPageDown, _, cx| p.select(p.focused + 10, cx)))
            .on_action(
                cx.listener(|p, _: &SelectPageUp, _, cx| {
                    p.select(p.focused.saturating_sub(10), cx)
                }),
            )
            .on_action(cx.listener(|p, _: &SelectFirst, _, cx| p.select(0, cx)))
            .on_action(cx.listener(|p, _: &SelectLast, _, cx| p.select(usize::MAX, cx)))
            .on_action(cx.listener(|p, _: &OpenItem, w, cx| p.open_focused(w, cx)))
            .on_action(cx.listener(|p, _: &OpenMenu, w, cx| p.open_menu(p.focused, None, w, cx)))
            .on_action(cx.listener(|p, _: &CopyRows, w, cx| p.act(p.focused, Entry::Copy, w, cx)))
            .p_1()
            .rounded_md()
            .border_2()
            .border_color(ui::focus_border(focused_here, cx))
            .into_any_element()
    }

    /// An entry's details in the side sheet (the web's `EventDetails`).
    fn details_sheet(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ix = self.details?;
        let r = self.rows.get(ix)?;
        let now = crate::agent::time::now();
        let id = &r["identity"];
        let (who_name, kind) = who(r);
        let share = &r["sharing"];
        let privacy = &r["privacy"];
        let mut sheet = Sheet::new("audit-details", what(r))
            .context(words_clock(r["at"].as_str(), now))
            .focus(&self.sheet_focus)
            .cancel_label("Close")
            .on_cancel(ui::pressed(cx, |p, w, cx| p.close_details(w, cx)))
            .width(gpui::px(520.));
        let mut who_block = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(section("details-who", "Recipient and permissions").text_base())
            .child(fact("Who", format!("{who_name} ({kind})"), cx))
            .child(fact("Outcome", outcome(text(r, "outcome")), cx));
        if let Some(user) = id["user_name"].as_str() {
            who_block = who_block.child(fact("Person", user.to_string(), cx));
        }
        if id["historical"] == false {
            who_block = who_block.child(help("Only the current credential label is known. Historical permissions were not recorded.", cx));
        } else if self.view() != "system" {
            let scopes = list(&id["scopes"])
                .iter()
                .filter_map(Value::as_str)
                .map(crate::kit::values::humanize)
                .collect::<Vec<_>>()
                .join(", ");
            if !scopes.is_empty() {
                who_block = who_block.child(fact("Scopes", scopes, cx));
            }
            if let Some(a) = id["authorization"].as_str() {
                who_block = who_block.child(fact("Authorized by", words(a), cx));
            }
            who_block = who_block.child(help(
                "An integration grant does not establish approval of each request.",
                cx,
            ));
        }
        sheet = sheet.child(who_block);
        let mut data = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(section("details-data", "Coverage and privacy").text_base());
        if share.is_null() {
            data = data.child(help("Detailed sharing information was not recorded.", cx));
        } else {
            let c = contents(r);
            if !c.is_empty() {
                data = data.child(fact("Returned", c, cx));
            }
            let accounts = list(&share["accounts"])
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            if !accounts.is_empty() {
                data = data.child(fact("Accounts", accounts, cx));
            }
            let fields = field_list(&share["fields"]);
            if !fields.is_empty() {
                data = data.child(fact("Fields", fields, cx));
            }
            let withheld = field_list(&privacy["withheld"]);
            if !withheld.is_empty() {
                data = data.child(fact("Withheld", withheld, cx));
            }
            let requested = field_list(&privacy["requested"]);
            if !requested.is_empty() {
                data = data.child(fact("Withheld on request", requested, cx));
            }
            let identifiable = field_list(&privacy["identifiable"]);
            if !identifiable.is_empty() {
                data = data.child(fact("Identifiable", identifiable, cx));
            }
            if share["partial"] == true {
                data = data.child(help("Only part of the field inventory was recorded.", cx));
            }
            if share["response_has_more"] == true {
                data = data.child(help("This response was paginated or truncated.", cx));
            }
        }
        if !list(&r["extra_fields"]).is_empty() {
            data = data.child(fact(
                "External ids included",
                field_list(&r["extra_fields"]),
                cx,
            ));
        }
        sheet = sheet.child(data);
        let delta = changes(&r["before_after"]);
        if !delta.is_empty() {
            let mut c = div()
                .flex()
                .flex_col()
                .gap_1()
                .child(section("details-changes", "Recorded changes").text_base());
            for line in delta {
                c = c.child(div().text_sm().child(line));
            }
            sheet = sheet.child(c);
        }
        let mut tech = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(section("details-tech", "Technical detail").text_base());
        for (key, label) in [
            ("channel", "Channel"),
            ("request_id", "Request"),
            ("entity_type", "Entity"),
            ("entity_id", "Entity ID"),
            ("completion_point", "Completed at"),
        ] {
            if let Some(v) = r[key].as_str() {
                tech = tech.child(fact(label, v.to_string(), cx));
            }
        }
        for k in ["technical", "detail"] {
            for (key, v) in r[k].as_object().into_iter().flatten() {
                tech = tech.child(fact(&crate::kit::values::humanize(key), show(Some(v)), cx));
            }
        }
        sheet = sheet.child(tech);
        let mut links = div().flex().flex_wrap().gap_2();
        for (entry, label) in [
            (Entry::Related, "Related activity"),
            (Entry::Credential, "All activity for this credential"),
            (Entry::Access, "Manage access"),
        ] {
            let offered = match entry {
                Entry::Related => r["request_id"].is_string(),
                Entry::Credential => id["token_id"].is_string(),
                _ => id["kind"] == "api",
            };
            if offered {
                links = links.child(ui::on_press(
                    controls::link(SharedString::from(format!("details-{label}")), label),
                    {
                        let this = cx.entity().downgrade();
                        move |w, cx| {
                            this.update(cx, |p, cx| {
                                p.details = None;
                                p.act(ix, entry, w, cx)
                            })
                            .ok();
                        }
                    },
                ));
            }
        }
        sheet = sheet.child(links);
        Some(sheet.over_page().render(cx).into_any_element())
    }

    fn filters_sheet(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ed = self.editor.as_ref()?;
        let mut sheet = Sheet::new("audit-sheet", "Filters")
            .focus(&self.sheet_focus)
            .error(self.form_error.clone())
            .save("Apply filters", true, false)
            .on_save(ui::pressed(cx, |p, w, cx| p.apply(w, cx)))
            .on_cancel(ui::pressed(cx, |p, w, cx| p.close_editor(w, cx)))
            .child(
                Field::new("audit-from", "From")
                    .optional()
                    .child(ed.since.clone()),
            )
            .child(
                Field::new("audit-through", "Through")
                    .optional()
                    .help("Leave empty for up to now.")
                    .child(ed.until.clone()),
            );
        for (key, choice) in &ed.choices {
            let label = CHOICES
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, l)| *l)
                .unwrap_or("");
            sheet = sheet.child(
                Field::new(format!("audit-{key}"), label).child(choice.element(
                    format!("audit-{key}-choice"),
                    label,
                    false,
                )),
            );
        }
        if self.view() != "sessions" {
            let extra = ed.extra;
            sheet = sheet.child(ui::tagged(
                "audit-extra",
                Checkbox::new("audit-extra")
                    .label("Only calls that included external identifiers")
                    .checked(extra)
                    .tab_stop(true)
                    .on_press(ui::pressed(cx, |p, _, cx| {
                        if let Some(e) = &mut p.editor {
                            e.extra = !e.extra;
                        }
                        cx.notify();
                    })),
            ));
        }
        for (key, label, input) in &ed.ids {
            sheet = sheet.child(
                Field::new(format!("audit-{key}"), *label).optional().child(
                    tag(
                        format!("audit-{key}-input"),
                        Input::new(input).aria_label(label.to_string()),
                    )
                    .w_full(),
                ),
            );
        }
        sheet = sheet.note(help("Account, data type, privacy and external identifier filters require recorded response evidence. Historical entries without that evidence cannot match them.", cx));
        Some(sheet.over_page().render(cx).into_any_element())
    }
}

impl Render for AuditPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = div()
            .id("audit-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .gap_3()
            .pt_3()
            .child(help("See what Purser returned to authorized integrations, what changed, and who granted access. Purser cannot verify what an integration subsequently forwarded.", cx));
        if self.state.read(cx).api.is_none() {
            body = body.child(help("Sign in to see the audit log.", cx));
        } else {
            body = body.child(self.toolbar(cx));
            if let Some((kind, words, details)) = &self.banner {
                body = body.child(div().max_w(layout::READING_WIDTH).child(
                    Notice::new("audit-notice", *kind, words.clone()).details(details.clone()),
                ));
            }
            if self.view() == "sessions" {
                body = body.child(help(
                    "Sessions group activity by actor. A gap of 30 minutes starts a new session.",
                    cx,
                ));
            } else if self.view() == "system" {
                body = body.child(help(
                    "System session activity: what Purser did on its own, without a credential.",
                    cx,
                ));
            }
            let mut notes = div().flex().flex_col().gap_1();
            if self.options_failed {
                notes = notes.child(help(
                    "The filter choices and retention details could not be read.",
                    cx,
                ));
            } else if let Some(days) = self.options["retention_days"].as_u64() {
                notes = notes.child(help(format!(
                    "Retention: {days} days. Earliest retained entry: {}. Exports include all matching retained entries, not just loaded rows.",
                    self.options["retained_since"].as_str().map(|s| words_clock(Some(s), crate::agent::time::now())).unwrap_or_else(|| "none".into())
                ), cx));
            }
            let health = &self.options["capture_health"];
            if health["failures"].as_u64().unwrap_or_default() > 0 {
                notes = notes.child(div().max_w(layout::READING_WIDTH).child(Notice::warning("audit-health", format!(
                    "Audit capture or completion failed {} time(s) in this server process since {}. Integration data is withheld when the initial record cannot be saved. Missing completion evidence is shown as delivery uncertain.",
                    health["failures"],
                    words_clock(health["since"].as_str(), crate::agent::time::now())
                ))));
            }
            body = body.child(notes).child(self.table(window, cx));
            if self.cursor.is_some() {
                body = body.child(
                    div().flex().child(tag(
                        "audit-older",
                        controls::button("audit-older", "Load older entries", Kind::Standard)
                            .on_press(ui::pressed(cx, |p, _, cx| p.load(true, cx))),
                    )),
                );
            }
        }
        let menu = self.menu.as_ref().map(|(_, m)| {
            m.render(
                window,
                cx,
                |p: &mut Self, entry, w, cx| p.choose(entry, w, cx),
                |p, w, cx| p.close_menu(w, cx),
                |p| p.menu.as_mut().map(|(_, m)| m),
            )
        });
        let sheet = self.filters_sheet(cx).or_else(|| self.details_sheet(cx));
        div()
            .id("audit-log")
            .role(Role::Main)
            .aria_label("Audit log")
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .p_4()
            .on_action(cx.listener(|p, _: &Dismiss, w, cx| {
                if p.menu.is_some() {
                    p.close_menu(w, cx)
                } else if p.editor.is_some() {
                    p.close_editor(w, cx)
                } else if p.details.is_some() {
                    p.close_details(w, cx)
                } else {
                    cx.propagate()
                }
            }))
            .child(body)
            .children(sheet)
            .children(menu)
    }
}
