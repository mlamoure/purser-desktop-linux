//! Drawing the account page (see `mod.rs` for what it does).

use super::{AccountPage, Part, Pay, REGISTER_CHROME, ROW_HEIGHT, Sheet, Sync};
use crate::appearance::{Appearance, hsla, tokens};
use crate::charts::words as chart_words;
use crate::commands::{
    CopyRows, Dismiss, EditItem, ExtendNext, ExtendPrev, LIST, OpenItem, OpenMenu, SelectAll,
    SelectFirst, SelectLast, SelectNext, SelectPageDown, SelectPageUp, SelectPrev,
};
use crate::kit::controls;
use crate::kit::field::{Field, segmented};
use crate::kit::notice::Notice;
use crate::kit::page_header::PageHeader;
use crate::kit::sheet::Sheet as SideSheet;
use crate::nav::Route;
use crate::pages::bills::widgets::{badge, error, note, status, tag, text_input};
use crate::pages::register_row as row_draw;
use crate::pages::split_card::SplitCards;
use crate::register::forms::{AddDraft, DIRECTIONS};
use crate::register::order::SortBy;
use crate::register::rows::{Action, Cell, Decision, RecKind};
use crate::register::views::{Shown, View};
use crate::register::window::{Paged, page_bounds, showing};
use crate::register::words::{self, Pill};
use crate::shell::agent_panel;
use crate::ui::{self, PressExt as _};
use gpui::Focusable as _;
use gpui::{
    AccessibleAction, AnyElement, Context, Div, IntoElement, Render, Role, SharedString, Stateful,
    Window, div, prelude::*, px, uniform_list,
};
use gpui_component::Disableable as _;
use gpui_component::Selectable as _;
use gpui_component::button::ButtonVariants as _;
use gpui_component::scroll::Scrollbar;
use std::time::Instant;

impl AccountPage {
    // ---- header --------------------------------------------------------------------------------

