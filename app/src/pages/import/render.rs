//! Drawing Import: the file (a drop on the window, the file chooser, pasted text), the accounts
//! and categories as tables grouped by what needs the person, the review in numbers, and the
//! result checked against Quicken.
use super::words::{self, Group};
use super::*;
use crate::{
    appearance::{hsla, tokens},
    commands::{Dismiss, OpenItem, OpenMenu, SelectFirst, SelectLast, SelectNext, SelectPrev},
    kit::{
        controls::{self, Kind, Tone},
        field::{Field, tag},
        layout,
        notice::Notice,
        page_header::PageHeader,
        sheet::Sheet,
        table::{Column, Row, Table},
        values,
    },
    pages::access::rows::{help, section},
    shell,
    ui::{self, PressExt as _},
};
use gpui::{AnyElement, Div, ExternalPaths, IntoElement, Render, Role, SharedString, div, rems};
use gpui_component::{
    checkbox::Checkbox,
    input::{Input, Textarea},
};
use std::rc::Rc;

fn count_of(v: &Value, key: &str) -> u64 {
    v[key].as_u64().unwrap_or(0)
}

/// A count summed over the preview's accounts.
fn total(answer: &Value, key: &str) -> u64 {
    array(&answer["accounts"])
        .iter()
        .map(|a| count_of(&a["counts"], key))
        .sum()
}

fn tile(value: String, label: String, cx: &App) -> Div {
    ui::surface(cx)
        .flex_1()
        .min_w(rems(9.))
        .child(
            div()
                .text_2xl()
                .font_weight(gpui::FontWeight::BOLD)
                .child(value),
        )
        .child(
            div()
                .text_xs()
                .text_color(hsla(tokens(cx).text_secondary))
                .child(label),
        )
}

fn line(words: impl Into<SharedString>, ok: bool, cx: &App) -> Div {
    let t = tokens(cx);
    div()
        .flex()
        .items_start()
        .gap_2()
        .text_sm()
        .child(
            div()
                .flex_shrink_0()
                .text_color(hsla(if ok { t.positive } else { t.text_secondary }))
                .child(if ok { "✓" } else { "·" }),
        )
        .child(div().flex_1().child(words.into()))
}

impl ImportPage {
    pub(super) fn quicken(&self) -> bool {
        matches!(self.source.as_deref(), Some(Source::Quicken(_)))
    }

    fn steps(&self) -> Vec<(Stage, &'static str)> {
        let has_details =
            !self.symbols.is_empty() || !self.categories.is_empty() || self.stage == Stage::Details;
        let mut steps = vec![
            (
                Stage::File,
                if self.columns.is_empty() {
                    "File"
                } else {
                    "CSV columns"
                },
            ),
            (Stage::Map, "Accounts"),
        ];
        if has_details {
            steps.push((
                Stage::Details,
                if self.categories.is_empty() {
                    "Investments"
                } else if self.symbols.is_empty() {
                    "Categories"
                } else {
                    "Categories and investments"
                },
            ));
        }
        steps.push((Stage::Review, "Review"));
        steps.push((Stage::Done, "Done"));
        steps
    }

    fn has_details(&self) -> bool {
        !self.symbols.is_empty() || !self.categories.is_empty()
    }

    fn header(&self) -> PageHeader {
        let steps = self.steps();
        let at = steps
            .iter()
            .position(|(s, _)| *s == self.stage)
            .unwrap_or(0);
        let mut h = PageHeader::new("Import").fact(format!(
            "Step {} of {} · {}",
            at + 1,
            steps.len(),
            steps[at].1
        ));
        if !self.name.is_empty() {
            h = h.fact(self.name.clone());
        }
        h
    }

    // ---- the file ---------------------------------------------------------------------------------

