//! Drawing the account page (see `mod.rs` for what it does).

use super::{AccountPage, Menu, MenuItem, REGISTER_CHROME, ROW_HEIGHT, Sheet, Sync};
use crate::appearance::{Appearance, hsla, tokens};
use crate::charts::words as chart_words;
use crate::commands::{
    Dismiss, EditItem, ExtendNext, ExtendPrev, LIST, OpenItem, SelectFirst, SelectLast, SelectNext,
    SelectPageDown, SelectPageUp, SelectPrev, Send,
};
use crate::nav::Route;
use crate::pages::bills::widgets::{badge, error, note, status, tag, text_input};
use crate::pages::register_row as row_draw;
use crate::pages::split_card::SplitCards;
use crate::register::forms::{AddDraft, DIRECTIONS};
use crate::register::rows::{Action, Cell, Decision, RecKind};
use crate::register::views::{Shown, View};
use crate::register::window::{Paged, page_bounds, showing};
use crate::register::words::{self, Pill};
use crate::shell::agent_panel;
use crate::ui::{self, PressExt as _};
use gpui::{
    AccessibleAction, AnyElement, Context, Div, IntoElement, Render, Role, SharedString, Stateful,
    Window, anchored, deferred, div, point, prelude::*, px, uniform_list,
};
use gpui_component::Disableable as _;
use gpui_component::button::ButtonVariants as _;
use gpui_component::scroll::Scrollbar;
use std::time::Instant;

impl AccountPage {
    // ---- header --------------------------------------------------------------------------------

