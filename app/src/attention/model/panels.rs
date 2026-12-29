//! The open panel under a card: what it shows ([`PanelView`]) and how the arrows, Enter, a
//! click on a choice or a checkbox, and a typed field change it. One panel is open at a time;
//! it takes the focus when it opens and Esc (or Cancel) hands it back to its card.

use super::*;

impl Model {
    pub(super) fn bill_panel_view(&self, b: &Bill, entry: bool) -> PanelView {
        let Some(Panel::Bill {
            which,
            detail,
            candidates,
            cursor,
            picked,
            amount,
            date,
            choice,
            own,
            problem,
            ..
        }) = &self.panel
        else {
            return PanelView::new("");
        };
        let name = words::bill_name(b, entry);
        let flow = words::flow_of(b);
        let label = match which {
            BillPanel::Find => words::find_label(flow, entry),
            BillPanel::Settle => words::settle_label(flow),
            BillPanel::Date => words::CHANGE_DATE,
            BillPanel::Skip if words::is_recurring(b) => words::SKIP,
            BillPanel::Skip => words::CANCEL,
        };
        let mut p = PanelView::new(format!("{label}: {name}"));
        let busy = self.busy.contains(&format!(
            "{}:{}",
            if entry { "e" } else { "b" },
            b.transaction_id
        ));
        p.error = self
            .errors
            .get(&format!(
                "{}:{}",
                if entry { "e" } else { "b" },
                b.transaction_id
            ))
            .cloned()
            .or_else(|| problem.clone());
        let d = match detail {
            Load::Ready(d) => d,
            Load::Failed(e) => {
                p.error = Some(format!("Could not load {name}: {e}"));
                p.actions = vec![
                    act(ActId::PanelRetry, "Retry", Style::Outline),
                    act(ActId::PanelCancel, "Cancel", Style::Ghost),
                ];
                return p;
            }
            _ => {
                p.busy = Some(format!("Loading {name}…"));
                p.actions = vec![act(ActId::PanelCancel, "Cancel", Style::Ghost)];
                return p;
            }
        };
        match which {
            BillPanel::Find => {
                let data = candidates.ready();
                if let (Some(i), Some(data)) = (picked, data)
                    && let Some(c) = data.rows.get(*i)
                {
                    p.lines.push(muted("Compare the two before you link them."));
                    let expected_amount =
                        match (words::dec(&c.amount), words::dec(&c.amount_difference)) {
                            (Some(a), Some(diff)) => words::dec_string(a - diff),
                            _ => c.amount.clone(),
                        };
                    let who = |payee: &Option<String>, desc: &Option<String>| {
                        payee
                            .clone()
                            .filter(|s| !s.is_empty())
                            .or_else(|| desc.clone().filter(|s| !s.is_empty()))
                            .unwrap_or_else(|| "—".into())
                    };
                    let expected_who = d
                        .payee
                        .clone()
                        .filter(|s| !s.is_empty())
                        .or_else(|| d.description.clone().filter(|s| !s.is_empty()))
                        .unwrap_or_else(|| name.clone());
                    let mut rows = vec![
                        vec!["Payee".into(), expected_who, who(&c.payee, &c.description)],
                        vec![
                            "Date".into(),
                            words::date(&d.date),
                            format!(
                                "{} ({})",
                                words::date(&c.date),
                                words::days_apart_text(c.days_apart)
                            ),
                        ],
                        vec![
                            "Amount".into(),
                            money(Some(&expected_amount)),
                            format!(
                                "{} ({})",
                                money(Some(&c.amount)),
                                words::amount_difference_text(&c.amount_difference)
                            ),
                        ],
                    ];
                    if d.flow == "transfer" {
                        rows.push(vec![
                            "Account".into(),
                            [d.account_name.clone(), d.counterparty_name.clone()]
                                .into_iter()
                                .flatten()
                                .collect::<Vec<_>>()
                                .join(" and "),
                            c.account_name.clone(),
                        ]);
                    }
                    p.table = Some(Table {
                        headers: vec!["".into(), "Expected".into(), "Bank transaction".into()],
                        rows,
                    });
                    if !c.in_automatic_window {
                        p.lines.push(muted(
                            "This date is outside what Purser checks on its own, so it stays unlinked until you link it.",
                        ));
                    }
                    p.actions = vec![
                        act(
                            ActId::PanelLink,
                            words::link_label(&d.flow, entry),
                            Style::Primary,
                        )
                        .enabled(!busy),
                        act(ActId::PanelBack, "Back to the list", Style::Outline).enabled(!busy),
                        act(ActId::PanelCancel, "Cancel", Style::Ghost).enabled(!busy),
                    ];
                    return p;
                }
                match candidates {
                    Load::Ready(data) => {
                        p.lines.push(muted(format!(
                            "{}{} Pick one to compare it with {}.",
                            words::reach_text(data.days, &d.date),
                            if data.days == data.automatic_days {
                                ": the dates Purser checks on its own."
                            } else {
                                "."
                            },
                            if entry {
                                "your entry"
                            } else {
                                "what was expected"
                            }
                        )));
                        if data.rows.is_empty() {
                            p.lines.push(line(format!(
                                "No bank transaction {} {} could be this one.{}",
                                if data.days == 0 {
                                    "dated".to_string()
                                } else {
                                    format!("within {} of", plural(data.days, "day", "days"))
                                },
                                words::date(&d.date),
                                if data.wider_days.is_some() {
                                    " Search more dates to look further."
                                } else {
                                    ""
                                }
                            )));
                        }
                        p.choices_label = "Bank transactions".into();
                        p.choices = data
                            .rows
                            .iter()
                            .map(|c| Choice {
                                label: format!(
                                    "{} · {} · {}",
                                    words::date(&c.date),
                                    c.payee
                                        .clone()
                                        .or_else(|| c.description.clone())
                                        .unwrap_or_else(|| "—".into()),
                                    money(Some(&c.amount))
                                ),
                                detail: Some(
                                    [
                                        (d.flow == "transfer").then(|| c.account_name.clone()),
                                        Some(words::days_apart_text(c.days_apart)),
                                        Some(words::amount_difference_text(&c.amount_difference)),
                                    ]
                                    .into_iter()
                                    .flatten()
                                    .collect::<Vec<_>>()
                                    .join(" · "),
                                ),
                            })
                            .collect();
                        p.chosen = (!p.choices.is_empty()).then_some(*cursor);
                        if data.truncated {
                            p.lines.push(muted(
                                "More transactions fit than are listed: the closest are shown.",
                            ));
                        }
                        if data.wider_days.is_some() {
                            p.actions.push(act(
                                ActId::PanelSearchMore,
                                "Search more dates",
                                Style::Outline,
                            ));
                        }
                    }
                    Load::Failed(e) => {
                        p.error = Some(format!("Could not load bank transactions: {e}"));
                        p.actions
                            .push(act(ActId::PanelRetry, "Retry", Style::Outline));
                    }
                    _ => p.busy = Some("Loading bank transactions…".into()),
                }
                p.actions
                    .push(act(ActId::PanelCancel, "Cancel", Style::Ghost));
            }
            BillPanel::Settle => {
                let where_ = match d.flow.as_str() {
                    "transfer" => format!(
                        "Records this transfer on both accounts{}, with the amount and date it actually had.",
                        match (&d.account_name, &d.counterparty_name) {
                            (Some(a), Some(b)) => format!(", {a} and {b}"),
                            _ => String::new(),
                        }
                    ),
                    "income" => format!(
                        "Records this deposit{} as received, with the amount and date it actually had.",
                        d.account_name
                            .as_ref()
                            .map(|a| format!(" to {a}"))
                            .unwrap_or_default()
                    ),
                    _ => format!(
                        "Records this payment{} as paid, with the amount and date it actually had.",
                        d.account_name
                            .as_ref()
                            .map(|a| format!(" from {a}"))
                            .unwrap_or_default()
                    ),
                };
                p.lines.push(muted(format!(
                    "{where_} No bank feeds {}, so nothing will arrive to match it.",
                    if d.flow == "transfer" {
                        "these accounts"
                    } else {
                        "this account"
                    }
                )));
                p.fields = vec![
                    Field {
                        key: "amount",
                        label: match d.flow.as_str() {
                            "income" => "Amount received",
                            "transfer" => "Amount moved",
                            _ => "Amount paid",
                        }
                        .into(),
                        value: amount.clone(),
                    },
                    Field {
                        key: "date",
                        label: "Date (YYYY-MM-DD)".into(),
                        value: date.clone(),
                    },
                ];
                p.actions = vec![
                    act(
                        ActId::PanelSettle,
                        words::settle_label(&d.flow),
                        Style::Primary,
                    )
                    .enabled(!busy),
                    act(ActId::PanelCancel, "Cancel", Style::Ghost).enabled(!busy),
                ];
            }
            BillPanel::Date => {
                p.lines.push(muted(format!(
                    "Expected {}. Changes this payment only.{}",
                    words::date(&d.date),
                    if d.recurring {
                        " The rest of the series keeps its dates."
                    } else {
                        ""
                    }
                )));
                p.choices_label = "New expected date".into();
                p.choices = date_choices(&d.ledger_today)
                    .into_iter()
                    .map(|(n, iso)| Choice {
                        label: format!("{n} ({})", words::date(&iso)),
                        detail: None,
                    })
                    .chain(std::iter::once(Choice {
                        label: "Choose date".into(),
                        detail: None,
                    }))
                    .collect();
                p.chosen = Some(*choice);
                if *choice == 3 {
                    p.fields = vec![Field {
                        key: "own",
                        label: "Date (YYYY-MM-DD)".into(),
                        value: own.clone(),
                    }];
                }
                p.actions = vec![
                    act(ActId::PanelChangeDate, "Change date", Style::Primary).enabled(!busy),
                    act(ActId::PanelCancel, "Cancel", Style::Ghost).enabled(!busy),
                ];
            }
            BillPanel::Skip => {
                let what = format!(
                    "{name}, {} expected {}",
                    money(d.amount.as_deref()),
                    words::date(&d.date)
                );
                p.lines.push(line(if d.recurring {
                    format!(
                        "Skip {what}?{}",
                        d.next_date
                            .as_deref()
                            .map(|n| format!(" The next one is expected {}.", words::date(n)))
                            .unwrap_or_default()
                    )
                } else {
                    format!("Cancel {what}? It will not be expected again.")
                }));
                p.actions = vec![
                    act(
                        ActId::PanelSkip,
                        if d.recurring {
                            words::SKIP
                        } else {
                            words::CANCEL
                        },
                        Style::Danger,
                    )
                    .enabled(!busy),
                    act(ActId::PanelCancel, "Keep it", Style::Outline).enabled(!busy),
                ];
            }
        }
        p
    }

