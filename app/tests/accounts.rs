//! The Accounts list's data (issue #12), case by case as the web app's own tests
//! (`frontend/src/pages/Accounts.test.tsx`): groups, investment sub-groups, exact subtotals,
//! types in words, the list's items, Sync now's words and the live-balance glow.

use purser_desktop::accounts::{
    self, AccountIcon, AccountRow, ApiConnection, Glows, Item, SyncEntry, group_rows, items,
    listed_groups,
};
use purser_desktop::live::protocol::{Changed, Entity};
use purser_desktop::model::ApiAccount;
use purser_desktop::money::Amount;
use std::collections::HashSet;
use std::time::{Duration, Instant};

fn api(v: serde_json::Value) -> AccountRow {
    serde_json::from_value::<ApiAccount>(v).unwrap().into()
}

fn row(id: &str, name: &str, t: &str, path: &str, balance: &str) -> AccountRow {
    api(
        serde_json::json!({"id": id, "name": name, "type": t, "path": path,
        "balance": balance, "currency": "USD"}),
    )
}

fn mixed() -> Vec<AccountRow> {
    vec![
        row(
            "a-loan",
            "Mortgage",
            "loan",
            "liabilities.mortgage",
            "-250000.0000",
        ),
        row(
            "a-chk",
            "Checking",
            "checking",
            "assets.checking",
            "1200.5000",
        ),
        row(
            "a-brk",
            "Brokerage",
            "brokerage",
            "assets.brokerage",
            "5000.0000",
        ),
        row("a-sav", "Savings", "savings", "assets.savings", "800.2500"),
        api(
            serde_json::json!({"id": "a-car", "name": "Family Car", "type": "property",
            "path": "assets.car", "balance": "18000.0000", "currency": "USD",
            "asset": {"kind": "car", "acquired_on": null, "description": null, "stale": false}}),
        ),
        row(
            "a-cc",
            "Card",
            "credit_card",
            "liabilities.card",
            "-99.9900",
        ),
        row(
            "a-x",
            "Mystery",
            "crypto_wallet",
            "assets.mystery",
            "1.0000",
        ),
    ]
}

#[test]
fn rows_go_into_the_sidebar_groups_in_order_with_exact_subtotals() {
    let groups = group_rows(&mixed());
    let shown: Vec<(&str, usize)> = groups.iter().map(|g| (g.label, g.rows.len())).collect();
    assert_eq!(
        shown,
        [
            ("Banking", 2),
            ("Credit cards", 1),
            ("Investments", 1),
            ("Property", 1),
            ("Loans", 1),
            ("Other", 1)
        ]
    );
    // 1200.50 + 800.25, added as decimals, in the API's order.
    assert_eq!(groups[0].subtotal.display(), "$2,000.75");
    let names: Vec<&str> = groups[0].rows.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["Checking", "Savings"]);
    assert_eq!(groups[4].subtotal.display(), "-$250,000.00");
    assert!(groups.iter().all(|g| g.subgroups.is_empty()));
}

#[test]
fn a_row_leads_with_its_name_and_a_type_in_words_the_path_second() {
    let r = row(
        "a-cc",
        "Rewards Card",
        "credit_card",
        "liabilities.card",
        "-380.0000",
    );
    assert_eq!(r.type_label(), "Credit card");
    assert_eq!(r.path, "liabilities.card");
    assert_eq!(r.balance_display().as_deref(), Some("-$380.00"));
    assert!(r.is_negative());
    assert_eq!(r.icon(), AccountIcon::CreditCard);
    assert_eq!(
        r.accessible_label(),
        "Rewards Card, Credit card, minus $380.00"
    );
    let car = &mixed()[4];
    assert_eq!(car.type_label(), "Asset · Car");
    assert_eq!(car.icon(), AccountIcon::Car);
    // An unknown type is humanized, and its icon is a wallet.
    let x = &mixed()[6];
    assert_eq!(x.type_label(), "Crypto wallet");
    assert_eq!(x.icon(), AccountIcon::Wallet);
    // An asset without a kind is "Other".
    let other = row("p", "Thing", "property", "assets.thing", "1");
    assert_eq!(other.type_label(), "Asset · Other");
    assert_eq!(other.icon(), AccountIcon::Package);
}

