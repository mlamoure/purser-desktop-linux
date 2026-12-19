//! Needs attention's model against the in-memory stand-in: every attention type renders, and
//! every decision sends the call the web page sends and changes what the page shows. The GPUI
//! walkthroughs (`attention_page.rs`) and the desktop suite repeat the essentials through the
//! window and the accessibility tree.

use purser_desktop::attention::model::{ActId, Card, CardKind, Effect, Model, Sort};
use purser_desktop::attention::synthetic::Fake;
use purser_desktop::nav::Route;
use serde_json::{Value, json};

struct Run {
    m: Model,
    fake: Fake,
    navigated: Vec<Route>,
}

impl Run {
    fn new() -> Run {
        let mut r = Run {
            m: Model::new(),
            fake: Fake::new(),
            navigated: Vec::new(),
        };
        let e = r.m.start();
        r.exec(e);
        r
    }

    fn exec(&mut self, effects: Vec<Effect>) {
        let mut queue: std::collections::VecDeque<Effect> = effects.into();
        while let Some(e) = queue.pop_front() {
            match e {
                Effect::Get {
                    key,
                    path,
                    query,
                    body,
                } => {
                    let (status, v) = self.fake.get(&path, &query, body.as_ref());
                    let r = if status == 200 {
                        Ok(v)
                    } else {
                        Err(v.to_string())
                    };
                    queue.extend(self.m.read_done(&key, r));
                }
                Effect::Call {
                    method,
                    path,
                    body,
                    then,
                } => {
                    let a = self.fake.send(method, &path, body.as_ref());
                    queue.extend(self.m.call_done(then, Ok(a)));
                }
                Effect::Navigate(r) => self.navigated.push(r),
                Effect::FocusPanel | Effect::FocusList => {}
            }
        }
    }

    fn cards(&self) -> Vec<Card> {
        self.m.cards()
    }

    fn card(&self, key: &str) -> Card {
        self.cards()
            .into_iter()
            .find(|c| c.key == key)
            .unwrap_or_else(|| panic!("no card {key}: {:?}", self.keys()))
    }

    fn has(&self, key: &str) -> bool {
        self.cards().iter().any(|c| c.key == key)
    }

    fn keys(&self) -> Vec<String> {
        self.cards().into_iter().map(|c| c.key).collect()
    }

    fn labels(&self, key: &str) -> Vec<String> {
        self.card(key)
            .actions
            .into_iter()
            .map(|a| a.label)
            .collect()
    }

    fn press(&mut self, key: &str, label: &str) {
        let card = self.card(key);
        let a = card
            .actions
            .iter()
            .find(|a| a.label == label)
            .unwrap_or_else(|| panic!("{key} has no {label:?}: {:?}", self.labels(key)))
            .clone();
        assert!(a.enabled, "{label} is disabled");
        let e = self.m.act(key, &a.id);
        self.exec(e);
    }

    fn panel_press(&mut self, label: &str) {
        let p = self.m.open_panel_view().expect("a panel is open");
        let a = p
            .actions
            .iter()
            .find(|a| a.label == label)
            .unwrap_or_else(|| panic!("the panel has no {label:?}: {:?}", p.actions))
            .clone();
        let e = self.m.panel_act(&a.id);
        self.exec(e);
    }

    fn last_call(&self) -> (String, String, Option<Value>) {
        self.fake.calls.last().cloned().expect("a call was made")
    }

    fn heading_lines(&self, ty: &str) -> Vec<String> {
        self.card(&format!("h:{ty}"))
            .lines
            .into_iter()
            .map(|l| l.text)
            .collect()
    }
}

const TYPES: [&str; 14] = [
    "late_bills",
    "unmatched_entries",
    "reconciliation_adjustments",
    "sign_changes",
    "bank_connections",
    "rules_to_closed_accounts",
    "payment_variations",
    "possible_transfers",
    "split_entries",
    "uncategorized",
    "recommended_schedules",
    "category_rules",
    "uncategorized_other",
    "confirmed_automatically",
];