    pub(super) fn suggestion_panel_view(&self, panel: &Panel, s: &Suggestion) -> PanelView {
        let busy = self.busy.contains(&format!("s:{}", s.id));
        match panel {
            Panel::Link {
                label,
                preview,
                counted,
                checked,
                earlier,
                ..
            } => {
                let mut p = PanelView::new(label.trim_end_matches('…').to_string());
                link_options(&mut p, preview, counted, *checked, *earlier);
                p.actions = vec![
                    act(
                        ActId::PanelConfirmLink,
                        label.trim_end_matches('…'),
                        Style::Primary,
                    )
                    .enabled(!busy && !matches!(preview, Load::Loading)),
                    act(ActId::PanelCancel, "Cancel", Style::Ghost),
                ];
                p.error = self.errors.get(&format!("s:{}", s.id)).cloned();
                p
            }
            Panel::Pick { rows, cursor, .. } => {
                let mut p = PanelView::new("Pick the right one");
                p.lines.push(muted(
                    "Posted bank transactions on the account within ten days of the scheduled date.",
                ));
                match rows {
                    Load::Ready(rows) => {
                        if rows.is_empty() {
                            p.lines.push(line(
                                "No posted bank transaction on the account is close enough.",
                            ));
                        }
                        p.choices_label = "Posted bank transactions".into();
                        p.choices = rows
                            .iter()
                            .map(|r| Choice {
                                label: format!(
                                    "{} · {} · {}",
                                    words::date(&r.date),
                                    r.payee
                                        .clone()
                                        .or_else(|| r.description.clone())
                                        .unwrap_or_else(|| "—".into()),
                                    money(Some(&r.amount))
                                ),
                                detail: None,
                            })
                            .collect();
                        p.chosen = (!p.choices.is_empty()).then_some(*cursor);
                        if !rows.is_empty() {
                            p.actions.push(
                                act(ActId::PanelPick, "Match this one", Style::Primary)
                                    .enabled(!busy),
                            );
                        }
                    }
                    Load::Failed(e) => {
                        p.error = Some(e.clone());
                        p.actions
                            .push(act(ActId::PanelRetry, "Retry", Style::Outline));
                    }
                    _ => p.busy = Some("Loading posted bank transactions…".into()),
                }
                p.actions
                    .push(act(ActId::PanelCancel, "Cancel", Style::Ghost));
                if let Some(e) = self.errors.get(&format!("s:{}", s.id)) {
                    p.error = Some(e.clone());
                }
                p
            }
            Panel::Evidence { detail, .. } => {
                let mut p = PanelView::new("Evidence");
                match detail {
                    Load::Ready(d) => {
                        let ev = d.evidence.clone().unwrap_or(Value::Null);
                        let occ = ev
                            .get("occurrences")
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default();
                        if occ.is_empty() {
                            p.lines.push(muted("No occurrence history attached."));
                        } else {
                            let total = s
                                .evidence_summary
                                .get("count")
                                .and_then(Value::as_u64)
                                .unwrap_or(0) as usize;
                            if total > occ.len() {
                                p.lines.push(muted(format!(
                                    "The latest {} of {total} occurrences",
                                    occ.len()
                                )));
                            }
                            p.table = Some(Table {
                                headers: vec!["Date".into(), "Amount".into()],
                                rows: occ
                                    .iter()
                                    .map(|o| {
                                        vec![
                                            words::date(
                                                o.get("date")
                                                    .and_then(Value::as_str)
                                                    .unwrap_or_default(),
                                            ),
                                            money(o.get("amount").and_then(Value::as_str)),
                                        ]
                                    })
                                    .collect(),
                            });
                            for (i, row) in occ.iter().enumerate() {
                                if let Some(id) = row["transaction_id"].as_str() {
                                    p.actions.push(act(
                                        ActId::Selection(vec![id.into()]),
                                        format!("Inspect occurrence {}", i + 1),
                                        Style::Ghost,
                                    ));
                                }
                            }
                            if let Some(g) = ev.get("gaps") {
                                let mut t = format!(
                                    "Typical gap {} days",
                                    g.get("median_days").and_then(Value::as_i64).unwrap_or(0)
                                );
                                if let Some(m) =
                                    g.get("misses").and_then(Value::as_i64).filter(|m| *m > 0)
                                {
                                    t.push_str(&format!(" · {m} skipped"));
                                }
                                if let Some(m) = g
                                    .get("out_of_bucket")
                                    .and_then(Value::as_i64)
                                    .filter(|m| *m > 0)
                                {
                                    t.push_str(&format!(" · {m} irregular"));
                                }
                                if let Some(cv) = ev
                                    .get("amount")
                                    .and_then(|a| a.get("cv"))
                                    .and_then(Value::as_str)
                                    .and_then(words::dec)
                                {
                                    t.push_str(&format!(
                                        " · amount variability {}%",
                                        (cv * rust_decimal::Decimal::from(100)).round()
                                    ));
                                }
                                p.lines.push(muted(t));
                            }
                        }
                    }
                    Load::Failed(e) => p.error = Some(e.clone()),
                    _ => p.busy = Some("Loading evidence…".into()),
                }
                p.actions = vec![act(ActId::PanelCancel, "Hide evidence", Style::Ghost)];
                p
            }
            _ => PanelView::new(""),
        }
    }