#[test]
fn investment_accounts_sit_under_their_groups_each_with_its_subtotal() {
    let rows = vec![
        api(
            serde_json::json!({"id": "i-1", "name": "Example IRA", "type": "brokerage",
            "investment_group": "retirement", "path": "assets.ira", "balance": "2000.0000", "currency": "USD"}),
        ),
        api(
            serde_json::json!({"id": "i-2", "name": "Example Brokerage", "type": "brokerage",
            "investment_group": "brokerage", "path": "assets.brokerage", "balance": "500.0000", "currency": "USD"}),
        ),
        api(
            serde_json::json!({"id": "i-3", "name": "Example HSA", "type": "brokerage",
            "investment_group": "other", "path": "assets.hsa", "balance": "0.10", "currency": "USD"}),
        ),
    ];
    let groups = group_rows(&rows);
    assert_eq!(groups.len(), 1);
    let inv = &groups[0];
    assert_eq!(inv.label, "Investments");
    assert_eq!(inv.subtotal.display(), "$2,500.10");
    let subs: Vec<(&str, String, Vec<&str>)> = inv
        .subgroups
        .iter()
        .map(|s| {
            (
                s.label,
                s.subtotal.display(),
                s.rows.iter().map(|r| r.name.as_str()).collect(),
            )
        })
        .collect();
    assert_eq!(
        subs,
        [
            ("Brokerage", "$500.00".into(), vec!["Example Brokerage"]),
            ("Retirement", "$2,000.00".into(), vec!["Example IRA"]),
            ("Other", "$0.10".into(), vec!["Example HSA"]),
        ]
    );
    // The group's rows follow its sub-groups' order.
    let order: Vec<&str> = inv.rows.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(order, ["i-2", "i-1", "i-3"]);

    // The list: the header, then each sub-heading followed by its accounts.
    let list = items(&groups, &HashSet::new());
    assert_eq!(
        list,
        [
            Item::Group { group: 0 },
            Item::Subgroup {
                group: 0,
                subgroup: 0
            },
            Item::Account { group: 0, row: 0 },
            Item::Subgroup {
                group: 0,
                subgroup: 1
            },
            Item::Account { group: 0, row: 1 },
            Item::Subgroup {
                group: 0,
                subgroup: 2
            },
            Item::Account { group: 0, row: 2 },
        ]
    );
    assert_eq!(
        accounts::subgroup_label(inv, &inv.subgroups[1]),
        "Investments, Retirement, $2,000.00"
    );
}

#[test]
fn investment_accounts_in_one_group_need_no_sub_heading() {
    let rows = vec![
        api(
            serde_json::json!({"id": "i-1", "name": "A", "type": "brokerage",
            "investment_group": "retirement", "path": "a", "balance": "1", "currency": "USD"}),
        ),
        api(
            serde_json::json!({"id": "i-2", "name": "B", "type": "brokerage",
            "investment_group": "retirement", "path": "b", "balance": "2", "currency": "USD"}),
        ),
    ];
    assert!(group_rows(&rows)[0].subgroups.is_empty());
    // A brokerage account the server sent no group for is Brokerage, as on the web.
    let rows = vec![
        api(
            serde_json::json!({"id": "i-1", "name": "A", "type": "brokerage",
            "path": "a", "balance": "1", "currency": "USD"}),
        ),
        api(
            serde_json::json!({"id": "i-2", "name": "B", "type": "brokerage",
            "investment_group": "retirement", "path": "b", "balance": "2", "currency": "USD"}),
        ),
    ];
    let g = &group_rows(&rows)[0];
    assert_eq!(g.subgroups[0].label, "Brokerage");
    assert_eq!(g.subgroups[0].rows[0].id, "i-1");
}