#[test]
fn every_attention_type_renders_with_its_items() {
    let r = Run::new();
    let headings: Vec<String> = r
        .cards()
        .into_iter()
        .filter(|c| c.kind == CardKind::Heading)
        .map(|c| c.type_key)
        .collect();
    assert_eq!(headings, TYPES, "every type, in the summary's order");
    // Each type has at least one item card, not a loading or empty message.
    for t in TYPES {
        assert!(
            r.cards()
                .iter()
                .any(|c| c.type_key == t && c.kind == CardKind::Item),
            "{t} has no item: {:?}",
            r.keys()
        );
    }
    // Problems carry their level's title; quiet levels are captioned once.
    let late = r.card("h:late_bills");
    assert!(late.problem && late.badges.iter().any(|(b, _)| b == "Problems"));
    assert_eq!(
        r.card("h:recommended_schedules").caption.as_deref(),
        Some("Recommendations")
    );
    assert_eq!(r.card("h:category_rules").caption, None);
    assert_eq!(
        r.card("h:confirmed_automatically").caption.as_deref(),
        Some("Done for you")
    );
    // The chips: All with the counted total, then the types, quiet levels titled.
    let chips = r.m.chips();
    assert_eq!(chips[0].title, "All");
    assert_eq!(chips[0].count, Some(r.fake.counted()));
    assert!(
        chips
            .iter()
            .any(|c| c.level.as_deref() == Some("Recommendations"))
    );
    // Uncategorized says both numbers.
    assert!(
        r.heading_lines("uncategorized")
            .contains(&"5 in the last 30 days · 12 in all".to_string())
    );
    // The Suggestion order select shows: the page holds suggestion cards.
    assert!(r.m.sorts());
}

#[test]
fn a_late_bill_found_and_linked() {
    let mut r = Run::new();
    let key = "b:syn-bill-electric";
    assert_eq!(
        r.labels(key),
        [
            "Find payment",
            "Change expected date",
            "Skip this payment",
            "Edit schedule",
            "Remind me tomorrow"
        ]
    );
    r.press(key, "Find payment");
    let p = r.m.open_panel_view().unwrap();
    assert_eq!(p.title, "Find payment: Lucerne Utilities");
    assert_eq!(p.choices.len(), 2);
    assert!(
        p.lines[0]
            .text
            .starts_with("Bank transactions within 10 days of Dec 1, 2026")
    );
    // Search more dates widens the search.
    r.panel_press("Search more dates");
    assert!(
        r.m.open_panel_view().unwrap().lines[0]
            .text
            .contains("within 30 days")
    );
    // The arrows and Enter pick one to compare.
    r.m.panel_move(1);
    let e = r.m.panel_choose(None);
    r.exec(e);
    let p = r.m.open_panel_view().unwrap();
    let table = p.table.expect("the comparison");
    assert_eq!(table.headers, ["", "Expected", "Bank transaction"]);
    assert_eq!(table.rows[2][2], "-$81.00 (differs by +$3.25)");
    r.panel_press("Back to the list");
    let e = r.m.panel_choose(Some(0));
    r.exec(e);
    r.panel_press("Link this payment");
    assert_eq!(
        r.last_call(),
        (
            "POST".into(),
            "/expected/syn-bill-electric/link".into(),
            Some(json!({"posted_id": "syn-cand-1"}))
        )
    );
    assert!(r.m.panel.is_none());
    assert!(!r.has(key), "the bill left the list");
    assert!(
        r.heading_lines("late_bills")
            .contains(&"Lucerne Utilities is linked to its bank transaction.".to_string())
    );
}

#[test]
fn a_bill_with_no_bank_feed_is_marked_paid() {
    let mut r = Run::new();
    let key = "b:syn-bill-tax";
    assert_eq!(r.labels(key)[0], "Mark paid");
    assert_eq!(r.labels(key)[2], "Cancel planned payment");
    r.press(key, "Mark paid");
    let p = r.m.open_panel_view().unwrap();
    assert_eq!(p.fields[0].value, "1250.00");
    assert_eq!(p.fields[1].value, "2026-12-05");
    r.m.panel_field("amount", "12,50".into());
    r.panel_press("Mark paid");
    assert_eq!(
        r.m.open_panel_view().unwrap().error.as_deref(),
        Some("Enter the amount as a number, such as 84.25.")
    );
    r.m.panel_field("amount", "1240.5".into());
    r.m.panel_field("date", "12/06/2026".into());
    r.panel_press("Mark paid");
    assert_eq!(
        r.last_call().2,
        Some(json!({"amount": "-1240.5", "date": "2026-12-06"}))
    );
    assert!(
        r.heading_lines("late_bills").contains(
            &"Property tax installment is recorded: -$1,240.50 on Dec 6, 2026.".to_string()
        )
    );
}