    pub(super) fn merge_panel_view(&self, g: &SplitEntries) -> PanelView {
        let Some(Panel::Merge {
            entries,
            rows,
            cursor,
            preview,
            preview_key,
            link,
            combination,
            ..
        }) = &self.panel
        else {
            return PanelView::new("");
        };
        let key = format!("m:{}:{combination}", g.account_id);
        let busy = self.busy.contains(&key);
        let mut p = PanelView::new(format!("Match split entries on {}", g.account_name));
        p.lines.push(muted(
            "Tick the split entries and the bank transactions that match them; both sides add up to the \
             same amount. The bank transactions become the record on this account, on the bank's dates, \
             and list the entries they cover. You can undo the match later.",
        ));
        for (i, e) in g.entries.iter().enumerate() {
            p.checks.push(Check {
                label: format!(
                    "Split entry: {} {} {}",
                    e.date.as_deref().map(words::date).unwrap_or_default(),
                    entry_name(e),
                    money(Some(&e.amount))
                ),
                detail: Vec::new(),
                checked: entries.get(i).copied().unwrap_or(false),
                enabled: true,
            });
        }
        for (i, r) in g.rows.iter().enumerate() {
            p.checks.push(Check {
                label: format!(
                    "Bank transaction: {} {} {} {}",
                    words::date(&r.date),
                    r.description.clone().unwrap_or_default(),
                    money(Some(&r.amount)),
                    r.status
                ),
                detail: Vec::new(),
                checked: rows.get(i).copied().unwrap_or(false),
                enabled: true,
            });
        }
        p.chosen = (!p.checks.is_empty()).then_some(*cursor);
        let (et, rt, ne, nr) = self.merge_totals(g);
        let diff = rt - et;
        let ready = ne > 0 && nr > 0;
        let agree = et == rt;
        let mut status = format!(
            "Split entries {} · Bank transactions {}",
            money(Some(&words::dec_string(et))),
            money(Some(&words::dec_string(rt)))
        );
        if ne + nr > 0 {
            status.push_str(&format!(
                " · Difference {}",
                money(Some(&words::dec_string(diff)))
            ));
        }
        if ready && agree {
            status.push_str(" · The two sides agree.");
        }
        p.lines.push(Line {
            text: status,
            tone: if ready && agree {
                Tone::Success
            } else if ready {
                Tone::Warning
            } else {
                Tone::Normal
            },
        });
        let current = self.merge_selection_key();
        let previewed = preview.as_ref().filter(|_| *preview_key == current);
        if let Some(r) = previewed {
            p.lines.push(line(format!(
                "Matching makes {} the record on this account{}, {}, covering {}. The entries leave \
                 this register and are listed on the record.",
                if r.rows.len() == 1 {
                    "the bank transaction".to_string()
                } else {
                    format!("the {} bank transactions", r.rows.len())
                },
                r.date
                    .as_deref()
                    .map(|d| format!(", {}", words::date(d)))
                    .unwrap_or_default(),
                money(Some(&r.amount)),
                plural(r.entries.len() as i64, "split entry", "split entries")
            )));
            if let Some((preview, checked)) = link {
                let mut sub = PanelView::new("");
                link_options(&mut sub, preview, &Load::Idle, *checked, false);
                p.lines.extend(sub.lines);
                p.checks.extend(sub.checks);
            }
        }
        p.actions.push(
            act(
                ActId::PanelPreview,
                "Preview",
                if previewed.is_some() {
                    Style::Outline
                } else {
                    Style::Primary
                },
            )
            .enabled(ready && !busy)
            .hint("Tick at least one split entry and one bank transaction"),
        );
        if previewed.is_some() {
            p.actions
                .push(act(ActId::PanelMerge, "Match", Style::Primary).enabled(!busy));
        }
        p.actions
            .push(act(ActId::PanelCancel, "Cancel", Style::Ghost));
        p.error = self.errors.get(&key).cloned();
        p
    }

