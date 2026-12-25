use purser_desktop::config::StartPage;
use purser_desktop::model::{
    self, AccountSummary, ApiAccount, Connection, Session, group_accounts, sum_decimal,
};
use purser_desktop::nav::Route;

fn acct(id: &str, t: &str, bal: Option<&str>, cur: &str) -> AccountSummary {
    AccountSummary {
        id: id.into(),
        name: format!("Account {id}"),
        account_type: t.into(),
        balance: bal.map(String::from),
        currency: cur.into(),
        investment_group: None,
        favorite: false,
    }
}

#[test]
fn accounts_group_as_the_web_sidebar_groups_them() {
    let groups = group_accounts(&[
        acct("1", "loan", Some("-1000.00"), "USD"),
        acct("2", "checking", Some("10.10"), "USD"),
        acct("3", "savings", Some("0.20"), "USD"),
        acct("4", "crypto_wallet", Some("5"), "USD"),
        acct("5", "credit_card", Some("-3.3333"), "USD"),
    ]);
    let keys: Vec<&str> = groups.iter().map(|g| g.key).collect();
    assert_eq!(keys, ["banking", "credit_cards", "loans", "other"]);
    assert_eq!(groups[0].label, "Banking");
    assert_eq!(groups[0].accounts.len(), 2);
}

#[test]
fn subtotals_are_exact_decimal_sums() {
    // 0.1 + 0.2 is the float trap; decimal strings never fall in it.
    assert_eq!(sum_decimal(["0.1", "0.2"]).as_deref(), Some("0.3"));
    assert_eq!(
        sum_decimal(["4210.5500", "12500.00"]).as_deref(),
        Some("16710.55")
    );
    assert_eq!(sum_decimal(["-845.12"]).as_deref(), Some("-845.12"));
    assert_eq!(sum_decimal(["1", "x"]), None);
    let g = &group_accounts(&[
        acct("1", "checking", Some("0.10"), "USD"),
        acct("2", "savings", Some("0.20"), "USD"),
        acct("3", "cash", None, "USD"),
    ])[0];
    assert_eq!(g.subtotal.as_deref(), Some("0.3"));
    assert_eq!(g.subtotal_display(), "$0.30");
}

#[test]
fn a_group_mixing_currencies_has_no_subtotal() {
    let g = &group_accounts(&[
        acct("1", "checking", Some("1.00"), "USD"),
        acct("2", "checking", Some("1.00"), "eur"),
    ])[0];
    assert_eq!(g.subtotal, None);
    assert_eq!(g.subtotal_display(), "Mixed currencies");
}

#[test]
fn hidden_and_closed_accounts_are_left_out() {
    let raw = r#"[
        {"id":"a","name":"Open","type":"checking","balance":"1.00","currency":"USD"},
        {"id":"b","name":"Hidden","type":"checking","balance":"1.00","currency":"USD","hidden_at":"2026-01-01T00:00:00Z"},
        {"id":"c","name":"Closed","type":"checking","balance":"1.00","currency":"USD","closed_at":"2026-01-01T00:00:00Z"}
    ]"#;
    let list: Vec<ApiAccount> = serde_json::from_str(raw).unwrap();
    let kept: Vec<_> = list
        .into_iter()
        .filter_map(ApiAccount::into_summary)
        .collect();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].name, "Open");
}

#[test]
fn the_attention_words() {
    let mut s = Session::default();
    assert_eq!(s.attention_words(), None);
    s.attention = Some(1);
    assert_eq!(s.attention_words().as_deref(), Some("1 item"));
    s.attention = Some(4);
    assert_eq!(s.attention_words().as_deref(), Some("4 items"));
}

#[test]
fn synthetic_accounts_use_example_names_only() {
    for a in model::synthetic_accounts() {
        assert!(a.id.starts_with("syn-"));
        assert!(a.balance.as_deref().is_some_and(|b| b.contains('.')));
    }
}

#[test]
fn start_pages_and_routes() {
    assert_eq!(
        StartPage::parse("bills"),
        Some(StartPage::Route(Route::BillsAndIncome))
    );
    assert_eq!(
        StartPage::parse("account:Everyday Checking"),
        Some(StartPage::AccountNamed("Everyday Checking".into()))
    );
    for route in Route::SECTIONS {
        assert_eq!(
            StartPage::parse(route.kind()),
            Some(StartPage::Route(route))
        );
    }
    assert_eq!(StartPage::parse("missing-page"), None);
    let a = Route::Account {
        id: "x".into(),
        name: "Everyday Checking".into(),
    };
    assert_eq!(a.title(), "Everyday Checking");
    assert!(a.marks(&Route::Account {
        id: "x".into(),
        name: "renamed".into()
    }));
    assert!(!Route::Overview.marks(&Route::Accounts));
}

#[test]
fn the_status_line_names_the_server_and_its_trust() {
    use purser_desktop::model::Trust;
    use purser_desktop::shell::status_line::server_words;
    assert_eq!(
        server_words(&Session::default()),
        "Server: not connected yet"
    );
    let s = Session {
        server: Some("purser.example.com:8443".into()),
        trust: Some(Trust::PinnedCa),
        connection: Connection::SignedIn,
        ..Session::default()
    };
    assert_eq!(
        server_words(&s),
        "Server: purser.example.com:8443, signed in, pinned Purser CA"
    );
    // The signed-in person is named at the sidebar's foot, not here (L81 amends L45).
    let named = Session {
        user: Some("alex@example.com".into()),
        ..s.clone()
    };
    assert_eq!(
        server_words(&named),
        "Server: purser.example.com:8443, signed in, pinned Purser CA"
    );
    // Drawn short; the words above are its accessible name and tooltip.
    assert_eq!(
        purser_desktop::shell::status_line::server_short(&named),
        "purser.example.com:8443 · pinned certificate"
    );
    let memory = Session {
        memory_only: true,
        ..s.clone()
    };
    assert!(server_words(&memory).ends_with("sign-in not saved (no keyring)"));
    let changed = Session {
        connection: Connection::IdentityChanged,
        ..s
    };
    assert!(server_words(&changed).contains("re-pair this server"));
}

#[test]
fn a_favorite_is_read_and_the_session_keeps_the_servers_order() {
    let raw = r#"[
        {"id":"a","name":"Everyday Checking","type":"checking","balance":"1.00","favorite_at":null},
        {"id":"b","name":"Rainy Day Savings","type":"savings","balance":"2.00","favorite_at":"2026-12-24T09:00:00Z"},
        {"id":"c","name":"Old Server Cash","type":"cash","balance":"3.00"}
    ]"#;
    let list: Vec<ApiAccount> = serde_json::from_str(raw).unwrap();
    let accounts: Vec<AccountSummary> = list
        .into_iter()
        .filter_map(ApiAccount::into_summary)
        .collect();
    let favorites: Vec<bool> = accounts.iter().map(|a| a.favorite).collect();
    assert_eq!(
        favorites,
        [false, true, false],
        "absent is not a favorite (2026.12.7)"
    );
    // The palette lists the accounts from the session: an account is picked there, so the
    // order is the server's; the sidebar orders its own list.
    let ids: Vec<String> = group_accounts(&accounts)[0]
        .accounts
        .iter()
        .map(|a| a.id.clone())
        .collect();
    assert_eq!(ids, ["a", "b", "c"]);
}