#[test]
fn change_date_skip_and_remind() {
    let mut r = Run::new();
    r.press("b:syn-bill-electric", "Change expected date");
    let p = r.m.open_panel_view().unwrap();
    assert_eq!(
        p.choices
            .iter()
            .map(|c| c.label.as_str())
            .collect::<Vec<_>>(),
        [
            "Today (Dec 13, 2026)",
            "Tomorrow (Dec 14, 2026)",
            "In one week (Dec 20, 2026)",
            "Choose date"
        ]
    );
    r.m.panel_move(1);
    // Enter on the choices submits, as the form's Change date does.
    let e = r.m.panel_choose(None);
    r.exec(e);
    assert_eq!(r.last_call().2, Some(json!({"date": "2026-12-14"})));
    assert!(
        r.heading_lines("late_bills")
            .contains(&"Lucerne Utilities is now expected Dec 14, 2026.".to_string())
    );

    let mut r = Run::new();
    r.press("b:syn-bill-tax", "Cancel planned payment");
    let p = r.m.open_panel_view().unwrap();
    assert_eq!(
        p.lines[0].text,
        "Cancel Property tax installment, -$1,250.00 expected Dec 5, 2026? It will not be expected again."
    );
    r.panel_press("Cancel planned payment");
    assert_eq!(r.last_call().1, "/expected/syn-bill-tax/skip");

    let mut r = Run::new();
    r.press("b:syn-bill-electric", "Remind me tomorrow");
    assert!(
        r.heading_lines("late_bills")
            .contains(&"You will see Lucerne Utilities again tomorrow (Dec 14, 2026).".to_string())
    );
    // Edit schedule opens its schedule's form on Bills & income; the name opens the account's register.
    let mut r = Run::new();
    r.press("b:syn-bill-electric", "Edit schedule");
    assert_eq!(
        r.navigated,
        [Route::EditSchedule {
            id: "syn-sched-1".into()
        }]
    );
    assert!(matches!(
        r.card("b:syn-bill-electric").open,
        Some(Route::Account { ref id, .. }) if id == "syn-checking"
    ));
}

#[test]
fn a_row_settled_meanwhile_says_what_settled_it() {
    let mut r = Run::new();
    // Something else settles the bill on the server.
    r.fake
        .send("POST", "/expected/syn-bill-electric/link", None);
    r.press("b:syn-bill-electric", "Remind me tomorrow");
    assert!(
        r.heading_lines("late_bills").iter().any(|l| l
            == "Lucerne Utilities was already matched to a bank transaction automatically. Nothing was changed."),
        "{:?}",
        r.heading_lines("late_bills")
    );
    assert!(!r.has("b:syn-bill-electric"));
}

#[test]
fn an_unmatched_entry() {
    let r = Run::new();
    assert_eq!(
        r.labels("e:syn-entry-1"),
        ["Find transaction", "Edit entry"]
    );
}

#[test]
fn payment_variations_confirm_offers_undo_and_bulk() {
    let mut r = Run::new();
    let key = "s:syn-match-1";
    let c = r.card(key);
    assert_eq!(c.title, "Streaming plan");
    assert_eq!(c.lines[1].text, "$0.50 more · 1 day late");
    // Two small differences, one large: the bulk confirm takes the two.
    assert!(
        r.labels("h:payment_variations")
            .contains(&"Confirm 2 with small differences".to_string())
    );
    assert!(
        r.card("s:syn-match-3")
            .lines
            .iter()
            .any(|l| l.text == "$587.13 less (55%) · 1 day early")
    );
    r.press(key, "Confirm match");
    let c = r.card(key);
    assert_eq!(c.status.as_deref(), Some("Confirmed."));
    assert_eq!(
        r.labels(key),
        [
            "Undo",
            "Update the schedule",
            "No thanks",
            "Within 5%",
            "Any amount",
            "No thanks"
        ]
    );
    r.press(key, "Within 5%");
    assert_eq!(
        r.last_call(),
        (
            "PATCH".into(),
            "/schedules/syn-sched-2".into(),
            Some(json!({"amount_match": "within", "within_percent": "5"}))
        )
    );
    assert!(
        r.card(key)
            .lines
            .iter()
            .any(|l| l.text == "Streaming plan is now confirmed automatically within 5%.")
    );
    r.press(key, "Update the schedule");
    assert_eq!(r.last_call().2, Some(json!({"amount": "-16.49"})));
    r.press(key, "Undo");
    assert_eq!(r.last_call().1, "/suggestions/syn-match-1/undo");
    assert_eq!(r.labels(key), ["Confirm match", "Not this one"]);

    // Not this one, then pick the right row.
    r.press(key, "Not this one");
    assert_eq!(r.card(key).status.as_deref(), Some("Not this one."));
    r.press(key, "Pick the right one");
    assert_eq!(r.m.open_panel_view().unwrap().choices.len(), 2);
    let e = r.m.panel_choose(Some(0));
    r.exec(e);
    assert_eq!(
        r.last_call(),
        (
            "POST".into(),
            "/matching/match".into(),
            Some(json!({"expected_id": "syn-exp-1", "posted_id": "syn-post-9"}))
        )
    );
    assert_eq!(
        r.card(key).status.as_deref(),
        Some("Matched to the transaction you picked.")
    );

    let mut r = Run::new();
    r.press("h:payment_variations", "Confirm 2 with small differences");
    assert_eq!(
        r.card("s:syn-match-1").status.as_deref(),
        Some("Confirmed.")
    );
    assert_eq!(
        r.card("s:syn-match-2").status.as_deref(),
        Some("Confirmed.")
    );
    assert_eq!(r.labels("s:syn-match-3"), ["Confirm match", "Not this one"]);
}