#[test]
fn mixed_currencies_are_not_added() {
    let rows = vec![
        row("a-usd", "Dollar Checking", "checking", "a", "100.0000"),
        api(
            serde_json::json!({"id": "a-eur", "name": "Euro Checking", "type": "checking",
            "path": "b", "balance": "50.0000", "currency": "EUR"}),
        ),
    ];
    let g = &group_rows(&rows)[0];
    assert_eq!(g.subtotal.display(), "Mixed currencies");
    assert_eq!(g.rows[1].balance_display().as_deref(), Some("€50.00"));
    // One currency in any spelling adds up.
    let rows = vec![
        api(
            serde_json::json!({"id": "1", "name": "A", "type": "savings", "path": "a", "balance": "1.50", "currency": "eur"}),
        ),
        api(
            serde_json::json!({"id": "2", "name": "B", "type": "savings", "path": "b", "balance": "-3", "currency": " EUR"}),
        ),
    ];
    assert_eq!(group_rows(&rows)[0].subtotal.display(), "-€1.50");
}

#[test]
fn money_shows_in_its_own_currency() {
    let a = |s: &str| Amount::parse(s).unwrap();
    assert_eq!(a("1234.5").display_in("USD"), "$1,234.50");
    assert_eq!(a("-1234.5").display_in("GBP"), "-£1,234.50");
    assert_eq!(a("3.10").display_in("cad"), "CA$3.10");
    assert_eq!(a("9.5").display_in("CHF"), "CHF\u{a0}9.50");
    assert_eq!(a("-9.5").spoken_in("EUR"), "minus €9.50");
}

#[test]
fn hidden_and_closed_accounts_land_in_their_own_types_group_and_are_badged() {
    let rows = vec![
        row("a-1", "Everyday Checking", "checking", "a", "100.0000"),
        row("a-cc", "Rewards Card", "credit_card", "b", "-20.0000"),
        api(
            serde_json::json!({"id": "a-2", "name": "Old Card", "type": "credit_card",
            "path": "c", "balance": "-5.5000", "currency": "USD", "hidden_at": "2026-10-01T00:00:00Z"}),
        ),
        api(
            serde_json::json!({"id": "a-3", "name": "Closed Savings", "type": "savings",
            "path": "d", "balance": "0.2500", "currency": "USD", "closed_at": "2026-09-01T00:00:00Z"}),
        ),
    ];
    let groups = group_rows(&rows);
    assert_eq!(groups[0].subtotal.display(), "$100.25");
    assert_eq!(groups[1].subtotal.display(), "-$25.50");
    let old = &groups[1].rows[1];
    assert_eq!(old.badges(), ["hidden"]);
    assert_eq!(
        old.accessible_label(),
        "Old Card, Credit card, hidden, minus $5.50"
    );
    assert_eq!(groups[0].rows[1].badges(), ["closed"]);
    assert_eq!(
        accounts::read_path(true, false),
        "/accounts?include_balances=true&include_hidden=true&include_closed=false"
    );
}

#[test]
fn a_folded_group_shows_only_its_header_and_keeps_its_subtotal() {
    let groups = group_rows(&mixed());
    let all = items(&groups, &HashSet::new());
    let folded = items(&groups, &HashSet::from(["banking".to_string()]));
    assert_eq!(all.len() - folded.len(), 2);
    assert_eq!(folded[0], Item::Group { group: 0 });
    assert_eq!(folded[1], Item::Group { group: 1 });
    assert_eq!(
        accounts::group_label(&groups[0], false),
        "Banking, 2 accounts, $2,000.75, collapsed"
    );
    assert_eq!(
        accounts::group_label(&groups[2], true),
        "Investments, 1 account, $5,000.00, expanded"
    );
}

