//! Drawing the Events, Ask me before and UI integration pages.
use super::*;
use crate::{
    appearance::{hsla, tokens},
    commands::{
        AddItem, CopyRows, Dismiss, EditItem, OpenItem, OpenMenu, SelectFirst, SelectLast,
        SelectNext, SelectPrev,
    },
    kit::{
        controls::{self, Tone},
        dialog::Confirm,
        field::{Field, Opt, segmented, tag},
        layout,
        notice::Notice,
        sheet::Sheet,
        table::{Column, Row, Table},
    },
    pages::access::rows::{self, help, section},
    shell,
    ui::{self, PressExt as _},
};
use gpui::{AnyElement, Div, IntoElement, Render, Role, SharedString, div, rems};
use gpui_component::{
    checkbox::Checkbox,
    input::{Input as TextInput, InputContentType, Textarea},
};
use std::rc::Rc;

const ASK_CHOICES: [(&str, &str); 3] = [
    (
        "never",
        "Off: agents make these changes without asking (default)",
    ),
    (
        "when_supported",
        "Ask when the agent's app can; otherwise go ahead",
    ),
    (
        "always",
        "Always ask; refuse the change when the app cannot ask",
    ),
];

const ICON_SUGGESTIONS: [&str; 5] = [
    "smart_toy",
    "terminal",
    "memory",
    "psychology",
    "rocket_launch",
];

fn stack() -> Div {
    div().flex().flex_col().gap_2()
}

fn checkbox<T: 'static>(
    id: impl Into<String>,
    label: impl Into<SharedString>,
    on: bool,
    cx: &Context<T>,
    toggle: impl Fn(&mut T, &mut Context<T>) + 'static,
) -> Div {
    let id: String = id.into();
    tag(
        id.clone(),
        Checkbox::new(SharedString::from(id))
            .label(label.into())
            .checked(on)
            .tab_stop(true)
            .on_press(ui::pressed(cx, move |this, _, cx| {
                toggle(this, cx);
                cx.notify();
            })),
    )
}

impl EventsPage {
    /// Events' header from the Settings layout with Add webhook…, and the section's tabs (L102);
    /// Ask me before and UI integration have no main action, so the layout draws theirs.
    fn header(&self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        if !self.draws_header() {
            return None;
        }
        let button = tag(
            "events-add",
            controls::command(
                "events-add",
                "Add webhook…",
                crate::commands::CommandId::AddItem,
                controls::Kind::Main,
            )
            .on_press(ui::pressed(cx, |this, w, cx| {
                this.edit(
                    Kind::Hook {
                        original: Value::Null,
                        openclaw: false,
                    },
                    w,
                    cx,
                )
            })),
        );
        Some(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(crate::pages::settings::header(&self.section, window).action(button))
                .children(crate::pages::settings::tabs(&self.section, &[], cx)),
        )
    }

    /// One of the page's tables, with its keys.
    fn list_table(
        &self,
        id: ListId,
        columns: Vec<Column>,
        rows: Vec<Row>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let i = id as usize;
        let (name, empty) = match id {
            ListId::Requests => (
                "Receivers agents asked for",
                "No agent has asked for an address.",
            ),
            ListId::Subs => ("Agents' subscriptions", "No agent has a subscription."),
            ListId::Hooks => ("Webhooks", "No webhooks yet."),
        };
        let focus = self.lists[i].clone();
        let focused_here = focus.contains_focused(window, cx);
        let n = rows.len();
        Table::new(format!("events-{i}"), name.to_string(), columns)
            .rows(rows)
            .focused((n > 0).then_some(self.focused[i]))
            .track_focus(&focus)
            .row_selector(match id {
                ListId::Requests => "request-row",
                ListId::Subs => "sub-row",
                ListId::Hooks => "hook-row",
            })
            .end_width(rems(2.5))
            .empty(empty.to_string())
            .render(window, cx)
            .on_action(cx.listener(move |this, _: &SelectNext, _, cx| {
                this.select(id, this.focused[i] + 1, cx)
            }))
            .on_action(cx.listener(move |this, _: &SelectPrev, _, cx| {
                this.select(id, this.focused[i].saturating_sub(1), cx)
            }))
            .on_action(cx.listener(move |this, _: &SelectFirst, _, cx| this.select(id, 0, cx)))
            .on_action(
                cx.listener(move |this, _: &SelectLast, _, cx| this.select(id, usize::MAX, cx)),
            )
            .on_action(cx.listener(move |this, _: &OpenItem, w, cx| {
                this.open_menu(id, this.focused[i], None, w, cx)
            }))
            .on_action(cx.listener(move |this, _: &OpenMenu, w, cx| {
                this.open_menu(id, this.focused[i], None, w, cx)
            }))
            .on_action(cx.listener(move |this, _: &CopyRows, w, cx| {
                this.act(id, this.focused[i], Entry::Copy, w, cx)
            }))
            .on_action(cx.listener(move |this, _: &EditItem, w, cx| {
                if id == ListId::Hooks {
                    this.act(id, this.focused[i], Entry::Edit, w, cx)
                }
            }))
            .p_1()
            .rounded_md()
            .border_2()
            .border_color(ui::focus_border(focused_here, cx))
            .into_any_element()
    }