#[test]
fn a_possible_transfer_is_linked_with_its_rule() {
    let mut r = Run::new();
    let key = "s:syn-pair-1";
    assert_eq!(r.labels(key), ["Link as transfer…", "Snooze 30d", "Reject"]);
    r.press(key, "Link as transfer…");
    let p = r.m.open_panel_view().unwrap();
    assert_eq!(p.checks[0].label, "Link these automatically from now on");
    assert!(p.checks[0].checked, "a pattern that repeats starts checked");
    assert!(
        p.checks[0]
            .detail
            .contains(&"You've linked this 2 times.".to_string())
    );
    // A rule of the whole pair counts its earlier pairs once ticked (twice: off, then on).
    let e = r.m.panel_toggle(0);
    r.exec(e);
    let e = r.m.panel_toggle(0);
    r.exec(e);
    let p = r.m.open_panel_view().unwrap();
    assert_eq!(p.checks[1].label, "Also link the 2 earlier ones now");
    let e = r.m.panel_toggle(1);
    r.exec(e);
    r.panel_press("Link as transfer");
    assert_eq!(
        r.last_call().2,
        Some(
            json!({"decision": "accept", "reject_scope": "exact", "create_rule": true,
                    "link_earlier": true, "confirm_links": 2})
        )
    );
    assert!(!r.has(key));

    let mut r = Run::new();
    r.press(key, "Reject");
    assert_eq!(r.labels(key), ["Not a transfer", "Cancel"]);
    r.press(key, "Not a transfer");
    assert_eq!(
        r.last_call().2,
        Some(json!({"decision": "reject", "reject_scope": "exact"}))
    );
}

#[test]
fn recommendations_decide_and_dismiss_all() {
    let mut r = Run::new();
    let key = "s:syn-sched-sugg-1";
    assert_eq!(
        r.labels(key),
        [
            "Evidence",
            "Create scheduled transaction",
            "Snooze 30d",
            "Reject"
        ]
    );
    r.press(key, "Evidence");
    let p = r.m.open_panel_view().unwrap();
    assert_eq!(p.table.unwrap().rows.len(), 2);
    assert_eq!(p.lines.last().unwrap().text, "Typical gap 30 days");
    r.press(key, "Reject");
    r.press(key, "Never for this payee");
    assert_eq!(
        r.last_call().2,
        Some(json!({"decision": "reject", "reject_scope": "counterparty"}))
    );

    let mut r = Run::new();
    r.press("h:recommended_schedules", "Dismiss all");
    let p = r.m.open_panel_view().unwrap();
    assert_eq!(
        p.lines[0].text,
        "Dismiss 1 recommended scheduled transaction? Purser won't suggest it again; you can still add it yourself."
    );
    r.panel_press("Dismiss all");
    assert_eq!(
        r.last_call().2,
        Some(json!({"kind": "recommended_schedules", "decision": "reject", "confirm_count": 1}))
    );
    assert_eq!(
        r.card("h:recommended_schedules").status.as_deref(),
        Some("Dismissed 1.")
    );
}

#[test]
fn a_trade_rule_is_created_then_activated() {
    let mut r = Run::new();
    let key = "s:syn-trade-1";
    assert!(r.card(key).lines.iter().any(|l| l.text
        == "On Contoso Brokerage: description starts with \"BUY \" · money out (buys) → Securities trade"));
    r.press(key, "Create draft rule");
    assert!(
        r.card(key)
            .status
            .unwrap()
            .starts_with("Rule created as a draft. It matches 4 row(s)")
    );
    r.press(key, "Activate");
    assert_eq!(
        r.last_call(),
        (
            "POST".into(),
            "/rules/syn-new-rule/state".into(),
            Some(json!({"state": "active"}))
        )
    );
    assert!(!r.has(key));
}