    /// The ticked entries' and rows' totals, and how many of each.
    pub(super) fn merge_totals(
        &self,
        g: &SplitEntries,
    ) -> (rust_decimal::Decimal, rust_decimal::Decimal, usize, usize) {
        let Some(Panel::Merge { entries, rows, .. }) = &self.panel else {
            return Default::default();
        };
        let mut et = rust_decimal::Decimal::ZERO;
        let mut rt = rust_decimal::Decimal::ZERO;
        let (mut ne, mut nr) = (0, 0);
        for (e, on) in g.entries.iter().zip(entries) {
            if *on {
                et += words::dec(&e.amount).unwrap_or_default();
                ne += 1;
            }
        }
        for (r, on) in g.rows.iter().zip(rows) {
            if *on {
                rt += words::dec(&r.amount).unwrap_or_default();
                nr += 1;
            }
        }
        (et, rt, ne, nr)
    }

    pub(super) fn merge_selection_key(&self) -> String {
        match &self.panel {
            Some(Panel::Merge { entries, rows, .. }) => format!("{entries:?}|{rows:?}"),
            _ => String::new(),
        }
    }

    pub(super) fn merge_group(&self, account: &str) -> Option<&SplitEntries> {
        self.merges
            .ready()?
            .iter()
            .find(|g| g.account_id == account)
    }