    fn header(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = tokens(cx);
        let name = self.name();
        let detail = self.detail.as_ref();
        // What is set, in labelled fields (purser#1489): Last synced once the connection is read.
        let last = match &self.connection {
            Some(c) => match c.last_fetch_at.as_deref() {
                Some(ts) => words::LastSync::At(ts),
                None => words::LastSync::Never,
            },
            None => words::LastSync::Unknown,
        };
        let fields = detail
            .map(|d| words::fields(d, last, crate::agent::time::now()))
            .unwrap_or_default();
        let type_icon = detail.map(|d| {
            let name = words::type_name(d);
            let icon = crate::accounts::icon_for(
                &d.account_type,
                d.asset.as_ref().and_then(|a| a.kind.as_deref()),
            );
            ui::hinted("account-type", &self.type_focus, name.clone(), window, cx)
                .role(Role::Image)
                .aria_label(name)
                .p(px(2.0))
                .text_color(hsla(t.text_secondary))
                .child(gpui_component::Icon::new(
                    crate::pages::accounts::icon_name(icon),
                ))
        });
        let band = detail.and_then(words::summary).is_some();
        let balance = (!band)
            .then(|| {
                detail
                    .and_then(|d| d.balance.as_deref())
                    .and_then(crate::money::Amount::parse)
                    .map(|a| a.display_in(&self.currency()))
            })
            .flatten();
        let running = self.sync == Sync::Running;
        let chart_shown = self.chart_shown();
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .id("breadcrumb")
                    .role(Role::Navigation)
                    .aria_label("Breadcrumb")
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_sm()
                    .text_color(hsla(t.text_secondary))
                    .child(tag(
                        "breadcrumb-accounts",
                        ui::button("breadcrumb-accounts", "Accounts")
                            .on_press(|w, cx| crate::shell::navigate(Route::Accounts, w, cx)),
                    ))
                    .child("›")
                    .child(name.clone()),
            )
            .child(
                div().flex().items_end().justify_between().gap_4().child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .children(type_icon)
                                .child(
                                    ui::heading("page-title", 1, name.clone())
                                        .text_xl()
                                        .font_weight(gpui::FontWeight::BOLD),
                                )
                                .when(detail.is_some_and(|d| d.hidden_at.is_some()), |d| {
                                    d.child(badge("hidden", t.text_secondary, cx))
                                })
                                .when(detail.is_some_and(|d| d.closed_at.is_some()), |d| {
                                    d.child(badge("closed", t.warning, cx))
                                })
                                // The balance, right, beside the name (an account without the
                                // summary band); the facts line below has the full width.
                                .when_some(balance, |d, b| {
                                    d.child(div().flex_1()).child(
                                        div()
                                            .id("account-balance")
                                            .flex_shrink_0()
                                            .role(Role::Group)
                                            .aria_label(format!("Balance {b}"))
                                            .flex()
                                            .items_baseline()
                                            .gap_2()
                                            .child(note("Balance", cx))
                                            .child(
                                                div()
                                                    .text_xl()
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .child(b),
                                            ),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_3()
                                .when(!fields.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .id("account-fields")
                                            .debug_selector(|| "account-fields".to_string())
                                            .role(Role::List)
                                            .aria_label("Account facts")
                                            .flex()
                                            .flex_wrap()
                                            .items_end()
                                            .gap_x_6()
                                            .gap_y_2()
                                            .children(fields.into_iter().enumerate().map(
                                                |(i, (label, value))| field(i, label, value, cx),
                                            )),
                                    )
                                })
                                // The chart folds (#50, L55): its button says what it does.
                                .when(self.chart.is_some(), |d| {
                                    d.child(tag(
                                        "account-chart-toggle",
                                        ui::command_button(
                                            "account-chart-toggle",
                                            if chart_shown {
                                                "Hide chart"
                                            } else {
                                                "Show chart"
                                            },
                                            crate::commands::CommandId::ToggleChart,
                                        )
                                        .outline()
                                        .on_press(
                                            ui::pressed(cx, |this, w, cx| this.toggle_chart(w, cx)),
                                        ),
                                    ))
                                })
                                .when(self.syncable(), |d| {
                                    d.child(tag(
                                        "account-sync-now",
                                        ui::command_button(
                                            "account-sync-now",
                                            if running { "Syncing…" } else { "Sync now" },
                                            crate::commands::CommandId::SyncNow,
                                        )
                                        .outline()
                                        .disabled(running)
                                        .tooltip("Syncs every account this connection fills")
                                        .on_press(ui::pressed(cx, |this, _, cx| this.sync_now(cx))),
                                    ))
                                }),
                        )
                        .children(match &self.sync {
                            Sync::Done(line) => {
                                Some(status("account-sync-result", line.clone(), cx))
                            }
                            Sync::Failed(e) => Some(error("account-sync-failed", e.clone(), cx)),
                            _ => None,
                        })
                        .children(
                            self.detail_error
                                .clone()
                                .map(|e| error("account-error", e, cx)),
                        ),
                ),
            )
            .into_any_element()
    }

    fn band(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = tokens(cx);
        let s = words::summary(self.detail.as_ref()?)?;
        let card_text = |lines: &[(String, String)], title: &str| {
            let mut out = title.to_string();
            for (k, v) in lines {
                out.push_str(&format!("\n{k}: {v}"));
            }
            out
        };
        let mut purser_tip = card_text(&s.purser_card, "Purser balance, today");
        if !s.purser_card.is_empty() {
            purser_tip.push_str("\nTransactions dated after today are not counted.");
        }
        let online_tip = card_text(&s.online_card, "Online balance");
        let figure = |text: String| {
            div()
                .text_2xl()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(text)
        };
        let pill = s.pill.clone().map(|p| match p {
            Pill::NotCleared(words) => tag(
                "band-not-cleared",
                ui::button("band-not-cleared", format!("{words} →"))
                    .outline()
                    .toggled(self.filters.view == View::NotCleared)
                    .on_press(ui::pressed(cx, |this, w, cx| {
                        this.filters = crate::register::views::Filters {
                            view: View::NotCleared,
                            ..Default::default()
                        };
                        this.search.update(cx, |s, cx| s.set_value("", w, cx));
                        this.set_dates("", "", w, cx);
                        this.day_filter = None;
                        this.filters_changed(cx);
                    })),
            )
            .into_any_element(),
            other => div()
                .id("band-pill")
                .role(Role::Status)
                .aria_label(other.words())
                .px_3()
                .py_1()
                .rounded_full()
                .border_1()
                .border_color(hsla(t.border))
                .text_xs()
                .text_color(hsla(if other == Pill::Same {
                    t.positive
                } else {
                    t.text_secondary
                }))
                .child(if other == Pill::Same {
                    "✓ Same".to_string()
                } else {
                    other.words()
                })
                .into_any_element(),
        });
        let purser_label = format!("Purser balance {}, today. {}", s.purser, s.purser_spoken);
        Some(
            div()
                .id("balance-summary")
                .role(Role::Region)
                .aria_label("Balance summary")
                .flex()
                .items_center()
                .justify_between()
                .gap_4()
                .px_4()
                .py_3()
                .rounded_md()
                .border_1()
                .border_color(hsla(t.border))
                .bg(hsla(t.raised))
                .child(
                    div()
                        .id("band-purser")
                        .role(Role::Group)
                        .aria_label(purser_label)
                        .tab_stop(true)
                        .tooltip(move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(purser_tip.clone()).build(w, cx)
                        })
                        .flex()
                        .flex_col()
                        .child(note("Purser balance", cx))
                        .child(figure(s.purser.clone()))
                        .child(note("today", cx))
                        .when_some(s.credit.clone(), |d, (words, over)| {
                            d.child(
                                div()
                                    .text_xs()
                                    .text_color(hsla(if over {
                                        t.negative
                                    } else {
                                        t.text_secondary
                                    }))
                                    .child(words),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .children(pill)
                        .when_some(s.difference.clone(), |d, diff| d.child(note(diff, cx))),
                )
                .child(match &s.online {
                    Some(online) => {
                        let as_of = s.as_of.clone();
                        let label = format!(
                            "Online balance {online}{}",
                            as_of
                                .as_ref()
                                .map(|(a, _)| format!(", {a}"))
                                .unwrap_or_default()
                        );
                        div()
                            .id("band-online")
                            .role(Role::Group)
                            .aria_label(label)
                            .tab_stop(true)
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(online_tip.clone())
                                    .build(w, cx)
                            })
                            .flex()
                            .flex_col()
                            .items_end()
                            .child(note("Online balance", cx))
                            .child(figure(online.clone()))
                            .when_some(as_of, |d, (a, stale)| {
                                d.child(
                                    div()
                                        .text_xs()
                                        .text_color(hsla(if stale {
                                            t.warning
                                        } else {
                                            t.text_secondary
                                        }))
                                        .child(a),
                                )
                            })
                            .into_any_element()
                    }
                    None if s.no_bank_balance => {
                        note("The bank sent no balance to compare", cx).into_any_element()
                    }
                    None => div().into_any_element(),
                })
                .into_any_element(),
        )
    }

    // ---- toolbar -------------------------------------------------------------------------------

    fn tabs(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = tokens(cx);
        let count = self
            .detail
            .as_ref()
            .and_then(|d| d.bank_snapshot.as_ref())
            .and_then(|s| s.figures())
            .map(|f| f.not_cleared_count);
        let mut tabs = div()
            .id("register-views")
            .role(Role::TabList)
            .aria_label("View")
            .flex()
            .gap_1()
            .border_b_1()
            .border_color(hsla(t.border));
        for v in View::ALL {
            let selected = self.filters.view == v;
            let label = match (v, count) {
                (View::NotCleared, Some(n)) => format!("{} {n}", v.label()),
                _ => v.label().to_string(),
            };
            let id = format!("view-{}", v.key());
            tabs = tabs.child(tag(
                id.clone(),
                ui::button(id, label)
                    .toggled(selected)
                    .tooltip(v.hint())
                    .on_press(ui::pressed(cx, move |this, _, cx| {
                        this.choose_view(v, Shown::All, cx)
                    })),
            ));
        }
        tabs.into_any_element()
    }

    fn filters_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = tokens(cx);
        let reviews = self.review_count;
        let review_label = if reviews > 0 {
            format!("Needs review {reviews}")
        } else {
            "Needs review".into()
        };
        let can_add = self.detail.as_ref().is_some_and(|d| d.can_add());
        let bad_date = |i: usize| {
            let v = self.dates[i].read(cx).value().to_string();
            !crate::register::views::valid_day(&v)
        };
        let bad_dates = bad_date(0) || bad_date(1);
        div()
            .id("register-filters")
            .role(Role::Toolbar)
            .aria_label("Filters")
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                div()
                    .id("register-search")
                    .role(Role::Search)
                    .flex()
                    .items_center()
                    .gap_1()
                    .w(px(280.0))
                    .child(
                        div().flex_1().min_w_0().child(text_input(
                            "register-search-input",
                            "Search transactions",
                            &self.search,
                        )),
                    )
                    .child(tag(
                        "search-help",
                        ui::button("search-help", "?")
                            .accessibility_label("Search syntax")
                            .toggled(self.help_open)
                            .tooltip("Search syntax")
                            .on_press(ui::pressed(cx, |this, _, cx| {
                                this.help_open = !this.help_open;
                                cx.notify();
                            })),
                    )),
            )
            .when(self.filters.view == View::All, |d| {
                let mut seg = div()
                    .id("register-status")
                    .role(Role::RadioGroup)
                    .aria_label("Status")
                    .flex()
                    .gap_1();
                for s in Shown::ALL {
                    let id = format!("status-{}", s.label().to_lowercase());
                    seg = seg.child(tag(
                        id.clone(),
                        ui::button(id, s.label())
                            .toggled(self.filters.shown == s)
                            .on_press(ui::pressed(cx, move |this, _, cx| {
                                this.choose_view(View::All, s, cx)
                            })),
                    ));
                }
                d.child(seg)
            })
            .child(
                div()
                    .id("register-dates")
                    .role(Role::Group)
                    .aria_label("Dates")
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(div().w(px(120.0)).child(text_input("register-start", "Start date", &self.dates[0])))
                    .child("–")
                    .child(div().w(px(120.0)).child(text_input("register-end", "End date", &self.dates[1]))),
            )
            .child(tag(
                "needs-review",
                ui::button("needs-review", review_label.clone())
                    .accessibility_label(if reviews > 0 {
                        format!("Needs review, {reviews} {}", if reviews == 1 { "row" } else { "rows" })
                    } else {
                        "Needs review".into()
                    })
                    .outline()
                    .toggled(self.filters.review_only)
                    .tooltip("A bank-sync row with no category, or a reconciliation adjustment nobody has explained or accepted.")
                    .on_press(ui::pressed(cx, |this, _, cx| {
                        this.filters.review_only = !this.filters.review_only;
                        this.filters_changed(cx);
                    })),
            ))
            .child(tag(
                "show-voided",
                ui::button("show-voided", "Show voided")
                    .outline()
                    .toggled(self.filters.show_voided)
                    .tooltip("Rows you voided: a duplicate or an information-only row the bank sent. They count zero.")
                    .on_press(ui::pressed(cx, |this, _, cx| {
                        this.filters.show_voided = !this.filters.show_voided;
                        this.filters_changed(cx);
                    })),
            ))
            .when(can_add, |d| {
                d.child(tag(
                    "add-transaction",
                    ui::command_button("add-transaction", "Add transaction", crate::commands::CommandId::AddItem)
                        .primary()
                        .toggled(self.adding.is_some())
                        .on_press(ui::pressed(cx, |this, w, cx| this.toggle_add(w, cx))),
                ))
            })
            .when(bad_dates, |d| {
                d.child(div().text_xs().text_color(hsla(t.warning)).child("Type dates as YYYY-MM-DD."))
            })
            .into_any_element()
    }

    fn search_help(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.help_open.then(|| row_draw::search_help(cx))
    }

    fn add_form(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let a = self.adding.as_ref()?;
        let detail = self.detail.as_ref()?;
        let t = tokens(cx);
        let draft: AddDraft = self.add_draft(cx)?;
        let ok = draft.can_save(detail, &self.accounts);
        let help = draft.help(detail, &self.accounts);
        let mut dir = div()
            .id("add-direction")
            .role(Role::RadioGroup)
            .aria_label("Direction")
            .flex()
            .gap_1();
        for (key, label) in DIRECTIONS {
            let is_in = key == "in";
            let id = format!("add-direction-{key}");
            dir = dir.child(tag(
                id.clone(),
                ui::button(id, label)
                    .toggled(a.draft.money_in == is_in)
                    .on_press(ui::pressed(cx, move |this, _, cx| {
                        if let Some(a) = &mut this.adding {
                            a.draft.money_in = is_in;
                        }
                        cx.notify();
                    })),
            ));
        }
        let save_id = if ok { "add-save" } else { "add-save-off" };
        Some(
            div()
                .id("add-form")
                .debug_selector(|| "add-form".to_string())
                .role(Role::Form)
                .aria_label("Add transaction")
                .on_action(cx.listener(|this, _: &Send, w, cx| this.save_add(w, cx)))
                .on_action(cx.listener(|this, _: &Dismiss, w, cx| this.toggle_add(w, cx)))
                .p_3()
                .rounded_md()
                .border_1()
                .border_color(hsla(t.border))
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(div().w(px(130.0)).child(text_input(
                            "add-date",
                            "Date",
                            &a.inputs[0],
                        )))
                        .child(div().w(px(220.0)).child(text_input(
                            "add-payee",
                            "Payee (optional)",
                            &a.inputs[1],
                        )))
                        .child(div().w(px(240.0)).child(text_input(
                            "add-memo",
                            "Memo (optional)",
                            &a.inputs[2],
                        ))),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(
                            div().w(px(260.0)).child(
                                tag(
                                    "add-category",
                                    a.category.element("add-category", "Category or account"),
                                )
                                .w_full(),
                            ),
                        )
                        .child(dir)
                        .child(div().w(px(120.0)).child(text_input(
                            "add-amount",
                            "Amount",
                            &a.inputs[3],
                        )))
                        .child(tag(
                            save_id,
                            ui::button(save_id, if a.busy { "Saving…" } else { "Save" })
                                .primary()
                                .disabled(!ok || a.busy)
                                .on_press(ui::pressed(cx, |this, w, cx| this.save_add(w, cx))),
                        ))
                        .child(tag(
                            "add-cancel",
                            ui::button("add-cancel", "Cancel")
                                .on_press(ui::pressed(cx, |this, w, cx| this.toggle_add(w, cx))),
                        )),
                )
                .when(!help.is_empty(), |d| d.child(note(help, cx)))
                .children(a.error.clone().map(|e| error("add-error", e, cx)))
                .into_any_element(),
        )
    }

    // ---- the list ------------------------------------------------------------------------------

    /// The row the keyboard is on: the focused row, while the register has the focus and no
    /// menu or sheet is open over it.
    pub(crate) fn keyboard_row(&self, window: &Window, cx: &gpui::App) -> Option<usize> {
        if self.menu.is_some() || self.sheet.is_some() || !self.focus.contains_focused(window, cx) {
            return None;
        }
        Some(self.selected)
    }

    /// The card the keyboard shows: the focused row's split card (its id), else its first
    /// recommendation's preview (`<id>#<kind>`, purser#1486).
    pub(crate) fn keyboard_split(&self, window: &Window, cx: &gpui::App) -> Option<String> {
        let t = self.paged.get(self.keyboard_row(window, cx)?)?;
        if t.split_lines > 0 && !t.split_brief.is_empty() {
            return Some(t.id.clone());
        }
        let v = self.row_view(t);
        v.recommended
            .first()
            .map(|r| format!("{}#{}", t.id, r.kind.key()))
    }

    fn row(
        &self,
        ix: usize,
        now: Instant,
        agent: &SharedString,
        keyboard: Option<&str>,
        keyboard_row: Option<usize>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = tokens(cx);
        let n = self.paged.len();
        let selected = ix == self.selected;
        let in_selection = self.extra.contains(&ix);
        // The layout the heads were drawn with this frame, so the two always agree (L52).
        let compact = self.heads_compact.get();
        let clearing = self.shows_clearing();
        let base = row_draw::frame("row", ix, n, selected, compact, cx);
        let Some(tx) = self.paged.get(ix).cloned() else {
            return row_draw::loading(base, ix, n, cx).into_any_element();
        };
        let v = self.row_view(&tx);
        let glow = self.glows.get(&tx.id, now);
        let previous = glow.map(|(g, _)| g.previous.clone()).unwrap_or_default();
        let tint = row_draw::tint(glow, cx);
        let by_agent = glow.is_some_and(|(g, _)| g.by_agent);
        let mut label = self.row_label(&tx, &v, agent, now);
        if in_selection {
            label.push_str(", in the selection");
        }
        let mark = v.clearing.clone();
        let probe = row_draw::probe_for("register", ix, cx);
        let picking = self.picking.as_ref().filter(|(pid, _)| *pid == tx.id);
        // The category cell's first line.
        let category: AnyElement = match (&v.cell, picking) {
            (_, Some((_, picker))) => tag(
                format!("row-{ix}-category-picker"),
                picker.element(
                    format!("row-{ix}-category-picker"),
                    &format!("Category for {}", v.name),
                ),
            )
            .w(px(220.0))
            // Within the column (a narrow list's is 170 px), which clips what runs past it.
            .max_w_full()
            .into_any_element(),
            (Cell::Picker { uncategorized, .. }, None) => {
                let words = v.category_words(&self.names);
                let tx2 = tx.clone();
                // The button keeps to its column: a long category ends in an ellipsis (its
                // accessible name keeps the words whole) and the tooltip shows them (#49).
                let tip = SharedString::from(words.clone());
                let name = format!("row-{ix}-category");
                div()
                    .id(("row-category-cell", ix))
                    .debug_selector(move || name.clone())
                    .relative()
                    .min_w_0()
                    .max_w_full()
                    .overflow_hidden()
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                    })
                    .children(row_draw::probe_el(probe, "category_button", None))
                    .child(
                        ui::button(format!("row-{ix}-category"), words.clone())
                            .accessibility_label(format!("Category for {}: {words}", v.name))
                            .max_w_full()
                            .when(*uncategorized, |b| b.outline())
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.selected = ix;
                                this.open_picker(&tx2, w, cx)
                            })),
                    )
                    .into_any_element()
            }
            (
                Cell::Split {
                    label, card, said, ..
                },
                None,
            ) => {
                let tx2 = tx.clone();
                let split_name = format!("row-{ix}-split");
                let button = div()
                    .debug_selector(move || split_name.clone())
                    .max_w_full()
                    .child(
                        ui::button(format!("row-{ix}-split"), label.clone())
                            .max_w_full()
                            .outline()
                            .accessibility_label(if said.is_empty() {
                                label.clone()
                            } else {
                                format!("{label}. {said}")
                            })
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.selected = ix;
                                this.act(&tx2, Action::Split, w, cx)
                            })),
                    );
                let cell = div()
                    .id(("row-split-cell", ix))
                    .min_w_0()
                    .max_w_full()
                    .overflow_hidden()
                    .child(button);
                match card {
                    // The card on hover and on keyboard focus (decision 210).
                    Some(card) => {
                        let track = selected || self.split_cards.hovering(&tx.id);
                        let get: fn(&mut Self) -> &mut SplitCards = |p| &mut p.split_cards;
                        let overlay =
                            self.split_cards
                                .overlay(&tx.id, keyboard, card, &self.currency(), get, cx);
                        self.split_cards
                            .trigger(&tx.id, cell, track, get, cx)
                            .children(overlay)
                            .into_any_element()
                    }
                    // A row whose lines did not come with it ("Split (n)").
                    None => cell
                        .tooltip(|w, cx| {
                            gpui_component::tooltip::Tooltip::new(
                                "A split row: one bank amount across categories and accounts. Open to edit its lines.",
                            )
                            .build(w, cx)
                        })
                        .into_any_element(),
                }
            }
            (Cell::Fixed(tag_), None) => div()
                .min_w_0()
                .truncate()
                .text_sm()
                .text_color(hsla(t.text_secondary))
                .child(tag_.label.clone())
                .into_any_element(),
        };
        // The category cell's second line: decisions, "Changed from · Undo", the AI's words.
        let second: Option<AnyElement> = if let Some(prev) = self.corrected.get(&tx.id) {
            let was_words = self.names.value_label(prev, v.credit);
            let id2 = tx.id.clone();
            Some(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_xs()
                    .text_color(hsla(t.text_secondary))
                    .child(format!("Changed from {was_words} ·"))
                    .child(tag(
                        format!("row-{ix}-undo"),
                        ui::button(format!("row-{ix}-undo"), "Undo")
                            .accessibility_label(format!("Undo: back to {was_words}"))
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.undo_correction(&id2, cx)),
                            ),
                    ))
                    .into_any_element(),
            )
        } else if let Some(words) = self.ai_words.get(&tx.id) {
            Some(
                div()
                    .id(("row-ai", ix))
                    .role(Role::Status)
                    .aria_label(words.clone())
                    .text_xs()
                    .truncate()
                    .text_color(hsla(t.text_secondary))
                    .child(words.clone())
                    .into_any_element(),
            )
        } else if !v.decisions.is_empty() || !v.recommended.is_empty() {
            let mut d = div().flex().items_center().gap_1();
            // The recommendations (purser#1486): each a chip whose preview opens on hover and
            // while the row holds the keyboard focus. A recommended split's chip is a button (it
            // opens the card on Needs attention, L62); a match's or a transfer's is words, its
            // decisions the buttons after it.
            for r in &v.recommended {
                let key = format!("{}#{}", tx.id, r.kind.key());
                let label = r.kind.label();
                let said = format!("{label}. {}", r.words);
                let chip_id = format!("row-{ix}-rec-{}", r.kind.key());
                let chip: AnyElement = if r.kind == RecKind::Split {
                    let tx2 = tx.clone();
                    tag(
                        chip_id.clone(),
                        ui::button(chip_id.clone(), label)
                            .outline()
                            .accessibility_label(said)
                            .on_press(ui::pressed(cx, move |this, w, cx| {
                                this.selected = ix;
                                this.act(&tx2, Action::RecommendedSplit, w, cx)
                            })),
                    )
                    .into_any_element()
                } else {
                    div()
                        .id(SharedString::from(chip_id.clone()))
                        .debug_selector(move || chip_id.clone())
                        .role(Role::Label)
                        .aria_label(said)
                        .flex_shrink_0()
                        .text_xs()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(hsla(t.accent))
                        .underline()
                        .child(label)
                        .into_any_element()
                };
                let cell = div()
                    .id(SharedString::from(format!(
                        "row-rec-cell-{ix}-{}",
                        r.kind.key()
                    )))
                    .flex_shrink_0()
                    .child(chip);
                let track = selected || self.split_cards.hovering(&key);
                let get: fn(&mut Self) -> &mut SplitCards = |p| &mut p.split_cards;
                let overlay = self.split_cards.preview_overlay(
                    &key,
                    keyboard,
                    &r.preview,
                    &self.currency(),
                    get,
                    cx,
                );
                d = d.child(
                    self.split_cards
                        .trigger(&key, cell, track, get, cx)
                        .children(overlay),
                );
            }
            for dec in v.decisions.clone() {
                let tx2 = tx.clone();
                let bid = format!("row-{ix}-{}", dec.key());
                let mut b = ui::button(bid.clone(), dec.label()).outline();
                if dec.primary() {
                    b = b.primary();
                }
                if let Some(h) = dec.hint() {
                    b = b.tooltip(h);
                }
                if dec == Decision::SendToAi {
                    b = b.accessibility_label(format!("Send {} to AI for categorization", v.name));
                }
                d = d.child(tag(
                    bid,
                    b.on_click(cx.listener(move |this, _, w, cx| {
                        this.selected = ix;
                        this.decide(&tx2, dec, w, cx)
                    })),
                ));
            }
            Some(d.into_any_element())
        } else if let Some((amount, cat)) = &v.remainder {
            Some(
                note(format!("split {amount} {cat}"), cx)
                    .text_xs()
                    .into_any_element(),
            )
        } else {
            None
        };
        base.aria_label(label)
            .cursor_pointer()
            .when(selected || in_selection, |d| d.bg(hsla(t.selected_row)))
            .when_some(tint, |d, c| d.bg(c))
            .when(v.dimmed, |d| d.opacity(0.6))
            .on_click(cx.listener(move |this, e: &gpui::ClickEvent, window, cx| {
                window.focus(&this.focus, cx);
                if e.modifiers().shift {
                    this.toggle_row(ix, cx);
                } else {
                    this.select(ix, cx);
                    if e.click_count() >= 2 {
                        this.open_selected(window, cx);
                    }
                }
            }))
            .on_a11y_action(AccessibleAction::Focus, {
                let this = cx.entity().downgrade();
                move |_, window, cx| {
                    this.update(cx, |this, cx| {
                        window.focus(&this.focus, cx);
                        this.select(ix, cx);
                    })
                    .ok();
                }
            })
            // Assistive technology's "activate" opens the row, as Enter does: its menu (L47).
            .on_a11y_action(AccessibleAction::Click, {
                let this = cx.entity().downgrade();
                move |_, window, cx| {
                    this.update(cx, |this, cx| {
                        window.focus(&this.focus, cx);
                        this.select(ix, cx);
                        this.open_selected(window, cx);
                    })
                    .ok();
                }
            })
            // The cleared mark, on an account the bank compares (the web's `showClearing`).
            .when(clearing, |d| {
                d.child(
                    div()
                        .id(("row-mark", ix))
                        .w(px(18.0))
                        .flex_shrink_0()
                        .text_color(hsla(match mark.as_ref().map(|(s, _)| s.as_str()) {
                            Some("cleared") => t.positive,
                            Some("pending") => t.warning,
                            _ => t.text_secondary,
                        }))
                        .when_some(mark.clone(), |d, (s, words)| {
                            d.tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(words.clone()).build(w, cx)
                            })
                            .child(match s.as_str() {
                                "cleared" => "✓",
                                "pending" => "◐",
                                _ => "○",
                            })
                        }),
                )
            })
            // The date.
            .child(row_draw::date_cell(
                &tx.date,
                &previous,
                self.cols.date,
                probe,
                cx,
            ))
            // The payee, its second line and tags.
            // The schedule icon's explainer while the keyboard is on the row and no other card
            // shows (purser#1485, L61).
            .child(row_draw::payee_cell(
                ix,
                &tx.id,
                &v,
                &previous,
                by_agent,
                agent,
                probe,
                keyboard_row == Some(ix) && keyboard.is_none_or(|k| !k.starts_with(&tx.id)),
                cx,
            ))
            // The category: its words end in an ellipsis rather than run into the amount.
            .child(
                div()
                    .w(px(category_width(compact)))
                    .min_w(px(CATEGORY_MIN))
                    .flex_shrink(1.0)
                    .relative()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .overflow_hidden()
                    .child(
                        div()
                            .relative()
                            .flex()
                            .items_center()
                            .gap_1()
                            .min_w_0()
                            .child(category),
                    )
                    .children(second)
                    .children(row_draw::probe_el(probe, "category", None)),
            )
            // The amount.
            .child(row_draw::amount_cell(
                &v,
                &previous,
                self.cols.amount,
                probe,
                cx,
            ))
            // The balance (left out of a narrow list: it is in the row's spoken name).
            .when(!compact, |d| {
                d.child(
                    div()
                        .min_w(self.cols.balance)
                        .flex_shrink_0()
                        .flex()
                        .justify_end()
                        .text_base()
                        .text_color(hsla(t.text_secondary))
                        .child(
                            div()
                                .relative()
                                .whitespace_nowrap()
                                .children(v.balance.clone())
                                .children(row_draw::probe_el(
                                    probe,
                                    "balance",
                                    v.balance.clone().map(SharedString::from),
                                )),
                        ),
                )
            })
            // History and the row's menu (a narrow list keeps History in the menu only).
            .child(
                div()
                    .w(px(if compact { 36.0 } else { 96.0 }))
                    .flex_shrink_0()
                    .flex()
                    .justify_end()
                    .gap_1()
                    .when(!compact, |d| {
                        d.child(tag(
                            format!("row-{ix}-history"),
                            ui::button(format!("row-{ix}-history"), "History")
                                .accessibility_label(format!("History of {}", v.name))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.selected = ix;
                                    let t = this.paged.get(ix).cloned();
                                    if let Some(t) = t {
                                        this.open_history(&t, cx);
                                    }
                                })),
                        ))
                    })
                    .child(tag(
                        format!("row-{ix}-more"),
                        ui::button(format!("row-{ix}-more"), "⋯")
                            .accessibility_label(format!("More actions for {}", v.name))
                            .on_click(cx.listener(move |this, _, w, cx| this.open_menu(ix, w, cx))),
                    ))
                    .children(row_draw::probe_el(probe, "actions", None)),
            )
            .children(row_draw::row_probe(probe, &tx.id))
            .into_any_element()
    }

    /// The cleared column shows on an account with bank figures, as on the web.
    pub(crate) fn shows_clearing(&self) -> bool {
        self.detail
            .as_ref()
            .and_then(|d| d.bank_snapshot.as_ref())
            .and_then(|s| s.figures())
            .is_some()
    }

    /// A list narrower than its columns (the agent panel and a side sheet open beside it)
    /// leaves out the balance column and the row's History button (History stays in its menu).
    pub(crate) fn compact(&self) -> bool {
        let w = self.scroll.0.borrow().base_handle.bounds().size.width;
        w > px(0.0) && w < self.full_width()
    }

    /// The width the register's whole row needs (L47, L52): the padding, the gaps, the cleared
    /// mark, the measured date, amount and balance, the payee's least width, the category and
    /// History with ⋯. A narrower list leaves out the balance and History rather than push ⋯
    /// out of view.
    pub(crate) fn full_width(&self) -> gpui::Pixels {
        full_row_width(self.cols, self.shows_clearing())
    }

    fn column_heads(&self, cx: &mut Context<Self>) -> Div {
        let t = tokens(cx);
        let compact = self.compact();
        self.heads_compact.set(compact);
        div()
            .debug_selector(|| "register-heads".to_string())
            .flex()
            .h(px(28.0))
            .px_3()
            .when(compact, |d| d.gap_1())
            .when(!compact, |d| d.gap_2())
            .items_center()
            .bg(hsla(t.raised))
            .text_color(hsla(t.text_secondary))
            .text_sm()
            .when(self.shows_clearing(), |d| {
                d.child(div().w(px(18.0)).child("✓"))
            })
            .child(div().w(self.cols.date).flex_shrink_0().child("Date"))
            .child(div().flex_1().min_w(px(row_draw::PAYEE_MIN)).child("Payee"))
            .child(
                div()
                    .w(px(category_width(compact)))
                    .min_w(px(CATEGORY_MIN))
                    .flex_shrink(1.0)
                    .child("Category"),
            )
            .child(
                div()
                    .w(self.cols.amount)
                    .flex_shrink_0()
                    .flex()
                    .justify_end()
                    .child("Amount"),
            )
            .when(!compact, |d| {
                d.child(
                    div()
                        .debug_selector(|| "register-head-balance".to_string())
                        .w(self.cols.balance)
                        .flex_shrink_0()
                        .flex()
                        .justify_end()
                        .child("Balance"),
                )
            })
            .child(
                div()
                    .w(px(if compact { 36.0 } else { 96.0 }))
                    .flex_shrink_0(),
            )
    }

    fn list(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        self.cols = crate::pages::columns::RowWidths::measure(window, cx);
        let t = tokens(cx);
        let name = self.name();
        let n = self.paged.len();
        let focused = self.focus.contains_focused(window, cx);
        let now = Instant::now();
        let agent = agent_panel::agent_name(cx);
        let body: AnyElement = if self.paged.total().is_none() {
            match self.paged.failure() {
                Some(e) => error(
                    "register-failed",
                    format!("The register did not load: {e}"),
                    cx,
                ),
                None => note("Loading the register…", cx).p_3().into_any_element(),
            }
        } else if n == 0 {
            let mut d = div()
                .p_3()
                .flex()
                .items_center()
                .gap_1()
                .child(note(words::empty(&self.filters), cx));
            if let Some(dym) = self.paged.did_you_mean.clone() {
                d = d.child(note("Did you mean", cx)).child(tag(
                    "did-you-mean",
                    ui::button("did-you-mean", dym.clone()).on_click(cx.listener(
                        move |this, _, w, cx| {
                            let q = dym.clone();
                            this.search.update(cx, |s, cx| s.set_value(q, w, cx));
                        },
                    )),
                ));
            }
            d.into_any_element()
        } else {
            uniform_list(
                "rows",
                n,
                cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                    // The heads chose the layout from the list's width in the last frame, and
                    // the rows follow them. When this frame's width calls for the other layout
                    // (the agent panel or a sheet just opened or closed), draw again (L52). A
                    // notify while the list draws is not heard: notify on the next frame,
                    // through a weak handle, so a page closed before that frame is let go
                    // (and keeps its register for the next visit, issue #33).
                    if this.compact() != this.heads_compact.get() {
                        let page = cx.entity().downgrade();
                        window.on_next_frame(move |_, cx| {
                            page.update(cx, |_, cx| cx.notify()).ok();
                        });
                    }
                    this.rows_shown(range.clone(), cx);
                    let kb = this.keyboard_split(window, cx);
                    let kb_row = this.keyboard_row(window, cx);
                    this.split_cards.sync(kb.as_deref(), "account", cx);
                    range
                        .map(|ix| this.row(ix, now, &agent, kb.as_deref(), kb_row, cx))
                        .collect()
                }),
            )
            .track_scroll(&self.scroll)
            .flex_1()
            .into_any_element()
        };
        let rows_shown = n > 0 && self.paged.total().is_some();
        div()
            .id("register")
            .role(Role::ListBox)
            .aria_label(format!("{name} register, {n} transactions"))
            .track_focus(&self.focus)
            .key_context(LIST)
            .on_action(
                cx.listener(|this, _: &SelectNext, _, cx| this.select(this.selected + 1, cx)),
            )
            .on_action(cx.listener(|this, _: &SelectPrev, _, cx| {
                this.select(this.selected.saturating_sub(1), cx)
            }))
            .on_action(cx.listener(|this, _: &SelectPageDown, _, cx| {
                this.select(this.selected + this.page_rows(), cx)
            }))
            .on_action(cx.listener(|this, _: &SelectPageUp, _, cx| {
                this.select(this.selected.saturating_sub(this.page_rows()), cx)
            }))
            .on_action(cx.listener(|this, _: &SelectFirst, _, cx| this.select(0, cx)))
            .on_action(cx.listener(|this, _: &SelectLast, _, cx| this.select(usize::MAX, cx)))
            .on_action(cx.listener(|this, _: &OpenItem, window, cx| this.open_selected(window, cx)))
            .on_action(cx.listener(|this, _: &ExtendNext, _, cx| this.extend(true, cx)))
            .on_action(cx.listener(|this, _: &ExtendPrev, _, cx| this.extend(false, cx)))
            .on_action(cx.listener(|this, _: &EditItem, window, cx| {
                if let Some(t) = this.paged.get(this.selected).cloned() {
                    let v = this.row_view(&t);
                    if v.actions.contains(&Action::Edit) {
                        this.act(&t, Action::Edit, window, cx);
                    }
                }
            }))
            // The page's one scroll region (#50, L55): the register fills what the parts above
            // and below it leave, and keeps three rows in a window too short for them.
            .debug_selector(|| "register".to_string())
            .track_scroll(&self.register_box)
            .flex_1()
            .min_h(px(REGISTER_CHROME + 3.0 * ROW_HEIGHT))
            .relative()
            .overflow_hidden()
            .flex()
            .flex_col()
            .border_1()
            .border_color(if focused {
                hsla(t.accent)
            } else {
                hsla(t.border)
            })
            .child(self.column_heads(cx))
            .child(body)
            .when(rows_shown, |d| {
                d.child(Scrollbar::vertical(&self.scroll).id("register-scrollbar"))
            })
    }

    fn footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let total = self.paged.len();
        let (first, last) = page_bounds(self.selected.min(total.saturating_sub(1)), total);
        let words = showing(first, last, total);
        let start = Paged::page_of(self.selected) * crate::register::window::PAGE;
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(status("register-showing", words, cx))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(tag(
                        "register-previous",
                        ui::button("register-previous", "Previous")
                            .outline()
                            .disabled(start == 0)
                            .on_click(cx.listener(|this, _, _, cx| this.page_step(false, cx))),
                    ))
                    .child(tag(
                        "register-next",
                        ui::button("register-next", "Next")
                            .outline()
                            .disabled(start + crate::register::window::PAGE >= total)
                            .on_click(cx.listener(|this, _, _, cx| this.page_step(true, cx))),
                    )),
            )
            .into_any_element()
    }

    // ---- overlays ------------------------------------------------------------------------------

    fn menu_popover(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Menu {
            ix,
            items,
            selected,
            focus,
        } = self.menu.as_ref()?;
        let t = tokens(cx);
        let agent = agent_panel::agent_name(cx);
        let tx = self.paged.get(*ix)?;
        let v = self.row_view(tx);
        let bounds = self.scroll.0.borrow().base_handle.bounds();
        let offset = self.scroll.0.borrow().base_handle.offset();
        let y = bounds.origin.y + offset.y + px(ROW_HEIGHT * (*ix as f32 + 1.0));
        let x = bounds.origin.x + bounds.size.width - px(280.0);
        let mut list = div()
            .id("row-menu")
            .debug_selector(|| "row-menu".to_string())
            .role(Role::Menu)
            .aria_label(format!("More actions for {}", v.name))
            .track_focus(focus)
            .key_context(LIST)
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.menu_move(1, cx)))
            .on_action(cx.listener(|this, _: &SelectPrev, _, cx| this.menu_move(-1, cx)))
            .on_action(cx.listener(|this, _: &OpenItem, w, cx| {
                if let Some(item) = this.menu.as_ref().map(|m| m.items[m.selected]) {
                    this.choose(item, w, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Dismiss, w, cx| this.close_menu(w, cx)))
            .on_mouse_down_out(cx.listener(|this, _, w, cx| this.close_menu(w, cx)))
            .occlude()
            .w(px(260.0))
            .p_1()
            .flex()
            .flex_col()
            .rounded_md()
            .border_1()
            .border_color(hsla(t.border))
            .bg(hsla(t.raised))
            .shadow_md();
        for (i, item) in items.iter().enumerate() {
            let label = match item {
                MenuItem::Ask => format!("Ask {agent} about this"),
                MenuItem::Change => format!("Have {agent} change this"),
                MenuItem::History => "History".to_string(),
                MenuItem::Category => "Change category…".to_string(),
                MenuItem::Act(a) => a.label(v.edit_words).to_string(),
            };
            let destructive = matches!(item, MenuItem::Act(a) if a.destructive());
            let hint = match item {
                MenuItem::Act(a) => a.hint(),
                _ => None,
            };
            let item = *item;
            let sel = i == *selected;
            if i == 3
                || (destructive
                    && !matches!(items.get(i.wrapping_sub(1)), Some(MenuItem::Act(a)) if a.destructive()))
            {
                list = list.child(div().h(px(1.0)).my_1().bg(hsla(t.border)));
            }
            let key = match item {
                MenuItem::Act(a) => a.key().to_string(),
                other => format!("{other:?}").to_lowercase(),
            };
            list = list.child(
                div()
                    .id(SharedString::from(format!("menu-{key}")))
                    .debug_selector(move || format!("menu-{key}"))
                    .role(Role::MenuItem)
                    .aria_label(label.clone())
                    .aria_selected(sel)
                    .when(sel, |d| d.aria_active_descendant())
                    .when_some(hint, |d, h| d.aria_description(h))
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .cursor_pointer()
                    .text_sm()
                    .text_color(hsla(if destructive { t.negative } else { t.text }))
                    .when(sel, |d| d.bg(hsla(t.selected_row)))
                    .on_click(cx.listener(move |this, _, w, cx| this.choose(item, w, cx)))
                    .on_a11y_action(AccessibleAction::Click, {
                        let this = cx.entity().downgrade();
                        move |_, window, cx| {
                            this.update(cx, |this, cx| this.choose(item, window, cx))
                                .ok();
                        }
                    })
                    .child(label),
            );
        }
        Some(
            deferred(
                anchored()
                    .position(point(x, y))
                    .snap_to_window()
                    .child(list),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    pub(crate) fn menu_move(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(m) = &mut self.menu {
            let n = m.items.len() as isize;
            m.selected = ((m.selected as isize + by).rem_euclid(n)) as usize;
            cx.notify();
        }
    }

    fn confirm_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (_, _, words) = self.confirm.as_ref()?;
        let t = tokens(cx);
        let words = words.to_string();
        Some(
            div()
                .id("register-confirm-scrim")
                .absolute()
                .inset_0()
                .flex()
                .justify_center()
                .items_start()
                .pt(px(120.0))
                .bg(gpui::hsla(0.0, 0.0, 0.0, 0.35))
                .on_click(cx.listener(|this, _, w, cx| this.confirmed(false, w, cx)))
                .child(
                    div()
                        .id("register-confirm")
                        .debug_selector(|| "register-confirm".to_string())
                        .role(Role::AlertDialog)
                        .aria_label(words.clone())
                        .on_action(
                            cx.listener(|this, _: &Dismiss, w, cx| this.confirmed(false, w, cx)),
                        )
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .w(px(420.0))
                        .p_4()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .rounded_md()
                        .border_1()
                        .border_color(hsla(t.border))
                        .bg(hsla(t.raised))
                        .child(div().child(words))
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .justify_end()
                                .child(tag(
                                    "register-confirm-cancel",
                                    ui::button("register-confirm-cancel", "Cancel")
                                        .track_focus(&self.confirm_cancel)
                                        .on_click(cx.listener(|this, _, w, cx| {
                                            this.confirmed(false, w, cx)
                                        })),
                                ))
                                .child(tag(
                                    "register-confirm-ok",
                                    ui::button("register-confirm-ok", "OK")
                                        .track_focus(&self.confirm_ok)
                                        .danger()
                                        .on_click(cx.listener(|this, _, w, cx| {
                                            this.confirmed(true, w, cx)
                                        })),
                                )),
                        ),
                )
                .into_any_element(),
        )
    }

    fn sheet_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (id, sheet) = self.sheet.as_ref()?;
        let t = tokens(cx);
        let tx = self.tx(id);
        let v = tx.as_ref().map(|t| self.row_view(t));
        let currency = self.currency();
        let money = |a: Option<&str>| {
            a.and_then(crate::money::Amount::parse)
                .map(|x| x.display_in(&currency))
                .unwrap_or_default()
        };
        let row_words = match (&tx, &v) {
            (Some(t), Some(v)) => format!(
                "{} · {} · {}",
                v.name,
                v.amount,
                crate::bills::dates::format_date(Some(&t.date))
            ),
            _ => String::new(),
        };
        let mut body = div().flex().flex_col().gap_3();
        let mut save: Option<(&'static str, bool)> = Some(("Save", true));
        match sheet {
            Sheet::History { name, lines } => {
                save = None;
                body = body.child(note(
                    format!("Who made {name}, how and when, and the changes since."),
                    cx,
                ));
                match lines {
                    None => body = body.child(note("Loading…", cx)),
                    Some(Err(e)) => body = body.child(error("history-error", e.clone(), cx)),
                    Some(Ok((lines, incomplete))) => {
                        let mut l = div()
                            .id("history-list")
                            .debug_selector(|| "history-list".to_string())
                            .role(Role::List)
                            .aria_label("History")
                            .flex()
                            .flex_col()
                            .gap_2();
                        for (i, h) in lines.iter().enumerate() {
                            let spoken = format!(
                                "{}{}. {}. {}",
                                h.what,
                                h.detail
                                    .as_ref()
                                    .map(|d| format!(": {d}"))
                                    .unwrap_or_default(),
                                h.by,
                                h.when
                            );
                            l = l.child(
                                div()
                                    .id(("history-line", i))
                                    .role(Role::ListItem)
                                    .aria_label(spoken)
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .child(h.what.clone()),
                                    )
                                    .when_some(h.detail.clone(), |d, x| d.child(note(x, cx)))
                                    .child(note(format!("{} · {}", h.by, h.when), cx).text_xs()),
                            );
                        }
                        body = body.child(l);
                        if let Some(n) = incomplete {
                            body = body.child(note(n.clone(), cx));
                        }
                    }
                }
            }
            Sheet::Edit { inputs } => {
                body = body
                    .child(text_input("edit-date", "Date", &inputs[0]))
                    .child(text_input("edit-payee", "Payee", &inputs[1]))
                    .child(text_input("edit-memo", "Memo", &inputs[2]))
                    .child(text_input(
                        "edit-amount",
                        "Amount (negative is money out)",
                        &inputs[3],
                    ))
                    .child(note("The category changes from the row's category.", cx));
            }
            Sheet::Memo { input } => {
                body = body
                    .child(note(
                        "Your own note on this row: the line under its payee. The bank's text stays in its History.",
                        cx,
                    ))
                    .child(text_input("memo-input", "Memo", input));
            }
            Sheet::Override { inputs } => {
                body = body
                    .child(note("This occurrence only:", cx))
                    .child(text_input("override-amount", "Amount", &inputs[0]))
                    .child(text_input("override-date", "Date", &inputs[1]));
            }
            Sheet::Void {
                draft,
                reason,
                duplicate,
                note: n,
                candidates,
            } => {
                let ready = {
                    let mut d = draft.clone();
                    d.note = n.read(cx).value().to_string();
                    d.ready()
                };
                save = Some(("Void", ready));
                body = body
                    .child(note(
                        crate::register::forms::void_question(
                            &money(tx.as_ref().and_then(|t| t.amount.as_deref())),
                            &crate::bills::dates::format_date(tx.as_ref().map(|t| t.date.as_str())),
                        ),
                        cx,
                    ))
                    .child(
                        tag(
                            "void-reason",
                            reason.element("void-reason", "Why it should not count", false),
                        )
                        .w_full(),
                    );
                if draft.reason == "duplicate" {
                    let placeholder = match candidates {
                        None => "Loading…",
                        Some(c) if c.is_empty() => "No row of this amount within 7 days",
                        Some(_) => "Pick the row it repeats",
                    };
                    body = body.child(note(placeholder, cx)).child(
                        tag(
                            "void-duplicate",
                            duplicate.element("void-duplicate", "The row it duplicates", false),
                        )
                        .w_full(),
                    );
                }
                body = body.child(text_input("void-note", draft.note_label(), n));
            }
            Sheet::Accept { note: n } => {
                body = body
                    .child(note(
                        crate::register::forms::accept_question(&money(
                            tx.as_ref().and_then(|t| t.amount.as_deref()),
                        )),
                        cx,
                    ))
                    .child(text_input(
                        "accept-note",
                        "Why the adjustment is right (optional)",
                        n,
                    ));
                save = Some(("Accept adjustment", true));
            }
            Sheet::Split { editor } => {
                save = None;
                body = body.child(editor.clone());
            }
            Sheet::MarkPaid {
                candidates,
                picked,
                transfer,
            } => {
                let no_feed = self
                    .detail
                    .as_ref()
                    .is_some_and(|d| d.connection_id.is_none());
                if no_feed && !transfer {
                    body = body.child(note(
                        format!(
                            "This account has no bank feed, so there is no bank row to match. Paid posts this as entered, {} on {}, and it counts in the balance now.",
                            money(tx.as_ref().and_then(|t| t.amount.as_deref())),
                            crate::bills::dates::format_date(tx.as_ref().map(|t| t.date.as_str()))
                        ),
                        cx,
                    ));
                    save = Some(("Paid", true));
                } else {
                    body = body.child(note(
                        "Pick the bank's row that paid it (two weeks either side):",
                        cx,
                    ));
                    match candidates {
                        None => body = body.child(note("Loading…", cx)),
                        Some(c) if c.is_empty() => {
                            body = body.child(note("No bank row within two weeks.", cx))
                        }
                        Some(c) => {
                            let mut l = div()
                                .id("paid-list")
                                .role(Role::RadioGroup)
                                .aria_label("Bank rows")
                                .flex()
                                .flex_col()
                                .gap_1();
                            for (i, r) in c.iter().enumerate() {
                                let words = format!(
                                    "{} · {} · {}",
                                    crate::bills::dates::format_date(Some(&r.date)),
                                    r.payee
                                        .clone()
                                        .or(r.description.clone())
                                        .unwrap_or_else(|| "no description".into()),
                                    money(r.amount.as_deref())
                                );
                                l = l.child(tag(
                                    format!("paid-{i}"),
                                    ui::button(format!("paid-{i}"), words)
                                        .toggled(i == *picked)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some((_, Sheet::MarkPaid { picked, .. })) =
                                                &mut this.sheet
                                            {
                                                *picked = i;
                                            }
                                            cx.notify();
                                        })),
                                ));
                            }
                            body = body.child(l);
                        }
                    }
                    save = Some((
                        if *transfer { "Link" } else { "Mark paid" },
                        candidates.as_ref().is_some_and(|c| !c.is_empty()),
                    ));
                }
            }
            Sheet::LinkTransfer { auto } => {
                if let Some(r) = v
                    .as_ref()
                    .and_then(|v| v.recommendation(RecKind::Transfer).cloned())
                {
                    body = body
                        .child(div().child(r.preview.sub.clone().unwrap_or_default()))
                        .child(note(r.words.clone(), cx));
                }
                body = body.child(tag(
                    "link-auto",
                    ui::button("link-auto", "Link these automatically from now on")
                        .toggled(*auto)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some((_, Sheet::LinkTransfer { auto })) = &mut this.sheet {
                                *auto = !*auto;
                            }
                            cx.notify();
                        })),
                ));
                save = Some(("Link transfer", true));
            }
            // Find transfer… (purser#1491): the row's pairs over its whole history, each with
            // what it is and its decisions.
            Sheet::FindPairs { found } => {
                save = None;
                match found {
                    None => body = body.child(note("Looking for transfers…", cx)),
                    Some(Err(e)) => body = body.child(error("find-pairs-error", e.clone(), cx)),
                    Some(Ok(f)) if f.is_empty() => {
                        body = body.child(note(
                            "No row on another account looks like the other side of this one.",
                            cx,
                        ))
                    }
                    Some(Ok(f)) => {
                        for (i, c) in f.iter().enumerate() {
                            let words = crate::register::rows::pair_words(id, c, &currency);
                            let (id1, id2) = (id.clone(), id.clone());
                            body = body.child(
                                div()
                                    .id(("find-pair", i))
                                    .role(Role::Group)
                                    .aria_label(words.clone())
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .p_3()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(hsla(t.border))
                                    .bg(hsla(t.raised))
                                    .child(div().text_sm().child(words))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .justify_end()
                                            .gap_1()
                                            .child(tag(
                                                format!("find-pair-{i}-link"),
                                                ui::button(
                                                    format!("find-pair-{i}-link"),
                                                    "Link transfer…",
                                                )
                                                .primary()
                                                .on_press(ui::pressed(cx, move |this, w, cx| {
                                                    this.found_pair(&id1, i, true, w, cx)
                                                })),
                                            ))
                                            .child(tag(
                                                format!("find-pair-{i}-not"),
                                                ui::button(
                                                    format!("find-pair-{i}-not"),
                                                    "Not a transfer",
                                                )
                                                .outline()
                                                .tooltip(
                                                    "These two rows are never linked automatically",
                                                )
                                                .on_press(ui::pressed(cx, move |this, w, cx| {
                                                    this.found_pair(&id2, i, false, w, cx)
                                                })),
                                            )),
                                    ),
                            );
                        }
                    }
                }
            }
        }
        let title = sheet.title();
        Some(
            div()
                .id("row-sheet")
                .debug_selector(|| "row-sheet".to_string())
                .role(Role::Dialog)
                .aria_label(format!("{title}: {row_words}"))
                .track_focus(&self.sheet_focus)
                .on_action(cx.listener(|this, _: &Dismiss, w, cx| this.close_sheet(w, cx)))
                .on_action(cx.listener(|this, _: &Send, w, cx| this.sheet_save(w, cx)))
                .occlude()
                // Over the page's right side, as the Bills & income form (L35, L47): the
                // register keeps its width beneath.
                .absolute()
                .top_0()
                .right_0()
                .bottom_0()
                .w(px(380.0))
                .shadow_lg()
                .p_4()
                .flex()
                .flex_col()
                .gap_3()
                .border_l_1()
                .border_color(hsla(t.border))
                .bg(hsla(t.raised))
                .child(ui::heading("sheet-title", 2, title).font_weight(gpui::FontWeight::BOLD))
                .child(note(row_words, cx))
                // The body scrolls; the title and the buttons stay in view.
                .child(
                    div()
                        .id("row-sheet-body")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(body),
                )
                .children(
                    self.sheet_error
                        .clone()
                        .map(|e| error("sheet-error", e, cx)),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .when_some(save, |d, (label, ok)| {
                            let sid = if ok { "sheet-save" } else { "sheet-save-off" };
                            d.child(tag(
                                sid,
                                ui::button(sid, label)
                                    .primary()
                                    .disabled(!ok || self.sheet_busy)
                                    .on_click(cx.listener(|this, _, w, cx| this.sheet_save(w, cx))),
                            ))
                        })
                        .child(tag(
                            "sheet-cancel",
                            ui::button(
                                "sheet-cancel",
                                if save.is_some() { "Cancel" } else { "Close" },
                            )
                            .on_click(cx.listener(|this, _, w, cx| this.close_sheet(w, cx))),
                        )),
                )
                .into_any_element(),
        )
    }
}