#[test]
fn other_uncategorized_snooze_and_undo() {
    let mut r = Run::new();
    r.press("o:other", "Snooze 30d");
    assert_eq!(
        r.card("o:other").status.as_deref(),
        Some("Snoozed until Jan 12, 2027.")
    );
    r.press("o:other", "Undo");
    assert_eq!(
        r.last_call().2,
        Some(json!({"kind": "uncategorized_other", "decision": "restore"}))
    );
    assert_eq!(r.labels("o:other"), ["Snooze 30d", "Don't show this again"]);
}

#[test]
fn split_entries_review_preview_merge() {
    let mut r = Run::new();
    let key = "m:syn-savings:0";
    r.press(key, "Review");
    let p = r.m.open_panel_view().unwrap();
    assert_eq!(p.checks.len(), 3);
    assert!(
        p.checks.iter().all(|c| c.checked),
        "the combination is ticked"
    );
    assert!(
        p.lines
            .iter()
            .any(|l| l.text.ends_with("The two sides agree."))
    );
    r.panel_press("Preview");
    assert_eq!(r.last_call().2.unwrap()["dry_run"], json!(true));
    let p = r.m.open_panel_view().unwrap();
    assert!(
        p.lines
            .iter()
            .any(|l| l.text.starts_with("Merging makes the bank row the record"))
    );
    // Unticking one entry makes the preview stale: Merge goes until a new preview.
    let e = r.m.panel_toggle(0);
    r.exec(e);
    assert!(
        !r.m.open_panel_view()
            .unwrap()
            .actions
            .iter()
            .any(|a| a.label == "Merge")
    );
    let e = r.m.panel_toggle(0);
    r.exec(e);
    r.panel_press("Merge");
    let body = r.last_call().2.unwrap();
    assert_eq!(body["dry_run"], json!(false));
    assert_eq!(body["create_rule"], json!(false));
    assert!(!r.has(key), "the merged combination left the list");
    assert!(
        r.heading_lines("split_entries")
            .contains(&"Merged 2 split entries.".to_string())
    );
}

#[test]
fn done_for_you_sign_change_and_the_problems_without_actions() {
    let mut r = Run::new();
    r.press("d:syn-auto-1", "Send to review");
    assert_eq!(r.last_call().1, "/matching/syn-auto-1/review");
    r.press("s:syn-sign-1", "Acknowledge");
    assert_eq!(
        r.last_call().2,
        Some(json!({"decision": "accept", "reject_scope": "exact"}))
    );
    // Bank logins and closed-account rules are fixed in Purser's settings: said, not linked (L9).
    let login = r.card("l:syn-conn-syn-login");
    assert!(login.actions.is_empty());
    assert_eq!(
        login.lines.last().unwrap().text,
        "Repair it in Purser's Connections settings"
    );
    assert!(
        r.card("c:syn-rule-1")
            .title
            .contains("Old Travel Fund, which is closed")
    );
    // A review account opens its register in the app.
    r.press("r:uncategorized:syn-checking", "Open in register");
    assert!(matches!(r.navigated.last(), Some(Route::Account { id, .. }) if id == "syn-checking"));
}

#[test]
fn the_filters_read_again() {
    let mut r = Run::new();
    let e = r.m.set_account("syn-savings".into());
    match &e[0] {
        Effect::Get { path, query, .. } => {
            assert_eq!(path, "/attention/summary");
            assert_eq!(query, &[("account".to_string(), "syn-savings".to_string())]);
        }
        other => panic!("{other:?}"),
    }
    r.exec(e);
    assert!(r.has("b:syn-bill-tax"));
    assert!(
        !r.has("b:syn-bill-electric"),
        "the other account's bill is filtered out"
    );
    let e = r.m.set_sort(Sort::Difference);
    assert!(e.iter().all(|e| matches!(e, Effect::Get { query, .. }
        if query.contains(&("sort".to_string(), "difference".to_string())))));
    // A chip shows one type.
    let e = r.m.select_type(Some("late_bills".into()));
    r.exec(e);
    assert!(r.cards().iter().all(|c| c.type_key == "late_bills"));
    assert_eq!(r.m.clear_line(), None);
}