    // ---- moving and choosing in the open panel --------------------------------------------------

    /// How many choices (or checkboxes) the arrows move between.
    fn panel_len(&self) -> usize {
        match &self.panel {
            Some(Panel::Bill {
                which: BillPanel::Find,
                candidates: Load::Ready(c),
                picked: None,
                ..
            }) => c.rows.len(),
            Some(Panel::Bill {
                which: BillPanel::Date,
                ..
            }) => 4,
            Some(Panel::Pick {
                rows: Load::Ready(r),
                ..
            }) => r.len(),
            Some(Panel::Merge { entries, rows, .. }) => entries.len() + rows.len(),
            _ => 0,
        }
    }

    /// j/k (arrows) in the open panel.
    pub fn panel_move(&mut self, delta: isize) {
        let n = self.panel_len();
        if n == 0 {
            return;
        }
        let clamp = |c: usize| (c as isize + delta).clamp(0, n as isize - 1) as usize;
        match &mut self.panel {
            Some(Panel::Bill {
                which: BillPanel::Find,
                cursor,
                ..
            }) => *cursor = clamp(*cursor),
            Some(Panel::Bill {
                which: BillPanel::Date,
                choice,
                ..
            }) => *choice = clamp(*choice),
            Some(Panel::Pick { cursor, .. }) => *cursor = clamp(*cursor),
            Some(Panel::Merge { cursor, .. }) => *cursor = clamp(*cursor),
            _ => {}
        }
    }