impl Render for AccountPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.bench_frame(window);
        if std::mem::take(&mut self.refocus) {
            window.focus(&self.focus, cx);
        }
        if std::mem::take(&mut self.dates_pending) {
            let (s, e) = (self.filters.start.clone(), self.filters.end.clone());
            self.set_dates(&s, &e, window, cx);
        }
        let now = Instant::now();
        let reduced_motion = Appearance::global(cx).reduced_motion;
        // A glow fades frame by frame; with reduced motion it is a steady tint (no frames).
        if self.glows.prune(now) && !reduced_motion {
            window.request_animation_frame();
        }
        // The chart folds in a short window (#50, L55), measured on the last frame's layout.
        self.fit_chart(window, cx);
        let show_chart = self.chart_shown();
        self.chart_drawn = show_chart;
        self.report_chart(cx);
        self.follow_focus(window, cx);
        let name = self.name();
        let filter = self.day_filter.as_ref().map(chart_words::day);
        let not_cleared = self.filters.view == View::NotCleared;
        let figures = self.detail.as_ref().and_then(|d| d.bank_snapshot.clone());
        let nc_note = not_cleared
            .then(|| {
                figures
                    .as_ref()
                    .and_then(|s| s.figures())
                    .map(words::not_cleared_note)
            })
            .flatten();
        let nc_total = not_cleared
            .then(|| {
                figures.as_ref().and_then(|s| {
                    words::not_cleared_total(s, &self.currency(), self.filters.filtered())
                })
            })
            .flatten();
        let list = self.list(window, cx);
        // Fixed at the top (#50, L55): the header, the band and the chart, then the tabs, the
        // filters and what opens under them. The chart is drawn only while it shows.
        let chart = show_chart
            .then(|| {
                self.chart.clone().map(|c| {
                    div()
                        .id("account-chart")
                        .debug_selector(|| "account-chart".to_string())
                        .track_scroll(&self.chart_box)
                        .child(c)
                })
            })
            .flatten();
        let summary = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(self.header(window, cx))
            .children(self.band(cx));
        let controls = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(self.tabs(cx))
            .child(self.filters_row(cx))
            .children(self.search_help(cx))
            .children(self.add_form(cx))
            .children(self.saved.clone().map(|s| {
                let trade = s == words::TRADE_RULE;
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(status("register-saved", s, cx))
                    .when(trade, |d| {
                        d.child(tag(
                            "register-saved-attention",
                            ui::button("register-saved-attention", "Needs attention").on_press(
                                // The proposed rule waits under Category rules.
                                |w, cx| {
                                    let route = Route::NeedsAttention {
                                        type_key: Some("category_rules".into()),
                                    };
                                    crate::shell::navigate(route, w, cx)
                                },
                            ),
                        ))
                    })
            }))
            .children(self.error.clone().map(|e| error("register-error", e, cx)))
            .when_some(nc_note, |d, n| d.child(note(n, cx)))
            .when_some(filter, |d, day| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_sm()
                        .child(status("register-filter", format!("Showing {day}"), cx))
                        .child(ui::tagged(
                            "register-show-all",
                            ui::button("register-show-all", "Show all days")
                                .on_press(ui::pressed(cx, |this, w, cx| this.clear_day(w, cx))),
                        )),
                )
            });
        // A window too short for these and three register rows scrolls them on their own,
        // beside the register (never around it), so every control stays reachable.
        let top = div()
            .id("account-top")
            .debug_selector(|| "account-top".to_string())
            .flex_shrink(1.0)
            .min_h_0()
            .overflow_x_hidden()
            .overflow_y_scroll()
            .track_scroll(&self.top_scroll)
            .flex()
            .flex_col()
            .gap_3()
            // Its items: the header and band, the chart while it shows, the controls
            // (`AccountPage::top_part` names them).
            .child(summary)
            .children(chart)
            .child(controls);
        // Fixed at the bottom: Not cleared's total and the footer.
        let bottom = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap_3()
            .when_some(nc_total, |d, (label, total)| {
                d.child(
                    div()
                        .id("not-cleared-total")
                        .role(Role::Group)
                        .aria_label(format!("Not cleared total: {label}, {total}"))
                        .flex()
                        .justify_between()
                        .child(div().font_weight(gpui::FontWeight::MEDIUM).child(label))
                        .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(total)),
                )
            })
            .child(self.footer(cx));
        // One scroll region, the register, between the fixed parts (#50, L55).
        let content = div()
            .id("account-content")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .child(top)
            .child(list)
            .child(bottom);
        div()
            .id("page")
            .role(Role::Main)
            .aria_label(name)
            .size_full()
            .relative()
            .flex()
            .on_action(cx.listener(|this, _: &Dismiss, w, cx| {
                let kb = this.keyboard_split(w, cx);
                if this.sheet.is_some() {
                    this.close_sheet(w, cx);
                } else if this.split_cards.dismiss(kb.as_deref()) {
                    // Esc closes the open split card first, as the web's tooltip does.
                    cx.notify();
                } else if this.picking.take().is_some()
                    || std::mem::take(&mut this.help_open)
                    || !this.focus.contains_focused(w, cx)
                {
                    // Esc in a field or a picker goes back to the register.
                    window_focus(this, w, cx);
                    cx.notify();
                } else {
                    cx.propagate();
                }
            }))
            .child(content)
            .children(self.sheet_view(cx))
            .children(self.menu_popover(cx))
            .children(self.confirm_dialog(cx))
    }
}