    /// The page header (`kit::page_header`, §17.4): Back and Forward, Accounts › the name with
    /// its type icon, favorite star and badges, the labelled facts and Sync now, then the balance, Account
    /// options and the page's main action, Add transaction. The sync result and a failed read
    /// show under it.
    fn header(
        &self,
        window: &Window,
        options_button: Option<AnyElement>,
        star: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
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
        let band = detail.and_then(words::summary).is_some();
        let comparison_note = detail.filter(|_| !band).and_then(words::comparison_note);
        let balance = (!band)
            .then(|| {
                detail
                    .and_then(|d| d.balance.as_deref())
                    .and_then(crate::money::Amount::parse)
                    .map(|a| a.display_in(&self.currency()))
            })
            .flatten();
        let method_line = detail.and_then(words::balance_method_line);
        let running = self.sync == Sync::Running;
        let can_add = detail.is_some_and(|d| d.can_add());
        let mut header = PageHeader::new(name.clone()).crumb("Accounts", Route::Accounts);
        if let Some(d) = detail {
            let type_name = words::type_name(d);
            let icon = crate::accounts::icon_for(
                &d.account_type,
                d.asset.as_ref().and_then(|a| a.kind.as_deref()),
            );
            header = header.icon(
                ui::hinted(
                    "account-type",
                    &self.type_focus,
                    type_name.clone(),
                    window,
                    cx,
                )
                .role(Role::Image)
                .aria_label(type_name)
                .p(px(2.0))
                .text_color(hsla(t.text_secondary))
                .child(gpui_component::Icon::new(
                    crate::pages::accounts::icon_name(icon),
                )),
            );
            if let Some(star) = star {
                header = header.badge(star);
            }
            if d.hidden_at.is_some() {
                header = header.badge(badge("hidden", t.text_secondary, cx));
            }
            if d.closed_at.is_some() {
                header = header.badge(badge("closed", t.warning, cx));
            }
            // A brokerage account's kind and tax type, first in the facts line (the web's two
            // badges under the name).
            let pills = words::pills(d);
            if !pills.is_empty() {
                header = header.fact_el(
                    div().id("account-pills").flex().gap_1().children(
                        pills
                            .into_iter()
                            .map(|p| controls::state_pill(p, controls::Tone::Neutral, cx)),
                    ),
                );
            }
        }
        // The facts, one line: "Entered by hand", "Synced through SimpleFIN · Last synced …".
        for (i, (label, value)) in fields.into_iter().enumerate() {
            header = header.fact_el(field(i, label, value, cx));
        }
        if let Some(message) = comparison_note {
            header = header.fact(message);
        }
        // What a brokerage account's balance is made of ("cash $0.00 + holdings as of …").
        if balance.is_some()
            && let Some(line) = method_line.clone()
        {
            header = header.fact(line);
        }
        if self.syncable() {
            header = header.fact_el(tag(
                "account-sync-now",
                controls::command(
                    "account-sync-now",
                    if running { "Syncing…" } else { "Sync now" },
                    crate::commands::CommandId::SyncNow,
                    controls::Kind::Standard,
                )
                .disabled(running)
                .tooltip("Syncs every account this connection fills")
                .on_press(ui::pressed(cx, |this, _, cx| this.sync_now(cx))),
            ));
        }
        // The balance (an account without the summary band), Account options and the loan's or
        // property's own view, beside the main action.
        let menu = div()
            .flex()
            .items_center()
            .gap_3()
            .when_some(balance, |d, b| {
                d.child(
                    div()
                        .id("account-balance")
                        .flex_shrink_0()
                        .role(Role::Group)
                        .aria_label(match &method_line {
                            Some(line) => format!("Balance {b}, {line}"),
                            None => format!("Balance {b}"),
                        })
                        .flex()
                        .flex_col()
                        .items_end()
                        .child(
                            div()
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
                        .when_some(method_line.clone(), |d, line| {
                            d.tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(line.clone()).build(w, cx)
                            })
                        }),
                )
            })
            // Account options: the menu anchored to its button (`cards.rs`).
            .children(options_button);
        header = header.menu(menu);
        if can_add {
            // A loan's or an asset's main action is its card's Record (P2): Add transaction is
            // a standard button there.
            let main = !detail.is_some_and(|d| super::cards::takes_main_action(&d.account_type));
            header = header.action(tag(
                "add-transaction",
                controls::command(
                    "add-transaction",
                    "Add transaction",
                    crate::commands::CommandId::AddItem,
                    if main {
                        controls::Kind::Main
                    } else {
                        controls::Kind::Standard
                    },
                )
                .selected(self.adding.is_some())
                .on_press(ui::pressed(cx, |this, w, cx| this.toggle_add(w, cx))),
            ));
        }
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(header)
            .children(match &self.sync {
                Sync::Done(line) => Some(Notice::success("account-sync-result", line.clone())),
                Sync::Failed(e) => Some(Notice::error("account-sync-failed", e.clone())),
                _ => None,
            })
            .children(
                self.detail_error
                    .clone()
                    .map(|e| Notice::error("account-error", e)),
            )
            .into_any_element()
    }

    fn band(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = tokens(cx);
        let account = self.detail.as_ref()?;
        let s = words::summary(account)?;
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
                .text_lg()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(text)
        };
        let pill = s.pill.clone().map(|p| match p {
            Pill::NotCleared(words) => tag(
                "band-not-cleared",
                ui::button("band-not-cleared", format!("{words} →"))
                    .outline()
                    .selected(self.filters.view == View::NotCleared)
                    .toggled(self.filters.view == View::NotCleared)
                    .on_press(ui::pressed(cx, |this, w, cx| {
                        this.filters = crate::register::views::Filters {
                            view: View::NotCleared,
                            order: this.filters.order,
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
        let purser_label = format!(
            "{} {}, today. {}",
            s.balance_label, s.purser, s.purser_spoken
        );
        Some(
            div()
                .id("balance-summary")
                .role(Role::Region)
                .aria_label("Balance summary")
                .flex()
                .items_center()
                .justify_between()
                .gap_4()
                .px_3()
                .py_1p5()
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
                        .flex_wrap()
                        .items_baseline()
                        .gap_x_2()
                        .child(note(s.balance_label, cx))
                        .child(figure(s.purser.clone()))
                        .child(note("today", cx))
                        .when_some(s.holdings_detail.clone(), |d, detail| {
                            d.child(
                                controls::link("band-holdings", format!("{detail} →"))
                                    .tooltip("Open holdings")
                                    .on_press(ui::pressed(cx, |this, w, cx| {
                                        this.choose_part(
                                            Part::Investments(
                                                crate::pages::investments::AccountTab::Holdings,
                                            ),
                                            w,
                                            cx,
                                        )
                                    })),
                            )
                        })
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
                            .flex_wrap()
                            .items_baseline()
                            .justify_end()
                            .gap_x_2()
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
                    None => match s.unavailable {
                        Some(message) => note(message, cx).into_any_element(),
                        None => div().into_any_element(),
                    },
                })
                .into_any_element(),
        )
    }

    // ---- toolbar -------------------------------------------------------------------------------

    /// The views as tabs (§17.3): All activity, Not cleared with its count, Upcoming, each with
    /// its hint; Show chart / Hide chart (`g`) at the bar's end, where it stays whether the chart
    /// shows or not.
    fn tabs(&self, cx: &mut Context<Self>) -> AnyElement {
        let count = self
            .detail
            .as_ref()
            .and_then(|d| d.bank_snapshot.as_ref())
            .and_then(|s| s.figures())
            .map(|f| f.not_cleared_count);
        let labels: Vec<(View, String)> = View::ALL
            .iter()
            .map(|&v| match (v, count) {
                (View::NotCleared, Some(n)) => (v, format!("{} {n}", v.label())),
                _ => (v, v.label().to_string()),
            })
            .collect();
        let options: Vec<(View, &str)> = labels.iter().map(|(v, l)| (*v, l.as_str())).collect();
        let hints: Vec<&'static str> = View::ALL.iter().map(|v| v.hint(self.has_feed())).collect();
        let bar = controls::hinted_tabs(
            "register-views",
            &options,
            &hints,
            self.filters.view,
            controls::chosen(cx, |this: &mut Self, v: View, _, cx| {
                this.choose_view(v, Shown::All, cx)
            }),
        );
        let chart_shown = self.chart_shown();
        // The chart folds (#50, L55): its button says what it does.
        let toggle = (self.chart.is_some() && !self.payoff_instead).then(|| {
            tag(
                "account-chart-toggle",
                controls::command(
                    "account-chart-toggle",
                    if chart_shown {
                        "Hide chart"
                    } else {
                        "Show chart"
                    },
                    crate::commands::CommandId::ToggleChart,
                    controls::Kind::Quiet,
                )
                .on_press(ui::pressed(cx, |this, w, cx| this.toggle_chart(w, cx))),
            )
        });
        div()
            .debug_selector(|| "register-views".to_string())
            .child(match toggle {
                Some(toggle) => bar.end(toggle),
                None => bar,
            })
            .into_any_element()
    }

    /// One filter row (§17.3): the search with its "?", All / Pending / Posted as a segmented
    /// control (All activity), the dates, Needs review and Show voided as toggle chips, and
    /// Merge… only while split entries wait for this account's bank rows, as the web.
    fn filters_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let reviews = self.review_count;
        let review_label = if reviews > 0 {
            format!("Needs review {reviews}")
        } else {
            "Needs review".into()
        };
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
                        controls::button("search-help", "?", controls::Kind::Quiet)
                            .accessibility_label("Search syntax")
                            .selected(self.help_open)
                            .tooltip("Search syntax")
                            .on_press(ui::pressed(cx, |this, _, cx| {
                                this.help_open = !this.help_open;
                                cx.notify();
                            })),
                    )),
            )
            .when(self.filters.view == View::All, |d| {
                let options: Vec<(Shown, &str)> =
                    Shown::ALL.iter().map(|s| (*s, s.label())).collect();
                d.child(
                    div()
                        .debug_selector(|| "register-status".to_string())
                        .child(controls::segmented(
                            "register-status",
                            &options,
                            self.filters.shown,
                            controls::chosen(cx, |this: &mut Self, s: Shown, _, cx| {
                                this.choose_view(View::All, s, cx)
                            }),
                        )),
                )
            })
            .child(self.dates.clone())
            .child(tag(
                "needs-review",
                controls::toggle_chip("needs-review", review_label, self.filters.review_only)
                    .accessibility_label(if reviews > 0 {
                        format!("Needs review, {reviews} {}", if reviews == 1 { "row" } else { "rows" })
                    } else {
                        "Needs review".into()
                    })
                    .tooltip("A bank transaction with no category, or a reconciliation adjustment nobody has explained or accepted.")
                    .on_press(ui::pressed(cx, |this, _, cx| {
                        this.filters.review_only = !this.filters.review_only;
                        this.filters_changed(cx);
                    })),
            ))
            .child(tag(
                "show-voided",
                controls::toggle_chip("show-voided", "Show voided", self.filters.show_voided)
                    .tooltip("Rows you voided: a duplicate or an information-only transaction the bank sent. They count zero.")
                    .on_press(ui::pressed(cx, |this, _, cx| {
                        this.filters.show_voided = !this.filters.show_voided;
                        this.filters_changed(cx);
                    })),
            ))
            .when(self.merge_waiting(), |d| {
                d.child(tag(
                    "register-merge",
                    controls::button("register-merge", "Match…", controls::Kind::Standard)
                        .tooltip("Match split entries waiting on this account to its bank transactions, which become their record")
                        .on_press(ui::pressed(cx, |this, w, cx| {
                            this.account_options(Some(super::options::Task::Merge), w, cx)
                        })),
                ))
            })
            .into_any_element()
    }

    fn search_help(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.help_open.then(|| row_draw::search_help(cx))
    }

    /// Add transaction in the side sheet over the page's right side (issue #81, L77): labelled
    /// fields in the order a person fills them, the register live beside it.
    fn add_sheet(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let a = self.adding.as_ref()?;
        // While Transactions' Account field reads another account, the form stays, unsaveable.
        let detail = self.detail.as_ref();
        let draft: AddDraft = self.add_draft(cx)?;
        let ok = detail.is_some_and(|d| draft.can_save(d, &self.accounts));
        let help = detail
            .map(|d| draft.help(d, &self.accounts))
            .unwrap_or_default();
        let amount_text = a.inputs[2].read(cx).value().to_string();
        // The web marks the amount invalid as it is typed; here the field says how to fix it.
        let amount_problem = (!amount_text.trim().is_empty() && !draft.amount_ok())
            .then_some(crate::kit::field::AMOUNT_PROBLEM);
        let direction = segmented(
            "add-direction",
            "Direction",
            &DIRECTIONS,
            if a.draft.money_in { "in" } else { "out" },
            cx,
            |this: &mut Self, key, _, cx| {
                if let Some(a) = &mut this.adding {
                    a.draft.money_in = key == "in";
                }
                cx.notify();
            },
        );
        let sheet = SideSheet::new("add-form", "Add transaction")
            .buttons("add")
            .context(self.name())
            .focus(&a.focus)
            .when_some(a.account.as_ref(), |s, account| {
                s.child(
                    Field::new("add-account-field", "Account").child(account.element(
                        "add-account",
                        "Account",
                        false,
                    )),
                )
            })
            .next_on_enter(
                std::iter::once(a.date.focus_handle(cx))
                    .chain(a.inputs.iter().map(|i| i.focus_handle(cx))),
            )
            .child(
                Field::new("add-date-field", "Date")
                    .help(crate::kit::date_field::KEYS_HELP)
                    .child(tag("add-date", a.date.clone()).w_full()),
            )
            .child(
                Field::new("add-payee-field", "Payee")
                    .optional()
                    .child(a.payee.element("add-payee", "Payee", cx)),
            )
            .child(
                Field::new("add-category-field", "Category or account").child(
                    tag(
                        "add-category",
                        a.category.element("add-category", "Category or account"),
                    )
                    .w_full(),
                ),
            )
            .child(
                Field::new("add-amount-field", "Amount")
                    .error(amount_problem)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().w(px(140.0)).child(text_input(
                                "add-amount",
                                "Amount",
                                &a.inputs[2],
                            )))
                            .child(direction),
                    ),
            )
            .child(
                Field::new("add-memo-field", "Memo")
                    .optional()
                    .child(text_input("add-memo", "Memo", &a.inputs[1])),
            )
            .when(!help.is_empty(), |s| s.note(note(help, cx)))
            .error(a.error.clone())
            .save("Save", ok, a.busy)
            .on_save(ui::pressed(cx, |this, w, cx| this.save_add(w, cx)))
            .on_cancel(ui::pressed(cx, |this, w, cx| this.close_add(w, cx)))
            .over_page();
        Some(sheet.render(cx).into_any_element())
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
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = tokens(cx);
        let n = self.paged.len();
        let selected = ix == self.selected;
        let in_selection = self.in_selection(ix);
        // The layout the heads were drawn with this frame, so the two always agree (L52).
        let compact = self.heads_compact.get();
        let clearing = self.shows_clearing();
        let base = row_draw::frame("row", ix, n, selected, compact, cx);
        let Some(tx) = self.paged.get(ix).cloned() else {
            return row_draw::loading(base, ix, n, cx).into_any_element();
        };
        let v = self.row_view(&tx);
        let icon_focus = v
            .schedule
            .as_ref()
            .map(|_| self.schedule_focus.handle(&tx.id, cx));
        // The tags' and a fixed label's tab stops: each explains itself while focused (A12).
        let tag_focus: Vec<gpui::FocusHandle> = (0..v.tags.len())
            .map(|i| self.schedule_focus.handle(&format!("{}#tag{i}", tx.id), cx))
            .collect();
        let fixed_focus = matches!(v.cell, Cell::Fixed(_))
            .then(|| self.schedule_focus.handle(&format!("{}#fixed", tx.id), cx));
        let glow = self.glows.get(&tx.id, now);
        let previous = glow.map(|(g, _)| g.previous.clone()).unwrap_or_default();
        let tint = row_draw::tint(glow, cx);
        let by_agent = glow.is_some_and(|(g, _)| g.by_agent);
        let mut label = self.row_label(&tx, &v, agent, now);
        if in_selection {
            label.push_str(", in the selection");
        }
        let mark = v.clearing.clone();
        let toggle =
            crate::register::rows::clearing_action(&tx).filter(|_| !self.marking.contains(&tx.id));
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
                        // A quiet button: the words read as the row's, a fill on hover and the
                        // ring on focus; Uncategorized is bordered, asking to be chosen (§17.4).
                        controls::button(
                            format!("row-{ix}-category"),
                            words.clone(),
                            if *uncategorized {
                                controls::Kind::Standard
                            } else {
                                controls::Kind::Quiet
                            },
                        )
                        .accessibility_label(format!("Category for {}: {words}", v.name))
                        .max_w_full()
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
                        controls::button(
                            format!("row-{ix}-split"),
                            label.clone(),
                            controls::Kind::Quiet,
                        )
                        .max_w_full()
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
            (Cell::Fixed(tag_), None) => row_draw::explained(
                format!("row-{ix}-fixed"),
                tag_,
                div()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .text_color(hsla(t.text_secondary))
                    .child(tag_.label.clone()),
                fixed_focus.as_ref(),
                window,
                cx,
            ),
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
            // The second line keeps the decisions whole: the chip's words give way first
            // (`row_draw::decision_button`, A6).
            let mut d = div().w_full().flex().items_center().gap_1().min_w_0();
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
                        .min_w_0()
                        .truncate()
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
                    .min_w_0()
                    .overflow_hidden()
                    .flex_shrink(row_draw::CHIP_SHRINK)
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
            let glyphs = row_draw::decisions_as_glyphs(
                &v.decisions,
                self.category_room(compact),
                window,
                cx,
            );
            for dec in v.decisions.clone() {
                let tx2 = tx.clone();
                let bid = format!("row-{ix}-{}", dec.key());
                let mut b = row_draw::decision_button(bid, dec, glyphs);
                if dec == Decision::SendToAi {
                    b = b.accessibility_label(format!("Send {} to AI for categorization", v.name));
                }
                d = d.child(b.on_click(cx.listener(move |this, _, w, cx| {
                    this.selected = ix;
                    this.decide(&tx2, dec, w, cx)
                })));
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
                // The desktop's selection (§17.4): Shift-click a range, Ctrl-click one row more
                // or less.
                if e.modifiers().shift {
                    this.select_range(ix, cx);
                } else if e.modifiers().control {
                    this.toggle_row(ix, cx);
                } else {
                    this.select(ix, cx);
                    if e.click_count() >= 2 {
                        this.open_selected(window, cx);
                    }
                }
            }))
            // A right-click opens the row's menu at the pointer: the same items as its ⋯.
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, e: &gpui::MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    if !this.in_selection(ix) {
                        this.select(ix, cx);
                    }
                    let at = crate::kit::menu::At::Pointer(e.position);
                    this.open_menu(ix, Some(at), window, cx);
                    cx.stop_propagation();
                }),
            )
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
            // The cleared mark (the web's `showClearing`).
            .when(clearing, |d| {
                d.child(
                    div()
                        .id(("row-mark", ix))
                        .debug_selector(move || format!("row-{ix}-mark"))
                        .w(px(CLEARED_WIDTH))
                        .flex_shrink_0()
                        .text_color(hsla(match mark.as_ref().map(|(s, _)| s.as_str()) {
                            Some("cleared") => t.positive,
                            Some("pending") => t.warning,
                            _ => t.text_secondary,
                        }))
                        .when_some(mark.clone(), |d, (s, words)| {
                            let hint = match toggle {
                                Some(action) => format!("{words}. {}", action.label("")),
                                None => words,
                            };
                            d.aria_label(hint.clone())
                                .when_some(toggle, |d, action| {
                                    let id = tx.id.clone();
                                    d.role(Role::Button).cursor_pointer().on_press(ui::pressed(
                                        cx,
                                        move |this, window, cx| {
                                            cx.stop_propagation();
                                            if let Some(row) = this.tx(&id) {
                                                this.act(&row, action, window, cx);
                                            }
                                        },
                                    ))
                                })
                                .tooltip(move |w, cx| {
                                    gpui_component::tooltip::Tooltip::new(hint.clone()).build(w, cx)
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
            // The payee, its second line and tags; the schedule icon's explainer while the
            // icon holds the focus (purser#1485, L61, S8).
            .child(row_draw::payee_cell(
                ix,
                &tx.id,
                &v,
                &previous,
                by_agent,
                agent,
                probe,
                icon_focus.as_ref(),
                &tag_focus,
                window,
                cx,
            ))
            // The category: its words end in an ellipsis rather than run into the amount.
            .child(
                div()
                    .debug_selector(move || format!("row-{ix}-category-cell"))
                    .w(px(row_draw::category_width(compact)))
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
            // The row's menu; History is one of its items (finding A7, L78).
            .child(
                div()
                    .w(px(36.0))
                    .flex_shrink_0()
                    .flex()
                    .justify_end()
                    .gap_1()
                    .child(tag(
                        format!("row-{ix}-more"),
                        ui::button(format!("row-{ix}-more"), "⋯")
                            .accessibility_label(format!("More actions for {}", v.name))
                            .on_click(
                                cx.listener(move |this, _, w, cx| this.open_menu(ix, None, w, cx)),
                            ),
                    ))
                    .children(row_draw::probe_el(probe, "actions", None)),
            )
            .children(row_draw::row_probe(probe, &tx.id))
            .into_any_element()
    }

    /// The cleared column shows on an account whose transactions are cleared: the server sends
    /// its figures, with a bank feed or without one. A server of the release before sends none
    /// without a feed.
    pub(crate) fn shows_clearing(&self) -> bool {
        self.detail
            .as_ref()
            .and_then(|d| d.bank_snapshot.as_ref())
            .and_then(|s| s.figures())
            .is_some()
    }

    /// A list narrower than its columns (the agent panel open beside it) leaves out the balance
    /// column.
    pub(crate) fn compact(&self) -> bool {
        let w = self.scroll.0.borrow().base_handle.bounds().size.width;
        w > px(0.0) && w < self.full_width()
    }

    /// The width a row's category cell has: its column's, or in a compact row what is left of the
    /// list once the date, the payee's least width, the amount and ⋯ have theirs (issue #112).
    fn category_room(&self, compact: bool) -> f32 {
        let whole = row_draw::category_width(compact);
        if !compact {
            return whole;
        }
        let list = self.scroll.0.borrow().base_handle.bounds().size.width;
        let rest = compact_row_width(self.cols, self.shows_clearing()) - px(CATEGORY_MIN);
        f32::from(list - rest).clamp(CATEGORY_MIN, whole)
    }

    /// The width the register's whole row needs (L47, L52): the padding, the gaps, the cleared
    /// mark, the measured date, amount and balance, the payee's least width, the category and
    /// ⋯. A narrower list leaves out the balance rather than push ⋯ out of view.
    pub(crate) fn full_width(&self) -> gpui::Pixels {
        full_row_width(self.cols, self.shows_clearing())
    }

    fn column_heads(&self, cx: &mut Context<Self>) -> Div {
        let t = tokens(cx);
        let compact = self.compact();
        self.heads_compact.set(compact);
        let head = |column| {
            let (order, sorts) = (self.filters.order, self.paged.sorts());
            row_draw::column_head("register", column, order, sorts, cx, Self::sort_by)
        };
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
                d.child(div().w(px(CLEARED_WIDTH)).child(head(SortBy::Cleared)))
            })
            .child(
                div()
                    .w(self.cols.date)
                    .flex_shrink_0()
                    .child(head(SortBy::Date)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(row_draw::PAYEE_MIN))
                    .child(head(SortBy::Payee)),
            )
            .child(
                div()
                    .w(px(row_draw::category_width(compact)))
                    .min_w(px(CATEGORY_MIN))
                    .flex_shrink(1.0)
                    .child(head(SortBy::Category)),
            )
            .child(
                div()
                    .w(self.cols.amount)
                    .flex_shrink_0()
                    .flex()
                    .justify_end()
                    .child(head(SortBy::Amount)),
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
            .child(div().w(px(36.0)).flex_shrink_0())
    }

    fn list(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        self.cols = crate::pages::columns::RowWidths::measure(window, cx);
        let t = tokens(cx);
        let name = self.name();
        let n = self.paged.len();
        let focused = self.focus.contains_focused(window, cx);
        let now = Instant::now();
        let agent = agent_panel::agent_name(cx);
        let failed = self.paged.is_waiting() && self.paged.failure().is_some();
        let body: AnyElement = if self.paged.total().is_none() || failed {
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
                .child(note(words::empty(&self.filters, self.has_feed()), cx));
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
                    this.split_cards.sync(kb.as_deref(), "account", cx);
                    range
                        .map(|ix| this.row(ix, now, &agent, kb.as_deref(), window, cx))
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
            // The Menu key and Shift+F10 open the focused row's menu; Ctrl+C copies the rows.
            .on_action(cx.listener(|this, _: &OpenMenu, window, cx| {
                this.open_menu(this.selected, None, window, cx)
            }))
            .on_action(cx.listener(|this, _: &CopyRows, _, cx| this.copy_rows(cx)))
            .on_action(cx.listener(|this, _: &SelectAll, _, cx| this.select_all(cx)))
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

    fn menu_popover(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let m = self.menu.as_ref()?;
        Some(m.list.render(
            window,
            cx,
            |this: &mut Self, item, w, cx| this.choose(item, w, cx),
            |this, w, cx| this.close_menu(w, cx),
            |this| this.menu.as_mut().map(|m| &mut m.list),
        ))
    }

    /// Unlink, Skip and Delete ask first (`kit::dialog`): the web's words, Cancel focused, the
    /// action's own name on its button.
    fn confirm_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (_, action, words) = self.confirm.as_ref()?;
        let label = action.label("Edit…").trim_end_matches('…').to_string();
        Some(
            crate::kit::dialog::Confirm::new("register-confirm", words.to_string())
                .action(label, action.destructive())
                .cancel_focus(&self.confirm_cancel)
                .on_answer(cx, |this, yes, w, cx| this.confirmed(yes, w, cx))
                .render(cx),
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
                    Some(Ok(history)) => {
                        let mut l = div()
                            .id("history-list")
                            .debug_selector(|| "history-list".to_string())
                            .role(Role::List)
                            .aria_label("History")
                            .flex()
                            .flex_col()
                            .gap_2();
                        for (i, (h, request)) in history.lines.iter().enumerate() {
                            let what = match &h.detail {
                                Some(d) => format!("{}: {d}", h.what),
                                None => h.what.clone(),
                            };
                            let spoken = crate::kit::values::sentences([&what, &h.by, &h.when]);
                            l =
                                l.child(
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
                                        .child(note(format!("{} · {}", h.by, h.when), cx).text_xs())
                                        .when_some(request.clone(), |d, id| {
                                            d.child(
                                                ui::button(
                                                    format!("history-audit-{i}"),
                                                    "Open in audit log",
                                                )
                                                .on_press(ui::pressed(cx, move |_, w, cx| {
                                                    crate::shell::navigate(
                                                        Route::Settings {
                                                            section: format!("audit/{id}"),
                                                        },
                                                        w,
                                                        cx,
                                                    )
                                                })),
                                            )
                                        }),
                                );
                        }
                        body = body.child(l);
                        if history.cursor.is_some() {
                            body = body.child(
                                ui::button(
                                    "history-older",
                                    if history.loading {
                                        "Loading…"
                                    } else {
                                        "Older changes"
                                    },
                                )
                                .disabled(history.loading)
                                .on_press(ui::pressed(cx, |this, _, cx| this.older_history(cx))),
                            );
                        }
                        if let Some(n) = &history.incomplete {
                            body = body.child(note(n.clone(), cx));
                        }
                    }
                }
            }
            Sheet::Posted {
                original,
                inputs,
                payee,
                date,
                picker,
            } => {
                body = body
                    .child(
                        Field::new("edit-date-field", "Date")
                            .help(crate::kit::date_field::KEYS_HELP)
                            .child(tag("edit-date", date.clone()).w_full()),
                    )
                    .child(Field::new("edit-payee-field", "Payee").child(payee.element(
                        "edit-payee",
                        "Payee",
                        cx,
                    )))
                    .child(
                        Field::new("edit-memo-field", "Memo")
                            .optional()
                            .child(text_input("edit-memo", "Memo", &inputs[2])),
                    );
                if original.split_lines == 0 {
                    body = body
                        .child(Field::new("edit-amount-field", "Amount").child(text_input(
                            "edit-amount",
                            "Amount",
                            &inputs[3],
                        )))
                        .child(
                            Field::new("edit-category-field", "Category or transfer account")
                                .child(
                                    picker.element("edit-category", "Category or transfer account"),
                                ),
                        );
                }
                body = body.child(note(
                    "Ledger changes open a review. A memo on its own saves immediately.",
                    cx,
                ));
                save = Some(("Review edit or save memo", true));
            }
            Sheet::Review { review, .. } => {
                for line in &review.lines {
                    body = body.child(note(line.clone(), cx));
                }
                body = body.child(
                    ui::button("back-to-edit", "Back to edit")
                        .disabled(self.sheet_busy)
                        .on_press(ui::pressed(cx, |this, w, cx| this.back_to_edit(w, cx))),
                );
                save = Some((
                    if review.remove {
                        "Remove matches and save edit"
                    } else {
                        "Save edit"
                    },
                    true,
                ));
            }
            Sheet::Edit {
                inputs,
                payee,
                date,
            } => {
                body = body
                    .child(
                        Field::new("edit-date-field", "Date")
                            .help(crate::kit::date_field::KEYS_HELP)
                            .child(tag("edit-date", date.clone()).w_full()),
                    )
                    .child(Field::new("edit-payee-field", "Payee").child(payee.element(
                        "edit-payee",
                        "Payee",
                        cx,
                    )))
                    .child(
                        Field::new("edit-memo-field", "Memo")
                            .optional()
                            .child(text_input("edit-memo", "Memo", &inputs[2])),
                    )
                    .child(
                        Field::new("edit-amount-field", "Amount")
                            .help("Negative is money out.")
                            .child(
                                tag(
                                    "edit-amount",
                                    gpui_component::input::Input::new(&inputs[3])
                                        .aria_label("Amount")
                                        // A split's amount changes in its lines.
                                        .disabled(tx.as_ref().is_some_and(|t| t.split_lines > 0)),
                                )
                                .w_full(),
                            ),
                    )
                    .child(note("The category changes from the row's category.", cx));
            }
            Sheet::Memo { input } => {
                body = body
                    .child(note(
                        "Your own note on this row: the line under its payee. The bank's text stays in its History.",
                        cx,
                    ))
                    .child(
                        Field::new("memo-field", "Memo")
                            .child(text_input("memo-input", "Memo", input)),
                    );
            }
            Sheet::Override { inputs, date } => {
                body = body
                    .child(note("This occurrence only:", cx))
                    .child(
                        Field::new("override-amount-field", "Amount").child(text_input(
                            "override-amount",
                            "Amount",
                            &inputs[0],
                        )),
                    )
                    .child(
                        Field::new("override-date-field", "Date")
                            .help(crate::kit::date_field::KEYS_HELP)
                            .child(tag("override-date", date.clone()).w_full()),
                    );
            }
            Sheet::Void { note: n } => {
                body = body
                    .child(note(
                        crate::register::forms::void_question(
                            &money(tx.as_ref().and_then(|t| t.amount.as_deref())),
                            &crate::bills::dates::format_date(tx.as_ref().map(|t| t.date.as_str())),
                        ),
                        cx,
                    ))
                    .child(
                        Field::new("void-note-field", "Note")
                            .optional()
                            .child(text_input("void-note", "Note (optional)", n)),
                    );
                save = Some(("Void", true));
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
            Sheet::Suggested {
                card,
                detail,
                rejecting,
            } => {
                save = None;
                body = body.child(self.recommended_view(id, card, detail.as_ref(), *rejecting, cx));
            }
            Sheet::Split { editor } => {
                save = None;
                body = body.child(editor.clone());
            }
            Sheet::MarkPaid {
                by,
                pay,
                candidates,
                picked,
            } => {
                let transfer = *pay == Pay::TransferRow;
                if !pay.picks() {
                    let amount = money(tx.as_ref().and_then(|t| t.amount.as_deref()));
                    let day =
                        crate::bills::dates::format_date(tx.as_ref().map(|t| t.date.as_str()));
                    body = body.child(note(
                        if *pay == Pay::AsPending {
                            format!(
                                "Paid enters this as pending, {amount} on {day}, and it counts in the balance. It stays pending, so the lender's or bank's own transaction can still match it if one comes.",
                            )
                        } else {
                            format!(
                                "This account has no bank feed, so there is no bank transaction to match. Paid posts this as entered, {amount} on {day}, and it counts in the balance now.",
                            )
                        },
                        cx,
                    ));
                    save = Some(("Paid", true));
                } else {
                    body = body.child(note(
                        if transfer {
                            "Which bank transfer matches this transaction?"
                        } else {
                            "Which bank transaction paid this? (±10 days)"
                        },
                        cx,
                    ));
                    match candidates {
                        None => body = body.child(note("Loading…", cx)),
                        Some(c) if c.is_empty() => {
                            if self.sheet_error.is_none() {
                                body = body.child(note(
                                    if transfer {
                                        "No matching bank transfers near that date."
                                    } else {
                                        "No bank transactions near that date."
                                    },
                                    cx,
                                ));
                            }
                        }
                        Some(c) => {
                            let mut l = div()
                                .id("paid-list")
                                .role(Role::RadioGroup)
                                .aria_label("Bank transactions")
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
                                        .unwrap_or_else(|| "—".into()),
                                    money(r.amount.as_deref())
                                );
                                l = l.child(tag(
                                    format!("paid-{i}"),
                                    ui::button(format!("paid-{i}"), words)
                                        .selected(i == *picked)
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
                        // The button carries the name of the command the person chose.
                        if matches!(by, Action::FindTransfer | Action::FindPayment) {
                            "Link"
                        } else {
                            "Mark paid"
                        },
                        candidates.as_ref().is_some_and(|c| !c.is_empty()),
                    ));
                }
            }
            Sheet::Partners { target, rows } => {
                body = body.child(self.partners_view(id, target, rows.as_deref(), cx));
                save = None;
            }
            Sheet::LinkTransfer(link) => {
                body = body.child(self.link_view(id, link, cx));
                save = Some(("Link transfer", link.body().is_some()));
            }
            // Find transfer… (purser#1491): the row's pairs over its whole history, each with
            // what it is and its decisions.
            Sheet::FindPairs { found } => {
                save = None;
                match found {
                    None => body = body.child(note("Looking for transfers…", cx)),
                    Some(Err(e)) => body = body.child(error("find-pairs-error", e.clone(), cx)),
                    Some(Ok(f)) if f.is_empty() => body = body.child(note(
                        "No transaction on another account looks like the other side of this one.",
                        cx,
                    )),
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
                                                    "These two transactions are never linked automatically",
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
        // The shared sheet (issue #81) over the page's right side, as the Bills & income form
        // (L35, L47): the register keeps its width beneath.
        let mut side = SideSheet::new("row-sheet", title)
            .buttons("sheet")
            .subtitle(row_words)
            .focus(&self.sheet_focus)
            .child(body)
            .error(self.sheet_error.clone())
            .on_save(ui::pressed(cx, |this, w, cx| this.sheet_save(w, cx)))
            .on_cancel(ui::pressed(cx, |this, w, cx| this.close_sheet(w, cx)))
            .width(px(380.0))
            .over_page();
        side = match save {
            Some((label, ok)) => side
                .save(label, ok, self.sheet_busy)
                .destructive(matches!(sheet, Sheet::Void { .. })),
            None => side.cancel_label("Close"),
        };
        Some(side.render(cx).into_any_element())
    }
}

impl Render for AccountPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.hosted {
            return self.hosted_layer(window, cx);
        }
        self.open_investments(window, cx);
        // A row whose History was asked for, once it is read.
        if let Some(id) = self.pending_history.clone()
            && let Some(t) = self.tx(&id)
        {
            self.pending_history = None;
            self.select_id(&id, cx);
            self.open_history(&t, cx);
        }
        if self.forecast.is_none() && !self.today.is_empty() {
            // "Upcoming and estimate details" at the foot of the chart's card.
            self.attach_forecast(cx);
        }
        if self.add_requested && self.detail.is_some() {
            self.open_add_from_transactions(window, cx);
        }
        self.check_pending_edit(window, cx);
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
        // The short chart's figures sit beside its plot where the page is wide enough for both
        // (measured on the last frame), above it otherwise.
        let wide = self.register_box.bounds().size.width.as_f32() >= TILES_BESIDE_WIDTH;
        if let Some(chart) = &self.chart
            && chart.read(cx).tiles_beside() != wide
        {
            chart.update(cx, |c, cx| c.set_tiles_beside(wide, cx));
        }
        // A loan with terms shows its payoff chart in its cards, not the balance chart (the web).
        self.payoff_instead = self
            .detail
            .as_ref()
            .is_some_and(|d| d.account_type == "loan")
            && self
                .options
                .as_ref()
                .is_some_and(|c| c.read(cx).has_loan_terms());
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
                    .map(|f| words::not_cleared_note(f, self.has_feed()))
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
        let options_button = self.account_options_button(window, cx);
        let star = self.favorite_star(window, cx);
        let summary = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(self.header(window, options_button, star, cx))
            // Between the header and the register: a loan's or an asset's cards (`cards.rs`).
            .children(self.account_cards(window, cx))
            .children(self.band(cx));
        let controls = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(self.tabs(cx))
            .child(self.filters_row(cx))
            .children(self.search_help(cx))
            .when(self.last_edit.is_some(), |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(note("Transaction edit saved.", cx))
                        .child(
                            ui::button("undo-posted", "Undo edit")
                                .on_press(ui::pressed(cx, |this, _, cx| this.undo_posted(cx))),
                        ),
                )
            })
            // The result of the person's last action, and a failure, as notices where they are
            // looking (§17.4 "Feedback"); each closes with its ×.
            .children(self.saved.clone().map(|s| {
                let trade = s == words::TRADE_RULE;
                let this = cx.entity().downgrade();
                let mut n = Notice::success("register-saved", s).dismissible(move |_, cx| {
                    this.update(cx, |p, cx| {
                        p.saved = None;
                        cx.notify()
                    })
                    .ok();
                });
                if trade {
                    // The proposed rule waits under Category rules.
                    n = n.action("Needs attention", |w, cx| {
                        let route = Route::NeedsAttention {
                            type_key: Some("category_rules".into()),
                        };
                        crate::shell::navigate(route, w, cx)
                    });
                }
                n
            }))
            .children(self.offer_field(window, cx))
            .children(self.error.clone().map(|e| {
                let this = cx.entity().downgrade();
                Notice::error("register-error", e).dismissible(move |_, cx| {
                    this.update(cx, |p, cx| {
                        p.error = None;
                        cx.notify()
                    })
                    .ok();
                })
            }))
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
        // A brokerage account's tabs (the web's account tabs): Holdings, Performance,
        // Allocation and Tax are the Investments views scoped to the account; Register is the
        // register with its views and filters.
        let parts = self.investments.is_some().then(|| {
            div()
                .debug_selector(|| "account-parts".to_string())
                .min_w_0()
                .child(controls::tabs(
                    "account-parts",
                    &Part::BROKERAGE,
                    self.part,
                    controls::chosen(cx, |this: &mut Self, part: Part, w, cx| {
                        this.choose_part(part, w, cx)
                    }),
                ))
        });
        let investments = match self.part {
            Part::Investments(_) => self.investments.clone(),
            Part::Register => None,
        };
        // A window too short for these and three register rows scrolls them on their own,
        // beside the register (never around it), so every control stays reachable. A loan's or
        // an asset's page scrolls as one instead (`page_scrolls`): these parts take their height.
        let whole = self.page_scrolls();
        let top = div()
            .id("account-top")
            .debug_selector(|| "account-top".to_string())
            .when(!whole, |d| {
                d.flex_shrink(1.0)
                    .min_h_0()
                    .overflow_x_hidden()
                    .overflow_y_scroll()
                    .track_scroll(&self.top_scroll)
            })
            .when(whole, |d| d.flex_none())
            .flex()
            .flex_col()
            .gap_2()
            // Its items: the header and band, the chart while it shows, the controls
            // (`AccountPage::top_part` names them).
            .child(summary)
            .children(chart)
            .children(parts)
            .when(investments.is_none(), |d| d.child(controls));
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
        // A loan's or an asset's page: the register keeps the window's height, below the cards,
        // and the page scrolls as one to reach it.
        let list = if whole {
            // As tall as its rows (two at least, for the empty line), at most the window.
            let window_tall = (window.viewport_size().height.as_f32() - 160.0)
                .max(REGISTER_CHROME + 8.0 * ROW_HEIGHT);
            let rows = self.paged.len().max(2) as f32;
            let tall = (REGISTER_CHROME + rows * ROW_HEIGHT + 4.0).min(window_tall);
            div()
                .id("account-register-box")
                .flex_none()
                .h(px(tall))
                .flex()
                .flex_col()
                .child(list)
                .into_any_element()
        } else {
            list.into_any_element()
        };
        let content = div()
            .id("account-content")
            .flex_1()
            .min_w_0()
            .h_full()
            .when(!whole, |d| d.overflow_hidden())
            .when(whole, |d| {
                d.overflow_y_scroll().track_scroll(&self.top_scroll)
            })
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .child(top)
            .map(|d| match investments {
                // An Investments view fills what the parts above leave.
                Some(inv) => d.child(
                    div()
                        .id("account-investments")
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .child(inv),
                ),
                None => d.child(list).child(bottom),
            });
        div()
            .id("page")
            .role(Role::Main)
            .aria_label(name)
            .size_full()
            .relative()
            .flex()
            .on_action(cx.listener(|this, _: &Dismiss, w, cx| {
                let kb = this.keyboard_split(w, cx);
                if this.menu.is_some() {
                    // Wherever the focus went, Esc closes the open menu first.
                    this.close_menu(w, cx);
                } else if this.close_evidence(w, cx) {
                } else if this.dismiss_options(w, cx) {
                    // The Account options menu or its sheet.
                } else if this.sheet.is_some() {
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
            .children(self.add_sheet(cx))
            .children(self.evidence_sheet(cx))
            .children(self.menu_popover(window, cx))
            .children(self.confirm_dialog(cx))
            .children(self.account_overlays(window, cx))
    }
}

/// The page width (the register's, logical pixels) from which the chart's figures sit beside
/// its plot: 14 rem of figures leave the plot about two thirds of the card.
const TILES_BESIDE_WIDTH: f32 = 760.0;
/// The cleared mark's column: room for its header with the arrow ("✓↑").
const CLEARED_WIDTH: f32 = 24.0;

impl AccountPage {
    /// A hosted page draws only what opens over the list that hosts it: the row's menu, its
    /// sheets, Add transaction and the confirmation dialog. With nothing open it is an empty
    /// layer the list's pointer events pass through.
    fn hosted_layer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        if self.add_requested && self.detail.is_some() {
            self.open_add_from_transactions(window, cx);
        }
        let open = self.host_busy();
        div()
            .id("hosted-account")
            .absolute()
            .top_0()
            .left_0()
            .when(open, |d| d.size_full())
            .on_action(cx.listener(|this, _: &Dismiss, w, cx| {
                if this.menu.is_some() {
                    this.close_menu(w, cx);
                } else if this.sheet.is_some() {
                    this.close_sheet(w, cx);
                } else if this.adding.is_some() {
                    this.close_add(w, cx);
                } else {
                    cx.propagate();
                }
            }))
            .children(self.sheet_view(cx))
            .children(self.add_sheet(cx))
            .children(self.menu_popover(window, cx))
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
/// width, the category and ⋯ (History is in the row's menu, L78).
fn full_row_width(cols: crate::pages::columns::RowWidths, clearing: bool) -> gpui::Pixels {
    let mark = if clearing { CLEARED_WIDTH + 8.0 } else { 0.0 };
    px(24.0 + 5.0 * 8.0 + mark + row_draw::PAYEE_MIN + row_draw::category_width(false) + 36.0)
        + cols.date
        + cols.amount
        + cols.balance
}

/// The width the register's narrowest complete row needs (L52): the compact row, without the
/// balance, its category given way to its least width, so the date, the payee's
/// least width, the amount and ⋯ are all whole. The agent panel docks while it leaves this much
/// (L55).
pub(crate) fn compact_row_width(
    cols: crate::pages::columns::RowWidths,
    clearing: bool,
) -> gpui::Pixels {
    let mark = if clearing { CLEARED_WIDTH + 4.0 } else { 0.0 };
    px(24.0 + 4.0 * 4.0 + mark + row_draw::PAYEE_MIN + CATEGORY_MIN + 36.0)
        + cols.date
        + cols.amount
}

/// The account page's width around its register: the content's padding (1rem a side) and the
/// register's border (1px a side).
pub(crate) fn register_inset(rem: gpui::Pixels) -> gpui::Pixels {
    rem * 2.0 + px(2.0)
}

/// One labelled fact in the header's facts line (purser#1489): "Synced through SimpleFIN", the
/// label quieter than its value; "Entered by hand" alone (its label, Transactions, says no
/// more). A screen reader hears "Synced through: SimpleFIN".
fn field(i: usize, label: String, value: String, cx: &gpui::App) -> Stateful<Div> {
    let t = tokens(cx);
    div()
        .id(SharedString::from(format!("account-field-{i}")))
        .debug_selector(move || format!("account-field-{i}"))
        .role(Role::ListItem)
        .aria_label(format!("{label}: {value}"))
        .flex()
        .items_baseline()
        .gap_1()
        .when(label != "Transactions", |d| d.child(label))
        .child(div().text_color(hsla(t.text)).child(value))
}