    /// A click on a choice, or Enter on the one the arrows are on.
    pub fn panel_choose(&mut self, ix: Option<usize>) -> Vec<Effect> {
        let n = self.panel_len();
        match &mut self.panel {
            Some(Panel::Bill {
                which: BillPanel::Find,
                cursor,
                picked,
                candidates: Load::Ready(_),
                ..
            }) if picked.is_none() => {
                let i = ix.unwrap_or(*cursor);
                if i < n {
                    *cursor = i;
                    *picked = Some(i);
                }
                Vec::new()
            }
            Some(Panel::Bill {
                which: BillPanel::Date,
                choice,
                ..
            }) => {
                match ix {
                    Some(i) if i < 4 => *choice = i,
                    // Enter submits, as the form's Change date does.
                    _ => return self.panel_act(&ActId::PanelChangeDate),
                }
                Vec::new()
            }
            Some(Panel::Pick { cursor, .. }) => {
                if let Some(i) = ix {
                    *cursor = i;
                }
                self.panel_act(&ActId::PanelPick)
            }
            Some(Panel::Merge { cursor, .. }) => {
                let i = ix.unwrap_or(*cursor);
                *cursor = i;
                self.panel_toggle(i);
                Vec::new()
            }
            // Enter on a panel without choices does its first action.
            Some(_) => {
                let first = self
                    .open_panel_view()
                    .and_then(|p| p.actions.first().cloned());
                match first {
                    Some(a) if a.enabled => self.panel_act(&a.id),
                    _ => Vec::new(),
                }
            }
            None => Vec::new(),
        }
    }