    /// A row's pointer paths: a click focuses it, a right-click opens its menu.
    fn wire(&self, id: ListId, ix: usize, name: &str, row: Row, cx: &mut Context<Self>) -> Row {
        let i = id as usize;
        row.end(self.anchors[i].more(
            format!("{}-{ix}-more", ["request", "sub", "hook"][i]),
            ix,
            name,
            cx,
            move |this, ix, w, cx| this.open_menu(id, ix, None, w, cx),
        ))
        .on_press(Rc::new(ui::pressed(cx, move |this, w, cx| {
            w.focus(&this.lists[i], cx);
            this.select(id, ix, cx);
        })))
        .on_focus(Rc::new(ui::pressed(cx, move |this, w, cx| {
            w.focus(&this.lists[i], cx);
            this.select(id, ix, cx);
        })))
        .on_menu(Rc::new({
            let this = cx.entity().downgrade();
            move |at, w, cx| {
                this.update(cx, |this, cx| {
                    w.focus(&this.lists[i], cx);
                    this.open_menu(id, ix, Some(crate::kit::menu::At::Pointer(at)), w, cx)
                })
                .ok();
            }
        }))
    }

    fn events(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let now = crate::agent::time::now();
        let t = tokens(cx);
        let mut d = stack().gap_4();
        d = d.child(
            stack()
                .child(help(model::INTRO, cx))
                .child(help(model::INTRO_SUBS, cx))
                .child(help(model::INTRO_HOOKS, cx))
                .child(help(model::INTRO_POLL, cx)),
        );

        // Event subscriptions.
        let mut subs = stack()
            .child(section("subs-title", "Event subscriptions"))
            .child(help(model::SUBS_HELP, cx));
        let pending = self.pending_requests().len();
        let dismissed = self.dismissed_requests().len();
        if pending + dismissed > 0 {
            let mut rows = Vec::new();
            for (ix, r) in self.request_rows().into_iter().enumerate() {
                let waiting = r["status"] == "pending";
                let mut asked =
                    crate::pages::access::words_clock(r["first_asked_at"].as_str(), now);
                if r["asks"].as_u64().unwrap_or(0) > 1 {
                    asked = format!("{asked}, {} times so far", r["asks"]);
                }
                let row = Row::item(
                    format!("q{ix}"),
                    format!(
                        "{} asked to have events sent to {}",
                        text(r, "token_name"),
                        text(r, "origin")
                    ),
                )
                .cell(text(r, "token_name").to_string())
                .cell(rows::code(
                    &format!("request-origin-{ix}"),
                    text(r, "origin").to_string(),
                    cx,
                ))
                .cell(asked)
                .cell(controls::state_pill(
                    if waiting {
                        "Waiting for you"
                    } else {
                        "Dismissed"
                    },
                    if waiting {
                        Tone::Warning
                    } else {
                        Tone::Neutral
                    },
                    cx,
                ));
                rows.push(self.wire(ListId::Requests, ix, text(r, "origin"), row, cx));
            }
            if pending > 0 {
                subs = subs
                    .child(section("waiting-title", "Waiting for you").text_base())
                    .child(help(model::WAITING_HELP, cx));
            }
            subs = subs.child(self.list_table(
                ListId::Requests,
                vec![
                    Column::words("token", "Token", rems(12.)),
                    Column::fill("origin", "Address"),
                    Column::words("asked", "First asked", rems(14.)),
                    Column::words("state", "State", rems(9.)),
                ],
                rows,
                window,
                cx,
            ));
            if dismissed > 0 {
                let open = self.dismissed_open;
                subs = subs.child(
                    div().flex().child(tag(
                        "dismissed-toggle",
                        controls::button(
                            "dismissed-toggle",
                            format!("{} Dismissed ({dismissed})", if open { "▾" } else { "▸" }),
                            controls::Kind::Quiet,
                        )
                        .accessibility_label(format!("Dismissed ({dismissed})"))
                        .aria_expanded(open)
                        .on_press(ui::pressed(cx, |this, _, cx| {
                            this.dismissed_open = !this.dismissed_open;
                            cx.notify();
                        })),
                    )),
                );
            }
        }
        let origins = model::words(&self.data(CONFIG)["event_callback_origins"]);
        subs = subs.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .text_sm()
                .child(
                    div()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child("Event callback origins:"),
                )
                .child(if origins.is_empty() {
                    div()
                        .text_color(hsla(t.text_secondary))
                        .child("None allowed yet.")
                } else {
                    div().child(origins)
                })
                .child(tag(
                    "edit-origins",
                    controls::button(
                        "edit-origins",
                        "Edit allowed origins…",
                        controls::Kind::Standard,
                    )
                    .on_press(ui::pressed(cx, |this, w, cx| {
                        this.edit(Kind::Origins, w, cx)
                    })),
                )),
        );
        let mut sub_rows = Vec::new();
        for (ix, s) in list(self.data(SUBS)).iter().enumerate() {
            let last = model::last_delivery(s, now);
            let event = div()
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(text(s, "event").to_string())
                .when_some(model::arguments(s), |d, a| {
                    d.child(div().text_xs().text_color(hsla(t.text_secondary)).child(a))
                });
            let mut delivery = div().flex().flex_col().overflow_hidden().child(last.0);
            for (words, bad) in last.1 {
                delivery = delivery.child(
                    div()
                        .text_xs()
                        .whitespace_normal()
                        .text_color(hsla(if bad { t.negative } else { t.text_secondary }))
                        .child(words),
                );
            }
            let row = Row::item(
                format!("s{ix}"),
                model::row_text(ListId::Subs, s).replace('\t', ", "),
            )
            .cell(event)
            .cell(text(s, "token_name").to_string())
            .cell(text(s, "origin").to_string())
            .cell(crate::pages::access::words_clock(
                s["expires_at"].as_str(),
                now,
            ))
            .cell(delivery);
            sub_rows.push(self.wire(ListId::Subs, ix, &model::row_name(ListId::Subs, s), row, cx));
        }
        subs = subs
            .child(
                div()
                    .pt_2()
                    .text_sm()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child("Agents' subscriptions"),
            )
            .child(self.list_table(
                ListId::Subs,
                vec![
                    Column::fill("event", "Event"),
                    Column::words("token", "Token", rems(10.)),
                    Column::words("origin", "Delivers to", rems(14.)),
                    Column::words("renew", "Renew by", rems(10.)),
                    Column::words("last", "Last delivery", rems(14.)),
                ],
                sub_rows,
                window,
                cx,
            ));
        d = d.child(subs);