#[test]
fn a_failed_write_says_why_on_its_card() {
    let mut r = Run::new();
    let key = "s:syn-pair-1";
    let e = r.m.act(key, &ActId::Decide("snooze", "exact"));
    // The server refuses (the page would feed the real answer).
    for eff in e {
        if let Effect::Call { then, .. } = eff {
            let more = r.m.call_done(
                then,
                Ok((422, json!({"detail": "this card was decided elsewhere"}))),
            );
            r.exec(more);
        }
    }
    assert_eq!(
        r.card(key).error.as_deref(),
        Some("this card was decided elsewhere")
    );
}

#[test]
fn competing_matches_choose_distinct_bank_rows_and_undo_together() {
    use purser_desktop::attention::model::ReadKey;

    let mut r = Run::new();
    let first = json!({
        "label": "Northwind", "note": "Travel reimbursement", "account_name": "Everyday Checking",
        "expected_date": "2026-12-20", "expected_amount": "810.00", "amount_estimated": true,
        "posted_date": "2026-12-17", "posted_amount": "2398.00", "posted_description": "PAYROLL",
        "reason": "ambiguous"
    });
    let second = json!({
        "label": "Northwind", "note": "Paycheck", "account_name": "Everyday Checking",
        "expected_date": "2026-12-21", "expected_amount": "2400.00", "amount_estimated": true,
        "posted_date": "2026-12-18", "posted_amount": "840.00", "posted_description": "PAYMENTS",
        "reason": "ambiguous"
    });
    let reads = r.m.read_done(
        &ReadKey::Kind("match".into()),
        Ok(json!([
            {"id": "first", "kind": "match", "draft": first},
            {"id": "second", "kind": "match", "draft": second}
        ])),
    );
    assert_eq!(reads.len(), 2);
    r.m.read_done(
        &ReadKey::Competitor("first".into()),
        Ok(json!({
            "suggestion_id": "second", "match_id": "match-2", "source_match_id": "match-1",
            "draft": second
        })),
    );
    let key = "s:first";
    assert!(!r.has("s:second"));
    assert!(r.card(key).title.contains("Travel reimbursement"));
    assert!(r.card(key).title.contains("Paycheck"));
    assert!(r.labels(key).contains(&"Review individually".into()));

    r.m.act(key, &ActId::ComparePair);
    assert!(
        !r.card(key)
            .actions
            .iter()
            .find(|a| a.id == ActId::ConfirmPair)
            .unwrap()
            .enabled
    );
    assert!(r.m.act(key, &ActId::ConfirmPair).is_empty());

    r.m.act(key, &ActId::SelectPair(true));
    let table = r.card(key).table.unwrap();
    assert_eq!(table.rows[1][2], "PAYMENTS");
    assert_eq!(table.rows[3][2], "PAYROLL");
    assert!(
        r.card(key)
            .lines
            .iter()
            .any(|line| line.text.contains("$30.00 more"))
    );

    let effects = r.m.act(key, &ActId::ConfirmPair);
    let [
        Effect::Call {
            path, body, then, ..
        },
    ] = effects.as_slice()
    else {
        panic!("expected one grouped confirmation");
    };
    assert_eq!(path, "/matching/confirm-proposals");
    assert_eq!(
        body.as_ref().unwrap(),
        &json!({
            "suggestion_ids": ["first", "second"], "match_ids": ["match-1", "match-2"], "swapped": true
        })
    );
    assert!(r.m.act(key, &ActId::ConfirmPair).is_empty());
    r.m.call_done(
        then.clone(),
        Ok((200, json!([{"id": "confirmed-1"}, {"id": "confirmed-2"}]))),
    );
    assert_eq!(
        r.card(key).status.as_deref(),
        Some("Both matches confirmed.")
    );

    let effects = r.m.act(key, &ActId::UndoPair);
    let [
        Effect::Call {
            path, body, then, ..
        },
    ] = effects.as_slice()
    else {
        panic!("expected one grouped undo");
    };
    assert_eq!(path, "/matching/undo-proposals");
    assert_eq!(
        body.as_ref().unwrap(),
        &json!({"match_ids": ["confirmed-1", "confirmed-2"]})
    );
    r.m.call_done(then.clone(), Ok((204, Value::Null)));
    assert!(r.card(key).status.is_none());
    r.m.act(key, &ActId::ReviewPairIndividually);
    assert!(r.has("s:second"));
    assert!(r.labels(key).contains(&"Not this one".into()));
}