    /// A checkbox in the open panel.
    pub fn panel_toggle(&mut self, ix: usize) -> Vec<Effect> {
        let mut counts = false;
        let group_len = match &self.panel {
            Some(Panel::Merge { account, .. }) => self
                .merge_group(account)
                .map(|g| (g.entries.len(), g.rows.len())),
            _ => None,
        };
        match &mut self.panel {
            Some(Panel::Link {
                checked,
                earlier,
                preview,
                counted,
                ..
            }) => {
                let on = checked
                    .or(preview.ready().map(|p| p.repeats))
                    .unwrap_or(false);
                if ix == 0 {
                    *checked = Some(!on);
                    let whole = preview
                        .ready()
                        .is_some_and(|p| p.rule.is_some() && p.earlier.is_none());
                    if !on && whole && matches!(counted, Load::Idle) {
                        *counted = Load::Loading;
                        counts = true;
                    }
                } else {
                    *earlier = !*earlier;
                }
            }
            Some(Panel::Merge {
                entries,
                rows,
                link,
                ..
            }) => {
                let (ne, nr) = group_len.unwrap_or((entries.len(), rows.len()));
                if ix < ne {
                    if let Some(e) = entries.get_mut(ix) {
                        *e = !*e;
                    }
                } else if ix < ne + nr {
                    if let Some(r) = rows.get_mut(ix - ne) {
                        *r = !*r;
                    }
                } else if let Some((preview, checked)) = link {
                    let on = checked
                        .or(preview.ready().map(|p| p.repeats))
                        .unwrap_or(false);
                    *checked = Some(!on);
                }
            }
            _ => {}
        }
        if counts {
            self.link_preview(true).into_iter().collect()
        } else {
            Vec::new()
        }
    }

    /// A typed field in the open panel.
    pub fn panel_field(&mut self, key: &str, value: String) {
        if let Some(Panel::Price { date, close, .. }) = &mut self.panel {
            match key {
                "close" => *close = value,
                "date" => *date = value,
                _ => {}
            }
            return;
        }
        if let Some(Panel::Bill {
            amount, date, own, ..
        }) = &mut self.panel
        {
            match key {
                "amount" => *amount = value,
                "date" => *date = value,
                "own" => *own = value,
                _ => {}
            }
        }
    }

    pub fn open_panel_view(&self) -> Option<PanelView> {
        let key = self.panel.as_ref()?.card_key();
        self.cards().into_iter().find(|c| c.key == key)?.panel
    }
}

/// Today, Tomorrow, In one week, counted from the server's ledger day.
pub fn date_choices(today: &str) -> Vec<(&'static str, String)> {
    vec![
        ("Today", today.to_string()),
        ("Tomorrow", words::add_days(today, 1)),
        ("In one week", words::add_days(today, 7)),
    ]
}