    fn file_stage(&self, cx: &mut Context<Self>) -> Div {
        let t = tokens(cx);
        let mut d = div().flex().flex_col().gap_4().max_w(layout::READING_WIDTH);
        if let Some(src) = &self.source {
            let (kind, size) = match src.as_ref() {
                Source::Quicken(data) => ("Quicken for Mac data file", data.len()),
                Source::Text { kind, content } => (
                    if *kind == "qif" {
                        "QIF file"
                    } else {
                        "CSV file"
                    },
                    content.len(),
                ),
            };
            d = d.child(
                ui::surface(cx)
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .child(self.name.clone()),
                            )
                            .child(help(format!("{kind} · {}", words::size(size as u64)), cx)),
                    )
                    .child(tag(
                        "import-pick",
                        controls::button("import-pick", "Choose another file…", Kind::Standard)
                            .on_press(ui::pressed(cx, |this, _, cx| this.pick(cx))),
                    )),
            );
            if self.busy {
                d = d.child(Notice::info(
                    "import-reading",
                    if self.quicken() {
                        "Reading the file… A large Quicken file can take a minute or more."
                    } else {
                        "Reading the file…"
                    },
                ));
            }
            if let Some(p) = &self.file_problem {
                d = d.child(
                    Notice::error(
                        "import-problem",
                        format!(
                            "{}{}",
                            p.title,
                            if p.advice.is_empty() {
                                String::new()
                            } else {
                                format!(". {}", p.advice)
                            }
                        ),
                    )
                    .details(p.detail.clone()),
                );
            }
            if let Source::Text { .. } = src.as_ref() {
                d = d.child(Field::new("import-date-order", "Dates in the file").child(
                    crate::kit::field::segmented(
                        "import-date",
                        "Dates in the file",
                        &[
                            ("mdy", "Month first (12/24/2026)"),
                            ("dmy", "Day first (24/12/2026)"),
                        ],
                        if self.dmy { "dmy" } else { "mdy" },
                        cx,
                        |this: &mut Self, key, _, cx| {
                            this.dmy = key == "dmy";
                            cx.notify();
                        },
                    ),
                ));
            }
            if !self.columns.is_empty() {
                let mut cols = div().flex().flex_col().gap_2().child(section("import-columns-title", "Which column is which").text_base()).child(help("Purser could not tell the columns apart. Date, amount and payee are needed.", cx));
                for (key, col) in &self.columns {
                    let label = values::humanize(key);
                    let mut f = Field::new(format!("import-column-{key}"), label.clone());
                    if !matches!(*key, "date" | "amount" | "payee") {
                        f = f.optional();
                    }
                    cols = cols.child(f.child(col.element(
                        format!("import-column-{key}-choice"),
                        &label,
                        false,
                    )));
                }
                d = d.child(cols);
            }
            return d;
        }
        // Nothing chosen yet: the drop zone, the Quicken steps, pasting.
        let dropping = self.dropping;
        d = d.child(
            div()
                .id("import-drop")
                .flex()
                .flex_col()
                .items_center()
                .gap_2()
                .px_6()
                .py_8()
                .rounded_lg()
                .border_2()
                .border_dashed()
                .border_color(hsla(if dropping { t.accent } else { t.border }))
                .bg(hsla(t.raised))
                .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child("Drop a file on this window, or"))
                .child(tag(
                    "import-pick",
                    controls::button("import-pick", "Choose a file…", Kind::Main).on_press(ui::pressed(cx, |this, _, cx| this.pick(cx))),
                ))
                .child(help("A Quicken for Mac data file, a QIF file, or a CSV export from your bank or card", cx)),
        );
        let open = self.quicken_help;
        let mut steps = div().flex().flex_col().gap_2().child(
            div().flex().child(tag(
                "quicken-help",
                controls::button(
                    "quicken-help",
                    format!(
                        "{} Moving from Quicken for Mac? Here is how to find the data file",
                        if open { "▾" } else { "▸" }
                    ),
                    Kind::Quiet,
                )
                .accessibility_label(
                    "Moving from Quicken for Mac? Here is how to find the data file",
                )
                .aria_expanded(open)
                .on_press(ui::pressed(cx, |this, _, cx| {
                    this.quicken_help = !this.quicken_help;
                    cx.notify();
                })),
            )),
        );
        if open {
            for (i, step) in words::QUICKEN_STEPS.iter().enumerate() {
                steps = steps.child(div().pl_6().text_sm().child(format!("{}. {step}", i + 1)));
            }
            steps = steps.child(help(words::QUICKEN_NOTE, cx).pl_6());
        }
        d = d.child(steps).child(help(words::SAFE_AGAIN, cx));
        d = d.child(
            div().flex().child(tag(
                "import-toggle-paste",
                controls::button(
                    "import-toggle-paste",
                    if self.pasting {
                        "Hide pasted text"
                    } else {
                        "Paste QIF or CSV text instead…"
                    },
                    Kind::Standard,
                )
                .on_press(ui::pressed(cx, |this, _, cx| {
                    this.pasting = !this.pasting;
                    this.problem = None;
                    cx.notify();
                })),
            )),
        );
        if self.pasting {
            d = d
                .child(
                    Field::new("import-paste-field", "QIF or CSV text").child(
                        tag(
                            "import-paste-text",
                            Textarea::new(&self.paste).aria_label("QIF or CSV text"),
                        )
                        .w_full(),
                    ),
                )
                .child(div().flex().child(tag(
                    "import-paste",
                    controls::button("import-paste", "Use this text", Kind::Standard).on_press(
                        ui::pressed(cx, |this, _, cx| {
                            let bytes = this.paste.read(cx).value().as_bytes().to_vec();
                            match Source::parse("", bytes) {
                                Ok(src) => this.selected("Pasted text".into(), src, cx),
                                Err(e) => {
                                    this.problem = Some(e);
                                    cx.notify();
                                }
                            }
                        }),
                    ),
                )));
        }
        d
    }

    // ---- accounts ---------------------------------------------------------------------------------

    /// The accounts the table shows, in group order, with their group: what the filter and
    /// "Needs you" leave.
    fn account_rows(&self, cx: &App) -> Vec<(usize, Group)> {
        let suggested = &self.base["suggested_request"]["account_map"];
        let q = self.filter.read(cx).value().trim().to_lowercase();
        let mut rows: Vec<(usize, Group)> = self
            .accounts
            .iter()
            .enumerate()
            .filter(|(_, a)| !a.investment || !self.quicken())
            .filter(|(_, a)| q.is_empty() || a.name.to_lowercase().contains(&q))
            .filter(|(_, a)| self.show_closed || a.row["closed"] != true)
            .map(|(i, a)| {
                let need = words::account_need(&a.row, suggested).is_some();
                (
                    i,
                    words::account_group(need, &a.target.value(cx).unwrap_or_default()),
                )
            })
            .filter(|(_, g)| !self.needs_only || *g == Group::Needs)
            .collect();
        rows.sort_by_key(|(i, g)| (*g, *i));
        rows
    }

    /// The type of the account the rows go into.
    fn target_type(&self, a: &Account, cx: &App) -> String {
        let target = a.target.value(cx).unwrap_or_default();
        if target == "create" {
            return a.kind.value(cx).unwrap_or_default();
        }
        self.known_accounts
            .iter()
            .find(|k| string(&k["path"]) == target)
            .map_or_else(
                || string(&a.row["type"]).to_string(),
                |k| string(&k["type"]).to_string(),
            )
    }

    /// What a QIF or CSV account's options do to its rows, under its target: what the server
    /// suggested for the target, or the person set. Options… changes either.
    pub(super) fn option_words(&self, a: &Account, cx: &App) -> Vec<String> {
        let mut out = vec![];
        if self.quicken() || a.target.value(cx).as_deref() == Some("skip") {
            return out;
        }
        if let Ok(Some(day)) = a.cutoff.read(cx).current(cx) {
            out.push(format!(
                "Rows from {} on are left to your bank feed",
                values::date(&day)
            ));
        }
        if a.suspect {
            out.push(format!(
                "Amounts look reversed for a {}: {}",
                values::humanize(&self.target_type(a, cx)).to_lowercase(),
                if a.invert {
                    "their signs are flipped"
                } else {
                    "their signs are left as they are"
                }
            ));
        } else if a.invert {
            out.push("The amounts' signs are flipped".into());
        }
        out
    }

    fn target_words(&self, a: &Account, cx: &App) -> (String, Option<Tone>) {
        let target = a.target.value(cx).unwrap_or_default();
        match target.as_str() {
            "skip" => (words::left_out_words(&a.row).into(), None),
            "" => ("Choose an account".into(), Some(Tone::Warning)),
            "create" => {
                let path = a.row["will_create"]["path"]
                    .as_str()
                    .or(a.row["suggested_path"].as_str());
                (
                    match path {
                        Some(p) => format!("New at {p}"),
                        None => "New".into(),
                    },
                    None,
                )
            }
            path => {
                let known = self
                    .known_accounts
                    .iter()
                    .find(|k| string(&k["path"]) == path);
                let feed = known.is_some_and(crate::register::wire::has_feed);
                let same = string(&a.row["existing_account"]["path"]) == path;
                (
                    if same {
                        "Same name".into()
                    } else {
                        "Chosen".into()
                    },
                    feed.then_some(Tone::Positive),
                )
            }
        }
    }

    fn map_stage(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let t = tokens(cx);
        let suggested = &self.base["suggested_request"]["account_map"];
        let rows = self.account_rows(cx);
        let all: Vec<Group> = self
            .accounts
            .iter()
            .filter(|a| !a.investment || !self.quicken())
            .map(|a| {
                words::account_group(
                    words::account_need(&a.row, suggested).is_some(),
                    &a.target.value(cx).unwrap_or_default(),
                )
            })
            .collect();
        let counted = |g: Group| all.iter().filter(|x| **x == g).count();
        let needs = counted(Group::Needs);
        let mut summary = vec![words::count(all.len() as u64, "account", "accounts")];
        for (g, words_) in [
            (Group::Needs, "need you"),
            (Group::Create, "will be created"),
            (Group::Matched, "match an account you have"),
            (Group::Out, "left out"),
        ] {
            let c = counted(g);
            if c > 0 {
                summary.push(format!(
                    "{c} {}",
                    if g == Group::Needs && c == 1 {
                        "needs you"
                    } else {
                        words_
                    }
                ));
            }
        }
        let mut d = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(section("map-accounts", "Accounts"))
            .child(help(
                format!(
                    "{}.{}",
                    summary.join(", "),
                    if self.quicken() && self.accounts.iter().any(|a| a.investment) {
                        " Investment accounts are in the Investments step."
                    } else {
                        ""
                    }
                ),
                cx,
            ));
        let closed = self
            .accounts
            .iter()
            .filter(|a| a.row["closed"] == true && count_of(&a.row, "transactions") > 0)
            .count();
        let mut tools = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_3()
            .child(
                tag(
                    "import-filter",
                    Input::new(&self.filter).aria_label("Filter accounts"),
                )
                .w(rems(16.)),
            )
            .child(controls::segmented(
                "import-show",
                &[(true, &*format!("Needs you ({needs})")), (false, "All")],
                self.needs_only,
                controls::chosen(cx, |this: &mut Self, v, _, cx| {
                    this.needs_only = v;
                    this.focused = 0;
                    cx.notify();
                }),
            ));
        if self.quicken() && closed > 0 {
            tools = tools.child(ui::tagged(
                "import-show-closed",
                Checkbox::new("import-show-closed")
                    .label("Show closed accounts")
                    .checked(self.show_closed)
                    .tab_stop(true)
                    .on_press(ui::pressed(cx, |this, _, cx| {
                        this.show_closed = !this.show_closed;
                        cx.notify();
                    })),
            ));
        }
        d = d.child(tools);
        let quicken = self.quicken();
        let mut columns = vec![
            Column::words(
                "file",
                if quicken {
                    "Quicken account"
                } else {
                    "File account"
                },
                rems(16.),
            ),
            Column::fill("into", "Into Purser account"),
        ];
        if quicken {
            columns.push(Column::words("history", "History", rems(9.)));
        }
        columns.push(Column::number("rows", "Rows", rems(5.)));
        let mut table_rows = Vec::new();
        let mut last_group = None;
        for (item, (i, g)) in rows.iter().enumerate() {
            if last_group != Some(*g) {
                let n = all.iter().filter(|x| *x == g).count();
                let mut heading = Row::group(format!("g-{g:?}"), format!("{}, {n}", g.title()))
                    .cell(format!("{} ({n})", g.title()))
                    .cell("");
                if quicken {
                    heading = heading.cell("");
                }
                table_rows.push(heading.cell(""));
                last_group = Some(*g);
            }
            let a = &self.accounts[*i];
            let need = words::account_need(&a.row, suggested).filter(|n| n != "cutoff");
            let (sub, tone) = self.target_words(a, cx);
            let ix = item;
            let name = words::account_label(&a.name).to_string();
            let file_cell = div()
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(
                    div()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(name.clone()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(hsla(t.text_secondary))
                        .child(words::account_kind(&a.row)),
                );
            let mut into = div()
                .flex()
                .flex_col()
                .gap_1()
                .py_1()
                .overflow_hidden()
                .child(div().max_w(rems(22.)).child(a.target.element(
                    format!("target-{i}"),
                    &format!("Into Purser account for {name}"),
                    false,
                )))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_xs()
                        .text_color(hsla(if tone == Some(Tone::Warning) {
                            t.warning
                        } else {
                            t.text_secondary
                        }))
                        .child(sub)
                        .when(tone == Some(Tone::Positive), |d| {
                            d.child(controls::state_pill("Bank feed", Tone::Positive, cx))
                        }),
                );
            for (n, words_) in self.option_words(a, cx).into_iter().enumerate() {
                // On as many lines as it needs: the cell ends its words in an ellipsis after the
                // first, which cut off what happens to the signs.
                into = into.child(
                    help(words_, cx)
                        .debug_selector(move || format!("account-words-{i}-{n}"))
                        .whitespace_normal()
                        .line_clamp(4),
                );
            }
            if let Some(n) = need {
                into = into.child(
                    div()
                        .text_xs()
                        .whitespace_normal()
                        .text_color(hsla(t.warning))
                        .child(n),
                );
            }
            let mut row = Row::item(
                format!("acct-{i}"),
                format!("{name}, {}", words::account_kind(&a.row)),
            )
            .cell(file_cell)
            .cell(into);
            if quicken {
                row = row.cell(words::span(&a.row));
            }
            row = row
                .cell(
                    values::plural(count_of(&a.row, "transactions") as i64, "", "")
                        .trim()
                        .to_string(),
                )
                .end(tag(
                    format!("account-options-{i}"),
                    controls::button(
                        SharedString::from(format!("account-options-{i}")),
                        "Options…",
                        Kind::Quiet,
                    )
                    .accessibility_label(format!("Options for {name}"))
                    .on_press(ui::pressed(cx, move |this, w, cx| {
                        this.open_options(ix, w, cx)
                    })),
                ))
                // No press of its own: a click on the row's choice opens the choice, and a
                // press here would take the focus back to the list and close it.
                .on_focus(Rc::new(ui::pressed(cx, move |this, _, cx| {
                    this.focused = ix;
                    cx.notify();
                })));
            table_rows.push(row);
        }
        let focused_here = self.list.contains_focused(window, cx);
        let table_focused = {
            // The focused item's position among all rows, past the group headings.
            let mut at = None;
            let mut last = None;
            let mut pos = 0usize;
            for (seen, (_, g)) in rows.iter().enumerate() {
                if last != Some(*g) {
                    pos += 1;
                    last = Some(*g);
                }
                if seen == self.focused {
                    at = Some(pos);
                }
                pos += 1;
            }
            at
        };
        d = d.child(
            Table::new("import-accounts", "Accounts", columns)
                .rows(table_rows)
                .focused(table_focused)
                .track_focus(&self.list)
                .row_selector("import-account")
                .end_width(rems(6.))
                .empty(if self.needs_only {
                    "Nothing needs you: every account has somewhere to go."
                } else {
                    "No accounts match the filter."
                })
                .render(window, cx)
                .on_action(cx.listener(|this, _: &SelectNext, _, cx| {
                    let n = this.account_rows(cx).len();
                    this.focused = (this.focused + 1).min(n.saturating_sub(1));
                    cx.notify();
                }))
                .on_action(cx.listener(|this, _: &SelectPrev, _, cx| {
                    this.focused = this.focused.saturating_sub(1);
                    cx.notify();
                }))
                .on_action(cx.listener(|this, _: &SelectFirst, _, cx| {
                    this.focused = 0;
                    cx.notify();
                }))
                .on_action(cx.listener(|this, _: &SelectLast, _, cx| {
                    this.focused = this.account_rows(cx).len().saturating_sub(1);
                    cx.notify();
                }))
                .on_action(
                    cx.listener(|this, _: &OpenItem, w, cx| this.open_options(this.focused, w, cx)),
                )
                .on_action(
                    cx.listener(|this, _: &OpenMenu, w, cx| this.open_options(this.focused, w, cx)),
                )
                .p_1()
                .rounded_md()
                .border_2()
                .border_color(ui::focus_border(focused_here, cx)),
        );
        if quicken && closed > 0 {
            d = d.child(ui::tagged(
                "close-closed",
                Checkbox::new("close-closed")
                    .label(format!(
                        "Close the accounts Quicken marks closed, on Quicken's closing date, once they hold nothing ({}; one with money left in it stays open and is listed after the import)",
                        words::count(closed as u64, "account", "accounts")
                    ))
                    .checked(self.close_closed)
                    .tab_stop(true)
                    .on_press(ui::pressed(cx, |this, _, cx| {
                        this.close_closed = !this.close_closed;
                        cx.notify();
                    })),
            ));
        }
        d = d.child(
            Field::new("old-action", "Old uncleared transactions")
                .help("What to do with rows the file never marked cleared. Each account's Options… can say otherwise.")
                .child(div().max_w(rems(22.)).child(self.old_action.element("old-action-choice", "Old uncleared transactions", false))),
        );
        if matches!(
            self.old_action.value(cx).as_deref(),
            Some("post" | "leave_out")
        ) {
            d = d.child(
                Field::new("old-days", "Older than")
                    .help("Whole days, a date such as 2026-12-24, or cutoff.")
                    .child(
                        tag(
                            "old-days-input",
                            Input::new(&self.old_days).aria_label("Older than"),
                        )
                        .max_w(rems(14.)),
                    ),
            );
        }
        d
    }

    fn open_options(&mut self, item: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some((i, _)) = self.account_rows(cx).get(item).copied() else {
            return;
        };
        self.focused = item;
        self.sheet_return.remember(w, cx);
        self.options_for = Some(i);
        w.focus(&self.sheet_focus, cx);
        cx.notify();
    }

    fn close_options(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.options_for.take().is_some() {
            self.sheet_return.restore(&self.list, w, cx);
            cx.notify();
        }
    }

    /// One account's options in the side sheet: the new account's name and type, its cutoff,
    /// its old uncleared rows and the amounts' sign.
    fn options_sheet(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let i = self.options_for?;
        let a = self.accounts.get(i)?;
        let name = words::account_label(&a.name).to_string();
        let target = a.target.value(cx).unwrap_or_default();
        let mut sheet = Sheet::new("import-options", "Account options")
            .context(name.clone())
            .focus(&self.sheet_focus)
            .cancel_label("Close")
            .on_cancel(ui::pressed(cx, |this, w, cx| this.close_options(w, cx)))
            .child(
                Field::new("options-target", "Into Purser account").child(a.target.element(
                    format!("options-target-{i}"),
                    &format!("Into Purser account for {name}"),
                    false,
                )),
            );
        if target == "create" {
            sheet =
                sheet
                    .child(
                        Field::new("options-name", "New account name").child(
                            tag(
                                "options-name-input",
                                Input::new(&a.create_name).aria_label("New account name"),
                            )
                            .w_full(),
                        ),
                    )
                    .child(Field::new("options-type", "Type").child(a.kind.element(
                        format!("options-type-{i}"),
                        "Account type",
                        false,
                    )));
        }
        let check = &a.row["cutoff_check"];
        if check.is_object() {
            let mut words_ = format!(
                "Your bank feed starts {}.",
                values::date(string(&check["first_feed_date"]))
            );
            if check["file_balance"] != check["ledger_balance"] {
                words_.push_str(&format!(
                    " With that cutoff, the file has {} and Purser {} that day.",
                    values::money(check["file_balance"].as_str(), "USD"),
                    values::money(check["ledger_balance"].as_str(), "USD")
                ));
            }
            sheet = sheet.child(help(words_, cx));
            for c in array(&check["choices"]) {
                let mut note = format!(
                    "Import the file until {}",
                    values::date(string(&c["cutoff"]))
                );
                let left = count_of(&c["left_out"], "rows");
                let overlap = count_of(&c["overlap"], "rows");
                note.push_str(&format!(
                    " ({}{}{})",
                    if c["suggested"] == true {
                        "suggested; "
                    } else {
                        ""
                    },
                    if left > 0 {
                        format!("{} rows booked by neither", left)
                    } else {
                        "nothing left out".into()
                    },
                    if overlap > 0 {
                        format!("; {overlap} rows overlap the feed")
                    } else {
                        String::new()
                    }
                ));
                sheet = sheet.child(help(note, cx));
            }
        }
        if !a.investment && target != "skip" {
            sheet = sheet
                .child(Field::new("options-cutoff", "Import only before").optional().help("Rows from this day on are left to your bank feed. Empty imports every date.").child(a.cutoff.clone()))
                .child(Field::new("options-rule", "Uncleared transactions for this account").child(a.old_action.element(format!("options-rule-{i}"), "Uncleared transactions", false)));
            if matches!(
                a.old_action.value(cx).as_deref(),
                Some("post" | "leave_out")
            ) {
                sheet = sheet.child(
                    Field::new("options-days", "Older than")
                        .help("Whole days, a date such as 2026-12-24, or cutoff.")
                        .child(
                            tag(
                                "options-days-input",
                                Input::new(&a.old_days).aria_label("Older than"),
                            )
                            .w_full(),
                        ),
                );
            }
            sheet = sheet.child(ui::tagged(
                "options-invert",
                Checkbox::new("options-invert")
                    .label(if a.suspect {
                        format!(
                            "Amounts look reversed for a {}: flip their signs",
                            values::humanize(&self.target_type(a, cx)).to_lowercase()
                        )
                    } else {
                        "Flip the amounts' signs".to_string()
                    })
                    .checked(a.invert)
                    .tab_stop(true)
                    .on_press(ui::pressed(cx, move |this, _, cx| {
                        if let Some(a) = this.accounts.get_mut(i) {
                            a.invert = !a.invert;
                        }
                        cx.notify();
                    })),
            ));
        }
        Some(sheet.over_page().render(cx).into_any_element())
    }

    // ---- categories and investments ---------------------------------------------------------------

    fn details_stage(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let t = tokens(cx);
        let mut d = div().flex().flex_col().gap_4();
        if !self.categories.is_empty() {
            let unplaced = self
                .categories
                .iter()
                .filter(|c| {
                    !c.row["error"].is_null() && c.target.value(cx).as_deref() == Some("own")
                })
                .count();
            let created = self
                .categories
                .iter()
                .filter(|c| {
                    matches!(c.target.value(cx).as_deref(), Some("own"))
                        && array(&c.row["resolves_to"])
                            .iter()
                            .any(|r| r["exists"] == false)
                })
                .count();
            d = d.child(section("map-categories", "Categories")).child(help(
                format!(
                    "{} in the file: {} will be created{}.",
                    words::count(self.categories.len() as u64, "category", "categories"),
                    created,
                    if unplaced > 0 {
                        format!(", {unplaced} can't be placed")
                    } else {
                        String::new()
                    }
                ),
                cx,
            ));
            let mut rows = Vec::new();
            let mut order: Vec<usize> = (0..self.categories.len()).collect();
            // Those that cannot be placed first: the import waits for them.
            order.sort_by_key(|i| self.categories[*i].row["error"].is_null());
            for i in order {
                let c = &self.categories[i];
                let lines = count_of(&c.row, "entries");
                let total = c.row["total"].as_str();
                let mut name_cell = div().flex().flex_col().overflow_hidden().child(
                    div()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(c.name.clone()),
                );
                if let Some(e) = c.row["error"].as_str() {
                    name_cell = name_cell.child(
                        div()
                            .text_xs()
                            .whitespace_normal()
                            .text_color(hsla(t.warning))
                            .child(e.to_string()),
                    );
                } else if c.target.value(cx).as_deref() == Some("own") {
                    // Where the file's own category lands, as the web says it.
                    let goes = array(&c.row["resolves_to"])
                        .iter()
                        .map(|r| {
                            let way = if values::sign(string(&r["total"])) > 0 {
                                "Money in"
                            } else {
                                "Money out"
                            };
                            let new = if r["exists"] == false { " (new)" } else { "" };
                            format!("{way} goes to {}{new}", string(&r["path"]))
                        })
                        .collect::<Vec<_>>()
                        .join("; ");
                    if !goes.is_empty() {
                        name_cell = name_cell.child(
                            div()
                                .text_xs()
                                .text_color(hsla(t.text_secondary))
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(goes),
                        );
                    }
                }
                let mut goes = div().flex().flex_col().gap_1().py_1().child(
                    div().max_w(rems(22.)).child(c.target.element(
                        format!("category-{i}"),
                        &c.name,
                        false,
                    )),
                );
                if c.target.value(cx).as_deref() == Some("custom") {
                    goes = goes.child(
                        tag(
                            format!("custom-{i}"),
                            Input::new(&c.custom)
                                .aria_label(format!("New category path for {}", c.name)),
                        )
                        .max_w(rems(22.)),
                    );
                }
                rows.push(
                    Row::item(format!("cat-{i}"), format!("{}, {lines} lines", c.name))
                        .cell(name_cell)
                        .cell(goes)
                        .cell(lines.to_string())
                        .cell(
                            div()
                                .when(total.is_some_and(values::is_negative), |d| {
                                    d.text_color(hsla(t.negative))
                                })
                                .child(values::money(total, "USD")),
                        ),
                );
            }
            d = d.child(
                Table::new(
                    "import-categories",
                    "Categories",
                    vec![
                        Column::words("category", "File category", rems(16.)),
                        Column::fill("goes", "Goes to"),
                        Column::number("lines", "Lines", rems(5.)),
                        Column::amount("total", "Total"),
                    ],
                )
                .rows(rows)
                .end_width(rems(0.))
                .render(window, cx),
            );
        }
        if !self.symbols.is_empty() {
            d = d
                .child(section("map-symbols", "Investments"))
                .child(help(words::INVESTMENTS_HELP, cx));
            if !self.admin {
                d = d.child(Notice::info("import-admin-holdings", words::ADMIN_HOLDINGS));
            }
            let mut rows = Vec::new();
            for (i, s) in self.symbols.iter().enumerate() {
                rows.push(
                    Row::item(format!("sym-{i}"), s.name.clone())
                        .cell(
                            div()
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(s.name.clone()),
                        )
                        .cell(
                            tag(
                                format!("symbol-{i}"),
                                Input::new(&s.symbol).aria_label(format!("Ticker for {}", s.name)),
                            )
                            .max_w(rems(10.)),
                        )
                        .cell(ui::tagged(
                            "manual",
                            Checkbox::new(SharedString::from(format!("manual-{i}")))
                                .label("Price by hand")
                                .checked(s.manual)
                                .tab_stop(true)
                                .on_press(ui::pressed(cx, move |this, _, cx| {
                                    if let Some(s) = this.symbols.get_mut(i) {
                                        s.manual = !s.manual;
                                    }
                                    cx.notify();
                                })),
                        )),
                );
            }
            d = d.child(
                Table::new(
                    "import-symbols",
                    "Securities",
                    vec![
                        Column::fill("security", "Security"),
                        Column::words("ticker", "Ticker", rems(11.)),
                        Column::words("manual", "Prices", rems(10.)),
                    ],
                )
                .rows(rows)
                .end_width(rems(0.))
                .render(window, cx),
            );
        }
        d
    }

    // ---- review -----------------------------------------------------------------------------------

    /// The one-press cutoff of an overlap warning: those file accounts import only what is
    /// older, then the preview counts again.
    fn take_cutoff(&mut self, o: Value, w: &mut Window, cx: &mut Context<Self>) {
        let cutoff = string(&o["cutoff"]).to_string();
        for name in array(&o["file_accounts"]).iter().filter_map(Value::as_str) {
            if let Some(a) = self.accounts.iter().find(|a| a.name == name) {
                let day = cutoff.clone();
                a.cutoff.update(cx, |f, cx| f.set_quietly(Some(day), w, cx));
            }
        }
        match self.prepare(cx) {
            Ok(request) => self.transmit(request, false, cx),
            Err(e) => self.problem = Some(e),
        }
        cx.notify();
    }

    fn review_stage(&self, cx: &mut Context<Self>) -> Div {
        let t = tokens(cx);
        let p = &self.answer;
        let rows = count_of(p, "new_transactions");
        let promoted = total(p, "promoted");
        let dedup = total(p, "skipped_dedup");
        let mut d = div().flex().flex_col().gap_3().max_w(rems(60.));
        if rows == 0 && promoted == 0 && dedup > 0 {
            return d.child(Notice::success(
                "import-nothing-new",
                format!(
                    "Nothing new in this file. {} already in Purser. Importing it again would add nothing.",
                    if dedup == 1 { "Its one transaction is".to_string() } else { format!("All {} transactions are", words::count(dedup, "", "").trim()) }
                ),
            ));
        }
        let names = |path: &str| {
            self.known_accounts
                .iter()
                .find(|a| string(&a["path"]) == path)
                .map(|a| string(&a["name"]).to_string())
                .unwrap_or_else(|| path.to_string())
        };
        let created = array(&p["categories_created"]).len() as u64;
        let map = self.request["account_map"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        let into = map.values().filter(|v| !v.is_null()).count() as u64;
        let new_accounts = map.values().filter(|v| v.is_object()).count() as u64;
        d = d
            .child(section("import-summary", "Here is what the import will do"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_3()
                    .child(tile(
                        values::plural(rows as i64, "", "").trim().to_string(),
                        if rows == 1 {
                            "new transaction".into()
                        } else {
                            "new transactions".into()
                        },
                        cx,
                    ))
                    .child(tile(
                        into.to_string(),
                        format!(
                            "{} · {new_accounts} new",
                            if into == 1 { "account" } else { "accounts" }
                        ),
                        cx,
                    ))
                    .child(tile(
                        created.to_string(),
                        if created == 1 {
                            "new category".into()
                        } else {
                            "new categories".into()
                        },
                        cx,
                    )),
            );
        for (i, o) in array(&p["overlaps"]).iter().enumerate() {
            let (heading, body, button) = words::overlap(o, &names(string(&o["account"]["path"])));
            let o = o.clone();
            d = d.child(
                div()
                    .id(SharedString::from(format!("overlap-{i}")))
                    .role(Role::Alert)
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .rounded_md()
                    .border_1()
                    .border_l(rems(0.25))
                    .border_color(hsla(t.warning))
                    .bg(hsla(t.raised))
                    .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(heading))
                    .child(div().text_sm().child(body))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .text_sm()
                            .child(tag(
                                format!("overlap-cutoff-{i}"),
                                controls::button(SharedString::from(format!("overlap-cutoff-{i}")), button, Kind::Standard)
                                    .on_press(ui::pressed(cx, move |this, w, cx| this.take_cutoff(o.clone(), w, cx))),
                            ))
                            .child(help("to leave those months to what is there, or go ahead if the rows are different.", cx)),
                    ),
            );
        }
        for a in array(&p["accounts"]) {
            let check = &a["cutoff_check"];
            if check.is_object() && check["file_balance"] != check["ledger_balance"] {
                d = d.child(Notice::warning(
                    format!("differs-{}", string(&a["name"])),
                    format!(
                        "{}: the file and Purser differ on the day before the feed. With this cutoff, {} in the file and {} in Purser. Use the account's Options… to choose another cutoff.",
                        words::account_label(string(&a["name"])),
                        values::money(check["file_balance"].as_str(), "USD"),
                        values::money(check["ledger_balance"].as_str(), "USD")
                    ),
                ));
            }
        }
        let mut lines = div().flex().flex_col().gap_1();
        let creates: Vec<String> = map
            .values()
            .filter_map(|v| v["create"]["name"].as_str().map(String::from))
            .collect();
        if !creates.is_empty() {
            lines = lines.child(line(
                format!("New accounts: {}.", creates.join(", ")),
                false,
                cx,
            ));
        }
        let existing: Vec<String> = map.values().filter_map(|v| v.as_str().map(names)).collect();
        if !existing.is_empty() {
            lines = lines.child(line(
                format!("Into accounts you have: {}.", existing.join(", ")),
                true,
                cx,
            ));
        }
        if promoted > 0 {
            lines = lines.child(line(
                format!(
                    "{} an earlier import left expected {} now, marked cleared in this file.",
                    words::count(promoted, "row", "rows"),
                    if promoted == 1 { "posts" } else { "post" }
                ),
                true,
                cx,
            ));
        }
        if dedup > 0 {
            lines = lines.child(line(
                format!(
                    "{} already in Purser {} skipped.",
                    words::count(dedup, "row", "rows"),
                    if dedup == 1 { "is" } else { "are" }
                ),
                true,
                cx,
            ));
        }
        let transfers = total(p, "transfers");
        let one_leg = total(p, "one_leg_transfers");
        if transfers > 0 {
            lines = lines.child(line(
                format!(
                    "{} between your accounts book once, both sides linked.{}",
                    words::count(transfers, "transfer row", "transfer rows"),
                    if one_leg > 0 {
                        format!(" {one_leg} go to accounts you left out and import one-sided.")
                    } else {
                        String::new()
                    }
                ),
                true,
                cx,
            ));
        }
        let cutoff = total(p, "skipped_cutoff");
        if cutoff > 0 {
            lines = lines.child(line(
                format!(
                    "Rows on or after an account's cutoff are not imported ({}).",
                    words::count(cutoff, "row", "rows")
                ),
                false,
                cx,
            ));
        }
        let uncleared = total(p, "uncleared");
        if uncleared > 0 {
            lines = lines.child(line(
                format!(
                    "{} {} as expected until the bank posts {}.",
                    words::count(uncleared, "row", "rows"),
                    if uncleared == 1 { "lands" } else { "land" },
                    if uncleared == 1 { "it" } else { "them" }
                ),
                false,
                cx,
            ));
        }
        let reminders = total(p, "skipped_scheduled");
        let zero = total(p, "skipped_zero_amount");
        if reminders + zero > 0 {
            let mut parts = Vec::new();
            if reminders > 0 {
                parts.push(format!("{reminders} Quicken reminders"));
            }
            if zero > 0 {
                parts.push(format!("{zero} zero-amount rows"));
            }
            lines = lines.child(line(
                format!("Not imported: {}.", parts.join(", ")),
                false,
                cx,
            ));
        }
        d = d.child(lines);
        for r in array(&p["categories_unresolved"]) {
            d = d.child(Notice::warning(
                format!("unresolved-{}", string(&r["name"])),
                format!(
                    "Decide this before the import: {}: {}",
                    string(&r["name"]),
                    string(&r["error"])
                ),
            ));
        }
        if let Some((title, words_)) = &self.commit_error {
            d = d.child(Notice::error(
                "import-commit-error",
                format!("{title}. {words_}"),
            ));
        }
        d
    }

    // ---- done -------------------------------------------------------------------------------------

    fn done_stage(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let r = &self.answer;
        let mut first = words::imported(r);
        let created = array(&r["accounts_created"]).len() as u64;
        let cats = array(&r["categories_created"]).len() as u64;
        let mut made = Vec::new();
        if created > 0 {
            made.push(words::count(created, "account", "accounts"));
        }
        if cats > 0 {
            made.push(words::count(cats, "category", "categories"));
        }
        if !made.is_empty() {
            first.push_str(&format!(
                ". {} {} created",
                made.join(" and "),
                if created + cats == 1 { "was" } else { "were" }
            ));
        }
        let closed = array(&r["closed"]).len() as u64;
        if closed > 0 {
            first.push_str(&format!(
                ". {} closed in Quicken {} closed here too",
                words::count(closed, "account", "accounts"),
                if closed == 1 { "is" } else { "are" }
            ));
        }
        first.push('.');
        let mut d = div()
            .flex()
            .flex_col()
            .gap_4()
            .max_w(rems(60.))
            .child(Notice::success("import-done", first));
        let reconciliation = array(&r["reconciliation"]);
        let left_open = array(&r["left_open"]);
        if !reconciliation.is_empty() {
            let differs: Vec<&Value> = reconciliation
                .iter()
                .filter(|x| x["status"] == "differs")
                .collect();
            let matching = reconciliation
                .iter()
                .filter(|x| matches!(x["status"].as_str(), Some("matches" | "explained")))
                .count();
            d = d
                .child(section("import-checked", "Checked against Quicken"))
                .child(div().text_sm().child(words::checked(
                    matching,
                    differs.len(),
                    left_open.len(),
                )));
            if !differs.is_empty() || !left_open.is_empty() {
                let mut rows = Vec::new();
                for (i, x) in differs.iter().enumerate() {
                    let cells = words::first_difference(x)
                        .unwrap_or_else(|| std::array::from_fn(|_| values::MISSING.to_string()));
                    let mut row = Row::item(
                        format!("diff-{i}"),
                        format!("{}, {}", string(&x["file_account"]), cells.join(", ")),
                    )
                    .cell(string(&x["file_account"]).to_string());
                    for c in cells {
                        row = row.cell(c);
                    }
                    if let Some(id) = x["account"]["id"].as_str() {
                        let route = Route::Account {
                            id: id.to_string(),
                            name: string(&x["file_account"]).to_string(),
                        };
                        row = row.end(ui::on_press(
                            controls::link(
                                SharedString::from(format!("open-register-{i}")),
                                "Open register",
                            ),
                            move |w, cx| shell::navigate(route.clone(), w, cx),
                        ));
                    }
                    rows.push(row);
                }
                for (i, o) in left_open.iter().enumerate() {
                    rows.push(
                        Row::item(
                            format!("open-{i}"),
                            format!("{}, {}", string(&o["file_account"]), words::left_open(o)),
                        )
                        .cell(string(&o["file_account"]).to_string())
                        .cell("Closed in Quicken")
                        .cell(words::left_open(o))
                        .cell("")
                        .cell(""),
                    );
                }
                d = d.child(
                    Table::new(
                        "import-reconciliation",
                        "Checked against Quicken",
                        vec![
                            Column::fill("account", "Account"),
                            Column::words("where", "Where", rems(10.)),
                            Column::amount("quicken", "Quicken"),
                            Column::amount("purser", "Purser"),
                            Column::amount("difference", "Difference"),
                        ],
                    )
                    .rows(rows)
                    .end_width(rems(8.))
                    .render(window, cx),
                );
            }
        }
        let uncategorized = count_of(r, "uncategorized");
        let unpaired = count_of(&r["transfers_unpaired"], "count");
        let mut next = div().flex().flex_col().gap_1();
        let mut any = false;
        let link = |id: &'static str, words_: String, route: Route| {
            div()
                .flex()
                .child(ui::on_press(controls::link(id, words_), move |w, cx| {
                    shell::navigate(route.clone(), w, cx)
                }))
        };
        if uncategorized > 0 {
            any = true;
            next = next
                .child(link(
                    "next-categorize",
                    format!(
                        "Categorize {} that came without a category",
                        words::count(uncategorized, "transaction", "transactions")
                    ),
                    Route::NeedsAttention { type_key: None },
                ))
                .child(help(
                    "Needs attention groups them by payee, and your agent can do it in one pass.",
                    cx,
                ));
        }
        if unpaired > 0 {
            any = true;
            next = next
                .child(link(
                    "next-pair",
                    format!(
                        "Pair {}",
                        words::count(unpaired, "one-sided transfer", "one-sided transfers")
                    ),
                    Route::NeedsAttention { type_key: None },
                ))
                .child(help("A likely match is listed for each.", cx));
        }
        if created > 0 {
            any = true;
            next = next
                .child(link(
                    "next-feed",
                    "Connect your bank feed".into(),
                    Route::Settings {
                        section: "connections".into(),
                    },
                ))
                .child(help(
                    "For new activity in the accounts this import made.",
                    cx,
                ));
        }
        if !r["investments"].is_null() {
            any = true;
            next = next
                .child(link(
                    "next-investments",
                    "Look at Investments".into(),
                    Route::Investments,
                ))
                .child(help(
                    "Check the holdings and any split Quicken downloaded.",
                    cx,
                ));
        }
        if any {
            d = d
                .child(section("import-next", "What to do next"))
                .child(next);
        }
        let mut per = Vec::new();
        for (name, c) in r["per_account"].as_object().into_iter().flatten() {
            let mut row = Row::item(
                format!("per-{name}"),
                words::account_label(name).to_string(),
            )
            .cell(words::account_label(name).to_string());
            for k in [
                "would_import",
                "transfers",
                "one_leg_transfers",
                "uncleared",
                "skipped_dedup",
                "skipped_cutoff",
            ] {
                row = row.cell(count_of(c, k).to_string());
            }
            per.push(row);
        }
        if !per.is_empty() {
            d = d
                .child(section("import-per-account", "Every number, per account").text_base())
                .child(
                    Table::new(
                        "import-per",
                        "Every number, per account",
                        vec![
                            Column::fill("account", "File account"),
                            Column::number("imported", "Imported", rems(6.)),
                            Column::number("transfers", "Transfers", rems(6.)),
                            Column::number("one", "One-sided", rems(6.)),
                            Column::number("expected", "Expected", rems(6.)),
                            Column::number("dedup", "Already in Purser", rems(8.)),
                            Column::number("feed", "Left to feed", rems(7.)),
                        ],
                    )
                    .rows(per)
                    .end_width(rems(0.))
                    .render(window, cx),
                );
        }
        d
    }

    fn footer(&self, cx: &mut Context<Self>) -> Div {
        let mut bar = div().flex().flex_wrap().items_center().gap_2().pt_3();
        // A footer button with its walkthrough name.
        fn button(
            id: &'static str,
            label: String,
            kind: Kind,
            f: impl Fn(&mut Window, &mut App) + 'static,
        ) -> Div {
            tag(id, controls::button(id, label, kind).on_press(f))
        }
        match self.stage {
            Stage::File => {
                if self.source.is_some() && !self.busy && self.file_problem.is_none() {
                    let label = if self.columns.is_empty() {
                        "Preview on server"
                    } else {
                        "Preview columns"
                    };
                    bar = bar.child(button(
                        "import-preview-file",
                        label.into(),
                        Kind::Main,
                        ui::pressed(cx, |this, _, cx| this.initial(cx)),
                    ));
                }
            }
            Stage::Map => {
                if self.has_details() {
                    bar = bar.child(button(
                        "import-details-next",
                        "Continue".into(),
                        Kind::Main,
                        ui::pressed(cx, |this, _, cx| {
                            match this.account_mapping(cx) {
                                Ok(_) => {
                                    this.problem = None;
                                    this.stage = Stage::Details;
                                }
                                Err(problem) => this.problem = Some(problem),
                            }
                            cx.notify();
                        }),
                    ));
                } else {
                    bar = bar.child(self.review_button(cx));
                }
            }
            Stage::Details => {
                bar = bar
                    .child(button(
                        "import-accounts-back",
                        "Back".into(),
                        Kind::Standard,
                        ui::pressed(cx, |this, _, cx| {
                            this.problem = None;
                            this.stage = Stage::Map;
                            cx.notify();
                        }),
                    ))
                    .child(self.review_button(cx));
            }
            Stage::Review => {
                let has_details = self.has_details();
                bar = bar.child(button(
                    "import-edit",
                    "Back".into(),
                    Kind::Standard,
                    ui::pressed(cx, move |this, _, cx| {
                        this.stage = if has_details {
                            Stage::Details
                        } else {
                            Stage::Map
                        };
                        cx.notify();
                    }),
                ));
                let rows = count_of(&self.answer, "new_transactions");
                let promoted = total(&self.answer, "promoted");
                let blocked = !array(&self.answer["categories_unresolved"]).is_empty()
                    || (rows == 0 && promoted == 0)
                    || self
                        .commit_error
                        .as_ref()
                        .is_some_and(|(t, _)| *t != "The connection dropped");
                let label = if rows == 0 && promoted > 0 {
                    format!("Post {}", words::count(promoted, "row", "rows"))
                } else {
                    format!(
                        "Import {}",
                        words::count(rows, "transaction", "transactions")
                    )
                };
                if !blocked {
                    bar = bar.child(button(
                        "import-commit",
                        label,
                        Kind::Main,
                        ui::pressed(cx, |this, _, cx| {
                            if this.stage == Stage::Review && !this.busy {
                                this.transmit(this.request.clone(), true, cx);
                            }
                        }),
                    ));
                }
                bar = bar.child(help(
                    "One step: if anything fails, nothing is imported.",
                    cx,
                ));
            }
            Stage::Done => {
                bar = bar.child(button("import-done", "Done".into(), Kind::Main, |w, cx| {
                    shell::navigate(Route::Overview, w, cx)
                }));
            }
        }
        if self.source.is_some() || self.stage == Stage::Done {
            bar = bar.child(button(
                "import-reset",
                if self.stage == Stage::Done {
                    "Import another file".into()
                } else {
                    "Cancel".into()
                },
                Kind::Standard,
                ui::pressed(cx, |this, w, cx| this.reset(w, cx)),
            ));
        }
        bar
    }

    fn review_button(&self, cx: &mut Context<Self>) -> Div {
        tag(
            "import-review",
            controls::button("import-review", "Review", Kind::Main)
                .on_press(ui::pressed(cx, |this, _, cx| this.review(cx))),
        )
    }
}