        // Webhooks.
        let mut hooks = stack()
            .child(section("hooks-title", "Webhooks"))
            .child(help(model::HOOKS_HELP, cx))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(tag(
                        "add-openclaw",
                        controls::button(
                            "add-openclaw",
                            "Add for OpenClaw…",
                            controls::Kind::Standard,
                        )
                        .on_press(ui::pressed(cx, |this, w, cx| {
                            this.edit(
                                Kind::Hook {
                                    original: Value::Null,
                                    openclaw: true,
                                },
                                w,
                                cx,
                            )
                        })),
                    ))
                    .child(tag(
                        "run-cycle",
                        controls::button(
                            "run-cycle",
                            "Run delivery cycle…",
                            controls::Kind::Standard,
                        )
                        .on_press(ui::pressed(cx, |this, w, cx| this.cycle(w, cx))),
                    ))
                    .child(tag(
                        "replay",
                        controls::button("replay", "Event history…", controls::Kind::Standard)
                            .on_press(ui::pressed(cx, |this, w, cx| this.open_replay(w, cx))),
                    )),
            );
        let mut hook_rows = Vec::new();
        for (ix, h) in list(self.data(HOOKS)).iter().enumerate() {
            let mut receiver = div()
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(
                    div()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(text(h, "url").to_string()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(hsla(t.text_secondary))
                        .child(model::hook_facts(h)),
                );
            for problem in model::hook_problems(h, now) {
                receiver = receiver.child(
                    div()
                        .text_xs()
                        .whitespace_normal()
                        .text_color(hsla(t.negative))
                        .child(problem),
                );
            }
            let active = h["active"] == true;
            let row = Row::item(
                format!("h{ix}"),
                model::row_text(ListId::Hooks, h).replace('\t', ", "),
            )
            .cell(receiver)
            .cell(if h["kind"] == "openclaw" {
                "OpenClaw"
            } else {
                "Webhook"
            })
            .cell(controls::state_pill(
                if active { "On" } else { "Off" },
                if active {
                    Tone::Positive
                } else {
                    Tone::Warning
                },
                cx,
            ))
            .cell(
                div()
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(model::hook_events(h)),
            );
            hook_rows.push(self.wire(ListId::Hooks, ix, text(h, "url"), row, cx));
        }
        hooks = hooks.child(self.list_table(
            ListId::Hooks,
            vec![
                Column::fill("receiver", "Receiver"),
                Column::words("kind", "Kind", rems(6.)),
                Column::words("state", "State", rems(5.)),
                Column::words("events", "Events", rems(14.)),
            ],
            hook_rows,
            window,
            cx,
        ));
        if let Some((to, data)) = &self.deliveries {
            hooks = hooks.child(self.deliveries_panel(to, data, window, cx));
        }
        d.child(hooks)
    }

    fn deliveries_panel(
        &self,
        to: &str,
        data: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let now = crate::agent::time::now();
        let rows: Vec<Row> = list(data)
            .iter()
            .enumerate()
            .map(|(ix, d)| {
                let (state, tone) = model::delivery_state(d);
                Row::item(
                    format!("d{ix}"),
                    format!("{state}, {}", model::delivery_answer(d)),
                )
                .cell(controls::state_pill(state, tone, cx))
                .cell(model::delivery_answer(d))
                .cell(d["attempts"].as_u64().unwrap_or(0).to_string())
                .cell(match d["last_attempt_at"].as_str() {
                    Some(at) => crate::pages::access::words_clock(Some(at), now),
                    None => "Not yet".into(),
                })
            })
            .collect();
        stack()
            .pt_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(format!("Recent deliveries to {to}")),
                    )
                    .child(tag(
                        "deliveries-close",
                        controls::button("deliveries-close", "Close", controls::Kind::Quiet)
                            .on_press(ui::pressed(cx, |this, _, cx| {
                                this.deliveries = None;
                                cx.notify();
                            })),
                    )),
            )
            .child(
                Table::new(
                    "deliveries",
                    format!("Recent deliveries to {to}"),
                    vec![
                        Column::words("status", "Status", rems(10.)),
                        Column::fill("answer", "Answer"),
                        Column::number("attempts", "Attempts", rems(5.)),
                        Column::words("last", "Last attempt", rems(14.)),
                    ],
                )
                .rows(rows)
                .end_width(rems(0.))
                .empty("Nothing sent yet.")
                .render(window, cx),
            )
    }

    fn ask_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        if self.ask.is_none() {
            let current = text(self.data(CONFIG), "ask_before").to_string();
            self.ask = Some(Choice::new(
                Opt::list(&ASK_CHOICES),
                if current.is_empty() {
                    "never"
                } else {
                    &current
                },
                false,
                window,
                cx,
                |this: &mut Self, _, _, cx| {
                    this.ask_saved = false;
                    cx.notify();
                },
            ));
        }
        let mut d = stack()
            .gap_3()
            .max_w(layout::READING_WIDTH)
            .child(help(model::ASK_1, cx))
            .child(help(model::ASK_2, cx))
            .child(
                div()
                    .text_sm()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child("It needs an agent app that can ask"),
            )
            .child(help(model::ASK_3, cx))
            .child(help(model::ASK_3A, cx).pl_4())
            .child(help(model::ASK_4, cx).pl_4())
            .child(help(model::ASK_5, cx))
            .child(help(model::ASK_AUDIT, cx))
            .child(div().flex().child(ui::on_press(
                controls::link("ask-audit", "Open the audit log"),
                |w, cx| {
                    shell::navigate(
                        Route::Settings {
                            section: "audit".into(),
                        },
                        w,
                        cx,
                    )
                },
            )))
            .child(help(model::ASK_6, cx));
        if let Some(choice) = &self.ask {
            d = d.child(
                Field::new("ask-choice", "Ask me before these changes").child(choice.element(
                    "ask-choice-select",
                    "Ask me before these changes",
                    !self.admin,
                )),
            );
        }
        d = d.child(
            div().flex().items_center().gap_3().child(tag(
                "ask-save",
                controls::button(
                    "ask-save",
                    if self.busy { "Saving…" } else { "Save" },
                    controls::Kind::Standard,
                )
                .on_press(ui::pressed(cx, |this, _, cx| this.save_ask(cx))),
            )),
        );
        if self.ask_saved {
            d = d.child(Notice::success("ask-saved", "Saved."));
        }
        d
    }

    fn integration_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let v = self.data(INTEGRATION).clone();
        if self.integration.is_none() && !v.is_null() {
            let input =
                |value: String, placeholder: &str, w: &mut Window, cx: &mut Context<Self>| {
                    let placeholder = placeholder.to_string();
                    cx.new(|cx| {
                        let mut i = InputState::new(w, cx).placeholder(placeholder);
                        i.set_value(value, w, cx);
                        i
                    })
                };
            self.integration = Some(Integration {
                enabled: v["agent_ui_enabled"] != false,
                name: input(text(&v, "agent_ui_name").to_string(), "Agent", window, cx),
                material: v["agent_ui_icon"].is_string(),
                icon: input(
                    text(&v, "agent_ui_icon").to_string(),
                    "smart_toy",
                    window,
                    cx,
                ),
                days: input(
                    v["agent_ui_expire_days"].as_u64().unwrap_or(7).to_string(),
                    "7",
                    window,
                    cx,
                ),
            });
        }
        let t = tokens(cx);
        let Some(f) = &self.integration else {
            return stack().child(help(
                if self.loading {
                    "Loading agent settings…"
                } else {
                    "Sign in to see these settings."
                },
                cx,
            ));
        };
        let disabled = !self.admin;
        let name = f.name.read(cx).value().trim().to_string();
        let shown_name = if name.is_empty() {
            "Agent".to_string()
        } else {
            name
        };
        let days_ok = f
            .days
            .read(cx)
            .value()
            .trim()
            .parse::<u32>()
            .is_ok_and(|n| (1..=90).contains(&n));
        let summary = &self.data("/agent-requests/summary")["agent"];
        let last_heard = summary["last_heard_at"]
            .as_str()
            .and_then(crate::accounts::parse_timestamp)
            .map(|t| crate::kit::values::relative_time(t, crate::agent::time::now()));
        let mut d = stack()
            .gap_4()
            .max_w(layout::READING_WIDTH)
            .child(
                stack()
                    .gap_1()
                    .child(checkbox("ui-enabled-switch", "Show agent tools", f.enabled, cx, |this: &mut Self, _| {
                        if let Some(f) = &mut this.integration {
                            f.enabled = !f.enabled;
                            this.integration_saved = false;
                        }
                    }))
                    .child(help("Off hides the agent group from every page. Your agent's token keeps its access.", cx).text_xs()),
            )
            .child(
                Field::new("ui-name", "Custom name")
                    .help("Shown on every agent button. Left empty, it is \u{201c}Agent\u{201d}.")
                    .child(tag("ui-name-input", TextInput::new(&f.name).aria_label("Custom name").disabled(disabled)).max_w(rems(16.))),
            );
        let mut icon = stack().child(segmented(
            "ui-icon",
            "Agent icon",
            &[
                ("robot", "Purser robot (default)"),
                ("material", "Material icon"),
            ],
            if f.material { "material" } else { "robot" },
            cx,
            |this: &mut Self, key, _, cx| {
                if let Some(f) = &mut this.integration {
                    f.material = key == "material";
                    this.integration_saved = false;
                }
                cx.notify();
            },
        ));
        if f.material {
            let mut suggestions = div().flex().flex_wrap().gap_1();
            let current = f.icon.read(cx).value().to_string();
            for s in ICON_SUGGESTIONS {
                suggestions = suggestions.child(tag(
                    format!("icon-{s}"),
                    controls::toggle_chip(SharedString::from(format!("icon-{s}")), s, current == s)
                        .on_press(ui::pressed(cx, move |this, w, cx| {
                            if let Some(f) = &this.integration {
                                f.icon.update(cx, |i, cx| i.set_value(s, w, cx));
                            }
                            this.integration_saved = false;
                            cx.notify();
                        })),
                ));
            }
            icon = icon
                .child(
                    tag(
                        "ui-icon-input",
                        TextInput::new(&f.icon)
                            .aria_label("Material icon name")
                            .disabled(disabled),
                    )
                    .max_w(rems(14.)),
                )
                .child(suggestions);
        }
        d = d
            .child(
                Field::new("ui-icon-field", "Icon")
                    .help("Any icon name from Google's Material Symbols. Purser downloads that one icon when you save and keeps it, so pages never call out for it.")
                    .child(icon),
            )
            .child(
                Field::new("ui-days", "Unanswered items expire after (days)")
                    .help("Applies to questions and requests your agent has not picked up.")
                    .error((!days_ok).then_some("Enter a whole number from 1 to 90 days."))
                    .child(tag("ui-days-input", TextInput::new(&f.days).aria_label("Unanswered items expire after, days").disabled(disabled)).max_w(rems(6.))),
            )
            .child(
                Field::new("ui-preview", "Preview").child(if f.enabled {
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_3()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .border_1()
                        .border_color(hsla(t.agent))
                        .text_sm()
                        .text_color(hsla(t.agent))
                        .child(shown_name.clone())
                        .child(format!("Ask {shown_name}"))
                        .child(format!("Have {shown_name} change…"))
                        .child("Ask about this page")
                } else {
                    help("Agent tools are hidden.", cx)
                }),
            )
            .child(
                Field::new("ui-agent", "Your agent")
                    .child(help(match (&last_heard, summary["token_name"].as_str()) {
                        (Some(when), Some(token)) => format!("Last heard from {when}, with the token {token}. Your agent connects when it runs; nothing here keeps it connected."),
                        (Some(when), None) => format!("Last heard from {when}. Your agent connects when it runs; nothing here keeps it connected."),
                        _ => "No agent has connected yet.".into(),
                    }, cx))
                    .child(div().flex().child(tag(
                        "ui-connect",
                        controls::button("ui-connect", "Show connect steps", controls::Kind::Standard).on_press(|w, cx| {
                            crate::shell::open_agent_popover(crate::shell::agent_cards::PopoverKind::Connect, w, cx)
                        }),
                    ))),
            );
        if let Some(e) = &self.integration_error {
            d = d.child(Notice::error("ui-error", e.clone()));
        }
        if self.integration_saved {
            d = d.child(Notice::success("ui-saved", "Agent settings saved."));
        }
        if self.admin {
            d = d.child(
                div().flex().child(tag(
                    "ui-save",
                    controls::button(
                        "ui-save",
                        if self.busy { "Saving…" } else { "Save" },
                        controls::Kind::Standard,
                    )
                    .on_press(ui::pressed(cx, |this, _, cx| this.save_integration(cx))),
                )),
            );
        }
        d
    }

    fn sheet(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let editor = self.editor.as_ref()?;
        let t = tokens(cx);
        let input_of = |f: &super::Input| {
            let mut i = TextInput::new(&f.input).aria_label(f.label.to_string());
            if f.secret {
                i = i.content_type(InputContentType::NewPassword);
            }
            tag(format!("hook-{}", f.key), i).w_full()
        };
        let editing = editor_editing(editor);
        let field_of = |f: &super::Input| {
            // The address is required, and a new OpenClaw webhook's hook token.
            let required = f.key == "url" || (f.key == "token" && !editing);
            let mut field = Field::new(format!("field-{}", f.key), f.label);
            if !required {
                field = field.optional();
            }
            if let Some(h) = f.help {
                field = field.help(h);
            }
            field.child(input_of(f))
        };
        let (title, save) = match &editor.kind {
            Kind::Origins => ("Event callback origins", "Save origins"),
            Kind::Hook { original, openclaw } => (
                if original["id"].is_string() {
                    "Edit webhook"
                } else if *openclaw {
                    "Add a webhook for OpenClaw"
                } else {
                    "Add a webhook"
                },
                if original["id"].is_string() {
                    "Save"
                } else {
                    "Add"
                },
            ),
        };
        let mut fields: Vec<FocusHandle> = editor
            .inputs
            .iter()
            .map(|f| f.input.focus_handle(cx))
            .collect();
        let mut sheet = Sheet::new("events-sheet", title)
            .focus(&self.sheet_focus)
            .error(self.form_error.clone())
            .on_save(ui::pressed(cx, |this, w, cx| this.save_editor(w, cx)))
            .on_cancel(ui::pressed(cx, |this, w, cx| this.close_editor(w, cx)))
            .width(gpui::px(520.));
        match &editor.kind {
            Kind::Origins => {
                if let Some(o) = &editor.origins {
                    sheet = sheet.child(
                        Field::new("origins", "Event callback origins")
                            .help(model::ORIGINS_HELP)
                            .child(
                                tag(
                                    "origins-input",
                                    Textarea::new(o).aria_label("Event callback origins"),
                                )
                                .w_full(),
                            ),
                    );
                }
                fields.clear();
            }
            Kind::Hook { original, openclaw } => {
                let openclaw = *openclaw;
                let editing = original["id"].is_string();
                let credentials: Vec<&super::Input> = editor
                    .inputs
                    .iter()
                    .filter(|f| {
                        !matches!(
                            f.key,
                            "account" | "category" | "min_amount" | "max_amount" | "text"
                        )
                    })
                    .collect();
                for f in credentials {
                    sheet = sheet.child(field_of(f));
                    if f.key == "secret" && editing && original["has_secret"] == true {
                        sheet = sheet.child(checkbox(
                            "remove-secret",
                            "Remove the secret",
                            editor.flags.contains("remove_secret"),
                            cx,
                            |this: &mut Self, _| flip(this, "remove_secret"),
                        ));
                    }
                    if f.key == "header" && editing && original["has_auth_header"] == true {
                        sheet = sheet.child(checkbox(
                            "remove-header",
                            "Remove the header",
                            editor.flags.contains("remove_header"),
                            cx,
                            |this: &mut Self, _| flip(this, "remove_header"),
                        ));
                    }
                }
                sheet = sheet.child(help(model::HTTP_WARNING, cx));
                let url = editor.value("url", cx);
                if let Some(w) = model::moved_warning(original, openclaw, &url) {
                    sheet = sheet.child(div().text_sm().text_color(hsla(t.negative)).child(w));
                }
                let unreadable = model::words(&original["unreadable"]);
                if !unreadable.is_empty() {
                    sheet = sheet.child(checkbox(
                        "replaced",
                        format!("Purser cannot read this webhook's stored {}, so the fields show blank. I have entered them again, and saving replaces what is stored.", unreadable.replace(", ", " and ")),
                        editor.flags.contains("replaced"),
                        cx,
                        |this: &mut Self, _| flip(this, "replaced"),
                    ));
                }
                // Events.
                let mut events = stack();
                if !openclaw {
                    events = events.child(checkbox(
                        "all-events",
                        "All events",
                        editor.flags.contains("all"),
                        cx,
                        |this: &mut Self, _| flip(this, "all"),
                    ));
                }
                if openclaw || !editor.flags.contains("all") {
                    let mut list_el = div()
                        .id("event-types")
                        .flex()
                        .flex_col()
                        .gap_1()
                        .max_h(rems(14.))
                        .overflow_y_scroll()
                        .p_2()
                        .rounded_md()
                        .border_1()
                        .border_color(hsla(t.border));
                    for item in list(self.data(TYPES)) {
                        let key = text(item, "type").to_string();
                        let on = editor.events.contains(&key);
                        let mut words = format!(
                            "{key} — {} in 30 days",
                            item["last_30_days"].as_u64().unwrap_or(0)
                        );
                        if item["has_facts"] == false {
                            words.push_str(" · no facts to filter on");
                        }
                        let k = key.clone();
                        list_el = list_el.child(checkbox(
                            format!("type-{key}"),
                            words,
                            on,
                            cx,
                            move |this: &mut Self, _| {
                                if let Some(e) = &mut this.editor
                                    && !e.events.remove(&k)
                                {
                                    e.events.insert(k.clone());
                                }
                            },
                        ));
                    }
                    events = events.child(list_el);
                }
                if openclaw {
                    events = events.child(
                        div()
                            .id("charged-turns")
                            .role(Role::Status)
                            .text_sm()
                            .text_color(hsla(t.warning))
                            .child(model::charged_turns(&editor.events, list(self.data(TYPES)))),
                    );
                }
                sheet = sheet.child(Field::new("events", "Events").child(events));
                // Filters.
                let mut filters = stack().child(help(model::FILTERS_HELP, cx));
                for f in editor
                    .inputs
                    .iter()
                    .filter(|f| matches!(f.key, "account" | "category"))
                {
                    filters = filters.child(
                        Field::new(format!("field-{}", f.key), f.label)
                            .optional()
                            .child(input_of(f)),
                    );
                }
                filters = filters.child(
                    Field::new("field-direction", "Direction")
                        .help(model::DIRECTION_HELP)
                        .child(segmented(
                            "direction",
                            "Direction",
                            &[("", "Either"), ("in", "Money in"), ("out", "Money out")],
                            editor.direction,
                            cx,
                            |this: &mut Self, key, _, cx| {
                                if let Some(e) = &mut this.editor {
                                    e.direction = key;
                                }
                                cx.notify();
                            },
                        )),
                );
                for f in editor
                    .inputs
                    .iter()
                    .filter(|f| matches!(f.key, "min_amount" | "max_amount" | "text"))
                {
                    let mut field = Field::new(format!("field-{}", f.key), f.label).optional();
                    if let Some(h) = f.help {
                        field = field.help(h);
                    }
                    filters = filters.child(field.child(input_of(f)));
                }
                filters = filters
                    .child(checkbox(
                        "corrections",
                        model::CORRECTIONS,
                        editor.flags.contains("corrections"),
                        cx,
                        |this: &mut Self, _| flip(this, "corrections"),
                    ))
                    .child(help(model::CORRECTIONS_HELP, cx));
                sheet = sheet.child(
                    Field::new("filters", "Only events that match")
                        .optional()
                        .child(filters),
                );
            }
        }
        let blocked = match &editor.kind {
            Kind::Hook { original, openclaw } => {
                model::blocked(original, *openclaw, &editor.values(cx), &editor.flags)
            }
            Kind::Origins => false,
        };
        Some(
            sheet
                .save(save, !blocked, self.busy)
                .next_on_enter(fields)
                .over_page()
                .render(cx)
                .into_any_element(),
        )
    }
}