/// "Link these automatically from now on" (`LinkRuleOptions`): its checkboxes and words.
fn link_options(
    p: &mut PanelView,
    preview: &Load<LinkPreview>,
    counted: &Load<LinkPreview>,
    checked: Option<bool>,
    earlier: bool,
) {
    match preview {
        Load::Loading | Load::Idle => p.busy = Some("Checking whether this repeats…".into()),
        Load::Failed(e) => p.error = Some(format!("Could not draft a rule: {e}")),
        Load::Ready(data) => {
            if let Some(cov) = &data.covered_by {
                p.lines.push(muted(format!(
                    "{}{}.",
                    match cov.state.as_str() {
                        "active" => "A rule already links these (its window may differ): ",
                        "disabled" => "A paused rule covers these: ",
                        _ => "A draft rule covers these: ",
                    },
                    cov.sentence.clone().unwrap_or_default()
                )));
                return;
            }
            let Some(rule) = &data.rule else { return };
            let on = checked.unwrap_or(data.repeats);
            let whole = data.earlier.is_none();
            let counts = if whole {
                if on { counted.ready() } else { None }
            } else {
                Some(data)
            };
            let n = counts.and_then(|c| c.earlier).unwrap_or(0);
            let later = counts.and_then(|c| c.later).unwrap_or(0);
            let before = n.saturating_sub(later);
            let mut detail = vec![format!(
                "{}{}.",
                rule.sentence,
                data.start
                    .as_deref()
                    .map(|s| format!(" (from {})", words::date(s)))
                    .unwrap_or_default()
            )];
            if data.repeats
                && let Some(r) =
                    words::repeat_reason(data.reason.linked_before, data.reason.would_link)
            {
                detail.push(r);
            }
            if on && later > 0 {
                detail.push(format!(
                    "It also covers {}, {}",
                    plural(i64::from(later), "later pair", "later pairs"),
                    if data.automatic {
                        "which the next sync links."
                    } else {
                        "which are offered to you as cards (your matching option is Recommend)."
                    }
                ));
            }
            p.checks.push(Check {
                label: "Link these automatically from now on".into(),
                detail,
                checked: on,
                enabled: true,
            });
            if on && before > 0 {
                p.checks.push(Check {
                    label: format!(
                        "Also link the {}{} now",
                        plural(i64::from(before), "earlier one", "earlier ones"),
                        if later > 0 {
                            format!(
                                " (and the {})",
                                plural(i64::from(later), "later one", "later ones")
                            )
                        } else {
                            String::new()
                        }
                    ),
                    detail: Vec::new(),
                    checked: earlier,
                    enabled: true,
                });
            }
        }
    }
}

/// The flags a link call carries (`LinkFlags`).
pub fn link_flags(
    preview: &Load<LinkPreview>,
    counted: &Load<LinkPreview>,
    checked: Option<bool>,
    earlier: bool,
) -> serde_json::Map<String, Value> {
    let mut m = serde_json::Map::new();
    let data = preview.ready();
    let on = checked.unwrap_or(data.is_some_and(|d| d.repeats))
        && data.is_some_and(|d| d.rule.is_some() && d.covered_by.is_none());
    let whole = data.is_some_and(|d| d.earlier.is_none());
    let counts = if whole { counted.ready() } else { data };
    let n = counts.and_then(|c| c.earlier).unwrap_or(0);
    let later = counts.and_then(|c| c.later).unwrap_or(0);
    let before = n.saturating_sub(later);
    let link_earlier = on && earlier && before > 0;
    m.insert("create_rule".into(), Value::Bool(on));
    m.insert("link_earlier".into(), Value::Bool(link_earlier));
    m.insert(
        "confirm_links".into(),
        if link_earlier { json!(n) } else { Value::Null },
    );
    m
}