fn window_focus(this: &AccountPage, window: &mut Window, cx: &mut Context<AccountPage>) {
    window.focus(&this.focus, cx);
}

/// The category column's least width: below its width it gives way, words ending in an
/// ellipsis, before the row runs past the list (L52).
const CATEGORY_MIN: f32 = 80.0;

/// The width a whole register row needs with columns `cols` (L47, L52): the padding, the gaps,
/// the cleared mark (when `clearing`), the measured date, amount and balance, the payee's least
/// width, the category and History with ⋯.
fn full_row_width(cols: crate::pages::columns::RowWidths, clearing: bool) -> gpui::Pixels {
    let mark = if clearing { 18.0 + 8.0 } else { 0.0 };
    px(24.0 + 5.0 * 8.0 + mark + row_draw::PAYEE_MIN + category_width(false) + 96.0)
        + cols.date
        + cols.amount
        + cols.balance
}

/// The width the register's narrowest complete row needs (L52): the compact row, without the
/// balance and History, its category given way to its least width, so the date, the payee's
/// least width, the amount and ⋯ are all whole. The agent panel docks while it leaves this much
/// (L55).
pub(crate) fn compact_row_width(
    cols: crate::pages::columns::RowWidths,
    clearing: bool,
) -> gpui::Pixels {
    let mark = if clearing { 18.0 + 4.0 } else { 0.0 };
    px(24.0 + 4.0 * 4.0 + mark + row_draw::PAYEE_MIN + CATEGORY_MIN + 36.0)
        + cols.date
        + cols.amount
}

/// The account page's width around its register: the content's padding (1rem a side) and the
/// register's border (1px a side).
pub(crate) fn register_inset(rem: gpui::Pixels) -> gpui::Pixels {
    rem * 2.0 + px(2.0)
}

/// The category column's width: it clips its words, so it keeps fixed pixels (L52).
fn category_width(compact: bool) -> f32 {
    if compact { 170.0 } else { 260.0 }
}

/// One labelled fact in the header (purser#1489): a small label over its value, as the web's
/// `Field`; a screen reader hears "Synced through: SimpleFIN".
fn field(i: usize, label: String, value: String, cx: &gpui::App) -> Stateful<Div> {
    let t = tokens(cx);
    div()
        .id(SharedString::from(format!("account-field-{i}")))
        .role(Role::ListItem)
        .aria_label(format!("{label}: {value}"))
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(
            div()
                .text_xs()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(hsla(t.text_secondary))
                .child(label.to_uppercase()),
        )
        .child(
            div()
                .text_sm()
                .font_weight(gpui::FontWeight::MEDIUM)
                .child(value),
        )
}