fn editor_editing(editor: &Editor) -> bool {
    matches!(&editor.kind, Kind::Hook { original, .. } if original["id"].is_string())
}

fn flip(this: &mut EventsPage, flag: &'static str) {
    if let Some(e) = &mut this.editor
        && !e.flags.remove(flag)
    {
        e.flags.insert(flag);
    }
}

impl Render for EventsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = div()
            .id("events-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .gap_4()
            .pt_3();
        if let Some((kind, words, details)) = &self.banner {
            body = body.child(
                div().max_w(layout::READING_WIDTH).child(
                    Notice::new("events-notice", *kind, words.clone())
                        .details(details.clone())
                        .dismissible({
                            let this = cx.entity().downgrade();
                            move |_, cx| {
                                this.update(cx, |p, cx| {
                                    p.banner = None;
                                    cx.notify();
                                })
                                .ok();
                            }
                        }),
                ),
            );
        }
        if self.state.read(cx).api.is_none() {
            body = body.child(help("Sign in to view these settings.", cx));
        } else if self.snapshot.is_none() {
            body = body.child(help(
                if self.loading {
                    "Loading…"
                } else {
                    "These settings could not be read."
                },
                cx,
            ));
        } else if self.replay.is_some() {
            body = body.child(self.replay_panel(window, cx));
        } else {
            body = match self.section.as_str() {
                UI => body.child(self.integration_page(window, cx)),
                ASK if self.admin => body.child(self.ask_page(window, cx)),
                EVENTS if self.admin => body.child(self.events(window, cx)),
                _ => body.child(help("Only an administrator manages these settings.", cx)),
            };
        }
        let menu = self.menu.as_ref().map(|(_, _, m)| {
            m.render(
                window,
                cx,
                |this: &mut Self, entry, w, cx| this.choose(entry, w, cx),
                |this, w, cx| this.close_menu(w, cx),
                |this| this.menu.as_mut().map(|(_, _, m)| m),
            )
        });
        let confirm = self.confirm.as_ref().map(|p| {
            Confirm::new("events-confirm", p.words.clone())
                .action(p.action, p.destructive)
                .cancel_focus(&self.confirm_cancel)
                .on_answer(cx, |this, yes, w, cx| this.answered(yes, w, cx))
                .render(cx)
        });
        let sheet = self.sheet(cx);
        div()
            .id("events-page")
            .role(Role::Main)
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .p_4()
            .on_action(cx.listener(|this, _: &AddItem, w, cx| {
                if this.add_label().is_some() {
                    this.edit(
                        Kind::Hook {
                            original: Value::Null,
                            openclaw: false,
                        },
                        w,
                        cx,
                    )
                }
            }))
            .on_action(cx.listener(|this, _: &Dismiss, w, cx| {
                if this.menu.is_some() {
                    this.close_menu(w, cx);
                } else if this.editor.is_some() {
                    this.close_editor(w, cx);
                } else if this.replay.is_some() {
                    this.replay = None;
                    cx.notify();
                } else {
                    cx.propagate();
                }
            }))
            .children(self.header(window, cx))
            .child(body)
            .children(sheet)
            .children(menu)
            .children(confirm)
    }
}