#[test]
fn folds_are_remembered_and_a_bad_file_means_all_open() {
    let dir = std::env::temp_dir().join(format!("purser-accounts-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(accounts::load_collapsed(&dir).is_empty());
    let folded = HashSet::from(["loans".to_string(), "banking".to_string()]);
    accounts::save_collapsed(&dir, &folded).unwrap();
    assert_eq!(accounts::load_collapsed(&dir), folded);
    std::fs::write(dir.join("accounts-list.toml"), "not = [toml").unwrap();
    assert!(accounts::load_collapsed(&dir).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- Sync now ----------------------------------------------------------------------------------

fn entries(v: serde_json::Value) -> Vec<SyncEntry> {
    serde_json::from_value(v).unwrap()
}

#[test]
fn sync_says_what_came_in() {
    let line = accounts::sync_line(&entries(serde_json::json!([
        {"connection_id": "c-1", "provider": "simplefin", "ok": true,
         "accounts": [{"account_id": "a-1", "imported": 4, "balance_date": "2026-11-16"}]},
        {"connection_id": "c-2", "provider": "plaid", "ok": true,
         "accounts": [{"account_id": "a-2", "imported": 0, "balance_date": null}]}
    ])));
    assert_eq!(line.text(), "4 new transactions · 2 connections synced");
    let line = accounts::sync_line(&entries(serde_json::json!([
        {"connection_id": "c-1", "provider": "simplefin", "ok": true, "accounts": []}
    ])));
    assert_eq!(line.text(), "No new transactions · 1 connection synced");
}

#[test]
fn a_failed_connection_is_named_with_the_servers_words() {
    let line = accounts::sync_line(&entries(serde_json::json!([
        {"connection_id": "c-1", "provider": "simplefin", "ok": false,
         "error": "Bridge rate limit reached (24 fetches/day); try later", "imported": null},
        {"connection_id": "c-2", "provider": "simplefin", "ok": true,
         "accounts": [{"account_id": "a-2", "imported": 1, "balance_date": null}]}
    ])));
    assert_eq!(
        line.text(),
        "1 new transaction · 1 of 2 connections synced · SimpleFIN did not sync: Bridge rate limit reached (24 fetches/day); try later"
    );
    assert_eq!(line.failed.len(), 1);
}

#[test]
fn what_a_provider_reported_is_said_in_place_of_the_webs_link() {
    let line = accounts::sync_line(&entries(serde_json::json!([
        {"connection_id": "c-1", "provider": "simplefin", "ok": true,
         "issues": [{"code": "con.auth", "msg": "Example Bank needs a new login"}]}
    ])));
    assert_eq!(
        line.text(),
        "No new transactions · 1 connection synced · SimpleFIN reported with the latest sync: Example Bank needs a new login"
    );
}

fn conn(status: &str, next: Option<&str>) -> ApiConnection {
    ApiConnection {
        id: "c".into(),
        provider: "simplefin".into(),
        status: status.into(),
        next_fetch_at: next.map(String::from),
        last_fetch_at: None,
    }
}

#[test]
fn sync_is_switched_off_once_every_connection_used_the_days_requests() {
    let now = accounts::parse_timestamp("2026-12-14T12:00:00Z").unwrap();
    // No limit while any connection has requests left.
    assert_eq!(
        accounts::next_request(
            &[
                conn("active", Some("2026-12-14T15:00:00Z")),
                conn("active", None)
            ],
            now
        ),
        None
    );
    let next = accounts::next_request(
        &[
            conn("active", Some("2026-12-14T15:00:00Z")),
            conn("active", Some("2026-12-14T14:30:00+00:00")),
        ],
        now,
    )
    .unwrap();
    // The clock time, as the web gives it; the wait only when the local zone cannot be read.
    let eastern = chrono::FixedOffset::west_opt(5 * 3600).unwrap();
    assert_eq!(
        accounts::limit_words(next, now, accounts::clock_words(next, &eastern)),
        "Today's requests are used. Next request available Dec 14, 2026, 9:30 AM."
    );
    assert_eq!(
        accounts::limit_words(next, now, None),
        "Today's requests are used. Next request available in 2 hours 30 minutes."
    );
    assert_eq!(accounts::wait_words(3600), "in 1 hour");
    assert_eq!(accounts::wait_words(61), "in 2 minutes");
    assert_eq!(accounts::wait_words(0), "in less than a minute");
    // Removed connections are not offered.
    assert!(!conn("disabled", None).is_live());
    assert!(conn("error", None).is_live());
}

#[test]
fn timestamps_parse_with_offsets_and_fractions() {
    let t = |s| accounts::parse_timestamp(s);
    assert_eq!(t("1970-01-01T00:00:00Z"), Some(0));
    assert_eq!(t("2026-12-14T15:00:00.123456Z"), t("2026-12-14T15:00:00Z"));
    assert_eq!(t("2026-12-14T16:00:00+01:00"), t("2026-12-14T15:00:00Z"));
    assert_eq!(t("2026-12-14T10:00:00-0500"), t("2026-12-14T15:00:00Z"));
    assert_eq!(
        t("2024-03-01T00:00:00Z").unwrap() - t("2024-02-28T00:00:00Z").unwrap(),
        2 * 86_400
    );
    assert_eq!(t("2026-12-14"), None);
    assert_eq!(t("2026-13-01T00:00:00Z"), None);
}

// ---- live balances ---------------------------------------------------------------------------------

#[test]
fn a_changed_balance_glows_with_its_previous_value() {
    let old = mixed();
    let mut new = old.clone();
    new[1].balance = Some("1150.5000".into());
    let mut g = Glows::default();
    let now = Instant::now();
    let lit = g.update(&old, &new, now);
    assert_eq!(lit, ["a-chk"]);
    let (glow, strength) = g.get("a-chk", now).unwrap();
    assert_eq!(glow.previous.balance.as_deref(), Some("$1,200.50"));
    assert_eq!(glow.previous.spoken(), "was $1,200.50");
    assert!(!glow.by_agent);
    assert!(strength > 0.99);
    // The same value written differently is no change.
    let mut same = new.clone();
    same[1].balance = Some("1150.50".into());
    assert!(g.update(&new, &same, now).is_empty());
    // It fades out.
    assert!(g.get("a-chk", now + accounts::GLOW).is_none());
    assert!(!g.prune(now + accounts::GLOW + Duration::from_millis(1)));
}

#[test]
fn an_agent_change_carries_the_agents_name_and_a_bulk_change_does_not_glow() {
    let old = mixed();
    let mut new = old.clone();
    new[0].balance = Some("-249000.0000".into());
    let now = Instant::now();
    let mut g = Glows::default();
    g.notice(
        &Changed {
            entities: vec![Entity {
                kind: "transaction".into(),
                id: "t-1".into(),
            }],
            request_ids: vec!["r-1".into()],
            ..Default::default()
        },
        now,
    );
    assert_eq!(g.update(&old, &new, now), ["a-loan"]);
    assert!(g.get("a-loan", now).unwrap().0.by_agent);

    let mut g = Glows::default();
    g.notice(
        &Changed {
            bulk: true,
            ..Default::default()
        },
        now,
    );
    assert!(g.update(&old, &new, now).is_empty());
}

#[test]
fn an_account_a_notice_names_glows_even_when_nothing_shown_changed() {
    let rows = mixed();
    let now = Instant::now();
    let mut g = Glows::default();
    g.notice(
        &Changed {
            entities: vec![Entity {
                kind: "account".into(),
                id: "a-sav".into(),
            }],
            ..Default::default()
        },
        now,
    );
    assert_eq!(g.update(&rows, &rows, now), ["a-sav"]);
    // A new account glows too.
    let mut more = rows.clone();
    more.push(row("a-new", "New Savings", "savings", "assets.new", "1"));
    assert_eq!(Glows::default().update(&rows, &more, now), ["a-new"]);
}

#[test]
fn clock_times_read_as_the_webs() {
    let t = |s| accounts::parse_timestamp(s).unwrap();
    let utc = chrono::Utc;
    let plus1 = chrono::FixedOffset::east_opt(3600).unwrap();
    assert_eq!(
        accounts::clock_words(t("2026-12-14T15:00:00Z"), &utc).as_deref(),
        Some("Dec 14, 2026, 3:00 PM")
    );
    assert_eq!(
        accounts::clock_words(t("2026-12-31T23:05:00Z"), &plus1).as_deref(),
        Some("Jan 1, 2027, 12:05 AM")
    );
    assert_eq!(
        accounts::clock_words(t("2026-07-04T12:00:00Z"), &utc).as_deref(),
        Some("Jul 4, 2026, 12:00 PM")
    );
}

#[test]
fn the_sidebar_groups_with_the_same_sub_groups() {
    use purser_desktop::model::{AccountSummary, group_accounts};
    let a = |id: &str, group: Option<&str>, bal: &str| AccountSummary {
        id: id.into(),
        name: format!("Account {id}"),
        account_type: "brokerage".into(),
        balance: Some(bal.into()),
        currency: "USD".into(),
        investment_group: group.map(String::from),
        favorite: false,
    };
    let groups = group_accounts(&[
        a("ira", Some("retirement"), "2000.0000"),
        a("brk", Some("brokerage"), "500.0000"),
    ]);
    let inv = &groups[0];
    assert_eq!(inv.subtotal_display(), "$2,500.00");
    let subs: Vec<(&str, String, &str)> = inv
        .subgroups
        .iter()
        .map(|s| (s.label, s.subtotal_display(), s.accounts[0].id.as_str()))
        .collect();
    assert_eq!(
        subs,
        [
            ("Brokerage", "$500.00".into(), "brk"),
            ("Retirement", "$2,000.00".into(), "ira")
        ]
    );
    let order: Vec<&str> = inv.accounts.iter().map(|a| a.id.as_str()).collect();
    assert_eq!(order, ["brk", "ira"]);
    // One group: no sub-headings, as before.
    assert!(
        group_accounts(&[a("brk", None, "1")])[0]
            .subgroups
            .is_empty()
    );
}

/// An account as the server sends it, a favorite or not.
fn listed(id: &str, name: &str, t: &str, group: Option<&str>, favorite: bool) -> AccountRow {
    api(serde_json::json!({
        "id": id, "name": name, "type": t, "balance": "10.00", "currency": "USD",
        "investment_group": group,
        "favorite_at": favorite.then_some("2026-12-24T09:00:00Z"),
    }))
}

fn names(rows: &[AccountRow]) -> Vec<&str> {
    rows.iter().map(|r| r.name.as_str()).collect()
}

#[test]
fn favorites_come_first_in_their_group_by_name() {
    let rows = [
        listed("1", "Travel Fund", "savings", None, false),
        listed("2", "rainy day", "savings", None, true),
        listed("3", "Bills Checking", "checking", None, false),
        listed("4", "Joint Checking", "checking", None, true),
        listed("5", "Visa", "credit_card", None, false),
        listed("6", "Amex", "credit_card", None, false),
    ];
    let groups = listed_groups(&rows);
    // By name whatever the case, then the rest as the server sent them.
    assert_eq!(
        names(&groups[0].rows),
        [
            "Joint Checking",
            "rainy day",
            "Travel Fund",
            "Bills Checking"
        ]
    );
    assert_eq!(groups[0].subtotal.display(), "$40.00");
    // A group without a favorite is as it was, and no favorite leaves its group.
    assert_eq!(names(&groups[1].rows), ["Visa", "Amex"]);
    // The keyboard moves in the order drawn.
    let order: Vec<Item> = items(&groups, &HashSet::new());
    assert_eq!(order[1], Item::Account { group: 0, row: 0 });
    assert!(
        groups[0].rows[0]
            .accessible_label()
            .starts_with("Favorite, Joint Checking, Checking")
    );
    assert!(
        groups[0].rows[2]
            .accessible_label()
            .starts_with("Travel Fund, Savings")
    );
}

#[test]
fn favorites_come_first_in_their_investment_sub_group() {
    let rows = [
        listed("1", "Roth IRA", "brokerage", Some("retirement"), false),
        listed("2", "Taxable", "brokerage", Some("brokerage"), false),
        listed("3", "401k", "brokerage", Some("retirement"), true),
        listed("4", "Play Money", "brokerage", Some("brokerage"), true),
    ];
    let g = &listed_groups(&rows)[0];
    let subs: Vec<Vec<&str>> = g.subgroups.iter().map(|s| names(&s.rows)).collect();
    assert_eq!(subs, [["Play Money", "Taxable"], ["401k", "Roth IRA"]]);
    assert_eq!(
        names(&g.rows),
        ["Play Money", "Taxable", "401k", "Roth IRA"]
    );
}

#[test]
fn a_list_from_a_server_without_favorites_is_unchanged() {
    // `mixed()` has no `favorite_at`, as 2026.12.7 answers.
    assert!(mixed().iter().all(|r| !r.favorite));
    assert_eq!(listed_groups(&mixed()), group_rows(&mixed()));
}