impl Render for ImportPage {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.initialize {
            self.mapping(w, cx);
        }
        self.follow_targets(w, cx);
        if self.review_next && !self.accounts.iter().any(|a| a.waiting) {
            self.review_next = false;
            self.review(cx);
        }
        if matches!(self.stage, Stage::Map | Stage::Details) {
            self.sync_symbols(w, cx);
        }
        if !self.headers.is_empty() && self.columns.is_empty() {
            for key in [
                "date",
                "amount",
                "payee",
                "memo",
                "category",
                "account",
                "cleared",
                "scheduled",
            ] {
                let mut options = vec![Opt::new("", "Not used")];
                options.extend(self.headers.iter().map(|h| Opt::new(h.clone(), h.clone())));
                let default = self
                    .headers
                    .iter()
                    .find(|h| h.eq_ignore_ascii_case(key))
                    .map(String::as_str)
                    .unwrap_or("");
                self.columns.push((key, choice(options, default, w, cx)));
            }
        }
        let mut body = div()
            .id(match self.stage {
                Stage::File => "import-file",
                Stage::Map => "import-map",
                Stage::Details => "import-details",
                Stage::Review => "import-review-scroll",
                Stage::Done => "import-complete",
            })
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_3()
            .pt_3();
        if let Some(e) = &self.problem {
            body = body.child(
                div()
                    .max_w(layout::READING_WIDTH)
                    .child(Notice::error("import-error", e.clone())),
            );
        }
        if self.busy && self.stage != Stage::File {
            body = body.child(Notice::info(
                "import-busy",
                if self.stage == Stage::Review {
                    format!("Sending the file and importing {}… A large file takes a few minutes; if the connection drops, the import still finishes and running it again adds nothing.", words::count(count_of(&self.answer, "new_transactions"), "transaction", "transactions"))
                } else {
                    "Counting…".into()
                },
            ));
        }
        body = match self.stage {
            Stage::File => body.child(self.file_stage(cx)),
            Stage::Map => body.child(self.map_stage(w, cx)),
            Stage::Details => body.child(self.details_stage(w, cx)),
            Stage::Review => body.child(self.review_stage(cx)),
            Stage::Done => body.child(self.done_stage(w, cx)),
        };
        let footer = self.footer(cx);
        let sheet = self.options_sheet(cx);
        let t = tokens(cx);
        div()
            .id("page")
            .role(Role::Main)
            .aria_label("Import")
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .p_4()
            // A file dropped anywhere on the page is the file to import.
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(hsla(t.selected_row)))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.dropping = false;
                if let Some(path) = paths.paths().first().cloned() {
                    this.open_path(path, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Dismiss, w, cx| {
                if this.options_for.is_some() {
                    this.close_options(w, cx)
                } else {
                    cx.propagate()
                }
            }))
            .child(self.header())
            .child(body)
            .child(footer)
            .children(sheet)
    }
}
