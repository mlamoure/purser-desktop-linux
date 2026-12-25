//! Live updates without a socket: the protocol frames, close codes and delays, the subscription
//! registry, the register merge and the glow (issue #5). The socket itself is exercised in
//! `live_driver.rs`, and against a server in the desktop suite's `live` check.

use purser_desktop::data::{Cleared, Row};
use purser_desktop::live::glow::{self, Glows, Merge, Previous, merge_head};
use purser_desktop::live::protocol::{
    self, AfterClose, Backoff, Changed, ClientFrame, QueryValue, ServerFrame, after_close,
};
use purser_desktop::live::registry::{Note, Registry, Via};
use purser_desktop::money::Amount;
use purser_desktop::shell::state::refresh_delay;
use serde_json::json;
use std::time::{Duration, Instant};

// ---- protocol ------------------------------------------------------------------------------------

#[test]
fn client_frames_match_the_protocol() {
    assert_eq!(
        ClientFrame::Auth { token: "tok" }.to_json(),
        r#"{"type":"auth","token":"tok"}"#
    );
    let q = protocol::query(&[
        ("account", "a1"),
        ("status", "pending"),
        ("status", "posted"),
    ]);
    assert_eq!(
        q.get("status"),
        Some(&QueryValue::Many(vec!["pending".into(), "posted".into()]))
    );
    let v: serde_json::Value = serde_json::from_str(
        &ClientFrame::Subscribe {
            id: "r-1",
            path: "/transactions",
            query: &q,
            etag: None,
        }
        .to_json(),
    )
    .unwrap();
    assert_eq!(
        v,
        json!({"type": "subscribe", "id": "r-1", "path": "/transactions",
               "query": {"account": "a1", "status": ["pending", "posted"]}})
    );
    let with_etag = ClientFrame::Subscribe {
        id: "r-1",
        path: "/x",
        query: &Default::default(),
        etag: Some("e1"),
    }
    .to_json();
    assert!(with_etag.contains(r#""etag":"e1""#));
    assert_eq!(
        ClientFrame::Unsubscribe { id: "r-1" }.to_json(),
        r#"{"type":"unsubscribe","id":"r-1"}"#
    );
    // REST reads of the same query repeat the parameter, in order.
    assert_eq!(
        protocol::query_pairs(&q),
        vec![
            ("account".to_string(), "a1".to_string()),
            ("status".into(), "pending".into()),
            ("status".into(), "posted".into())
        ]
    );
}

#[test]
fn server_frames_parse() {
    let p = |s: &str| ServerFrame::parse(s).unwrap();
    assert_eq!(
        p(
            r#"{"type":"ready","protocol":1,"max_subscriptions":200,"expires_at":"2026-12-20T12:00:00Z"}"#
        ),
        ServerFrame::Ready {
            protocol: Some(1),
            max_subscriptions: Some(200),
            expires_at: Some("2026-12-20T12:00:00Z".into())
        }
    );
    // A re-auth's ready carries only expires_at.
    assert!(matches!(
        p(r#"{"type":"ready","expires_at":null}"#),
        ServerFrame::Ready { protocol: None, .. }
    ));
    match p(
        r#"{"type":"update","id":"r-1","etag":"e2","status":200,"body":{"items":[],"total":0}}"#,
    ) {
        ServerFrame::Update(a) => {
            assert_eq!(
                (a.id.as_str(), a.etag.as_str(), a.status),
                ("r-1", "e2", 200)
            );
            assert_eq!(a.body["total"], 0);
        }
        other => panic!("{other:?}"),
    }
    // A refused read is its REST status and body.
    assert!(matches!(
        p(r#"{"type":"snapshot","id":"r","etag":"e","status":404,"body":{"detail":"Not found"}}"#),
        ServerFrame::Snapshot(a) if a.status == 404
    ));
    assert_eq!(
        p(r#"{"type":"unchanged","id":"r","etag":"e"}"#),
        ServerFrame::Unchanged {
            id: "r".into(),
            etag: "e".into()
        }
    );
    assert_eq!(
        p(r#"{"type":"refetch","ids":["a","b"]}"#),
        ServerFrame::Refetch {
            ids: vec!["a".into(), "b".into()]
        }
    );
    assert_eq!(
        p(r#"{"type":"error","id":"r","code":"too_large","detail":"read it over REST"}"#),
        ServerFrame::Error {
            id: Some("r".into()),
            code: "too_large".into(),
            detail: Some("read it over REST".into())
        }
    );
    assert!(matches!(
        p(r#"{"type":"error","code":"auth_too_soon","detail":"wait"}"#),
        ServerFrame::Error { id: None, .. }
    ));
    assert_eq!(p(r#"{"type":"auth_required"}"#), ServerFrame::AuthRequired);
    match p(
        r#"{"type":"changed","entities":[{"type":"transaction","id":"t1"},{"type":"account","id":"a1"}],"request_ids":["q1"]}"#,
    ) {
        ServerFrame::Changed(c) => {
            assert!(c.by_agent());
            assert_eq!(c.transaction_ids().collect::<Vec<_>>(), vec!["t1"]);
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        p(r#"{"type":"changed","bulk":true}"#),
        ServerFrame::Changed(Changed { bulk: true, .. })
    ));
    // A newer server's frame is ignored, not an error.
    assert_eq!(p(r#"{"type":"something_new","x":1}"#), ServerFrame::Unknown);
    assert!(ServerFrame::parse("not json").is_none());
}

#[test]
fn close_codes_decide_what_happens_next() {
    assert_eq!(after_close(Some(4401)), AfterClose::Unauthorized);
    assert_eq!(after_close(Some(4429)), AfterClose::Evicted);
    assert_eq!(after_close(Some(1008)), AfterClose::Rejected);
    assert_eq!(after_close(Some(1009)), AfterClose::Rejected);
    for code in [
        Some(1000),
        Some(1001),
        Some(1006),
        Some(1011),
        Some(1012),
        Some(1013),
        None,
    ] {
        assert_eq!(after_close(code), AfterClose::Reconnect, "{code:?}");
    }
}

#[test]
fn backoff_doubles_to_its_cap_and_resets() {
    let mut b = Backoff::reconnect();
    let delays: Vec<u64> = (0..7).map(|_| b.next_delay().as_secs()).collect();
    assert_eq!(delays, vec![1, 2, 4, 8, 16, 30, 30]);
    b.reset();
    assert_eq!(b.next_delay(), Duration::from_secs(1));
    let mut e = Backoff::evicted();
    let delays: Vec<u64> = (0..5).map(|_| e.next_delay().as_secs()).collect();
    assert_eq!(delays, vec![30, 60, 120, 240, 300]);
}

#[test]
fn the_socket_is_wss_on_the_same_server_and_never_plain_http() {
    let u = |s: &str| url::Url::parse(s).unwrap();
    assert_eq!(
        protocol::socket_url(&u("https://purser.example.com:8443/"))
            .unwrap()
            .as_str(),
        "wss://purser.example.com:8443/live"
    );
    assert_eq!(
        protocol::socket_url(&u("https://purser.example.com/app?x=1"))
            .unwrap()
            .as_str(),
        "wss://purser.example.com/live"
    );
    assert!(protocol::socket_url(&u("http://purser.example.com/")).is_none());
}

// ---- registry ------------------------------------------------------------------------------------

fn answer(kind: &str, id: &str, etag: &str) -> ServerFrame {
    ServerFrame::parse(&format!(
        r#"{{"type":"{kind}","id":"{id}","etag":"{etag}","status":200,"body":{{"n":"{etag}"}}}}"#
    ))
    .unwrap()
}

#[test]
fn registry_resubscribes_with_the_last_etag() {
    let mut r = Registry::default();
    let f = r.subscribe(
        "reg-1",
        "/transactions",
        protocol::query(&[("limit", "200")]),
    );
    assert!(f.unwrap().contains(r#""id":"reg-1""#));
    // Subscribing again to the same read sends it again (a refresh) without losing the ETag.
    let (notes, _) = r.apply(&answer("snapshot", "reg-1", "e1"));
    assert!(matches!(&notes[..], [Note::Answer { first: true, .. }]));
    let (notes, _) = r.apply(&answer("update", "reg-1", "e2"));
    assert!(matches!(&notes[..], [Note::Answer { first: false, .. }]));
    let again = r.resubscribe_all();
    assert_eq!(again.len(), 1);
    assert!(again[0].contains(r#""etag":"e2""#));
    // Unchanged keeps the copy and says so.
    let (notes, _) = r.apply(&ServerFrame::Unchanged {
        id: "reg-1".into(),
        etag: "e2".into(),
    });
    assert_eq!(notes, vec![Note::Unchanged { id: "reg-1".into() }]);
    // A fresh snapshot after a reconnect is a change (it happened while the socket was down).
    let (notes, _) = r.apply(&answer("snapshot", "reg-1", "e2b"));
    assert!(matches!(&notes[..], [Note::Answer { first: false, .. }]));
    let (notes, _) = r.apply(&answer("snapshot", "reg-1", "e2"));
    assert!(matches!(&notes[..], [Note::Answer { first: false, .. }]));
    // Refetch asks again with the last ETag.
    let (_, out) = r.apply(&ServerFrame::Refetch {
        ids: vec!["reg-1".into(), "gone".into()],
    });
    assert_eq!(out.len(), 1);
    assert!(out[0].contains(r#""etag":"e2""#));
    // Answers for a dropped subscription are stale.
    assert!(r.unsubscribe("reg-1").unwrap().contains("unsubscribe"));
    let (notes, _) = r.apply(&answer("update", "reg-1", "e3"));
    assert!(notes.is_empty());
}

/// A page kept for Back or Forward: its reads stop on the socket and over REST, and ask with
/// their last ETag when it is shown again.
#[test]
fn a_hidden_pages_reads_wait_and_catch_up() {
    let mut r = Registry::default();
    r.subscribe("overview-1", "/budgets", Default::default());
    r.subscribe("register-2", "/transactions", Default::default());
    r.apply(&answer("snapshot", "overview-1", "e1"));
    let frame = r.pause("overview-1").expect("the socket stops reading it");
    assert!(frame.contains("unsubscribe"), "{frame}");
    assert!(r.pause("overview-1").is_none(), "only once");
    // Neither a reconnect, nor polling, nor the server's refetch reads it meanwhile.
    assert_eq!(r.resubscribe_all().len(), 1);
    assert_eq!(r.to_poll(false).len(), 1);
    let refetch = ServerFrame::Refetch {
        ids: vec!["overview-1".into()],
    };
    assert!(r.apply(&refetch).1.is_empty());
    // Shown again: the same read, with the ETag it had; what changed meanwhile is a change.
    let again = r
        .subscribe("overview-1", "/budgets", Default::default())
        .expect("read again");
    assert!(again.contains(r#""etag":"e1""#), "{again}");
    let (notes, _) = r.apply(&answer("snapshot", "overview-1", "e2"));
    assert!(matches!(&notes[..], [Note::Answer { first: false, .. }]));
    // Dropped while hidden: the server already let go of it.
    r.pause("overview-1");
    assert!(r.unsubscribe("overview-1").is_none());
}

#[test]
fn refused_reads_move_to_rest_and_are_polled() {
    let mut r = Registry::default();
    r.subscribe("big", "/transactions", Default::default());
    r.subscribe("small", "/accounts", Default::default());
    let (notes, _) = r.apply(&ServerFrame::Error {
        id: Some("big".into()),
        code: "too_large".into(),
        detail: None,
    });
    assert_eq!(
        notes,
        vec![Note::MovedToRest {
            id: "big".into(),
            code: "too_large".into()
        }]
    );
    assert_eq!(r.get("big").unwrap().via, Via::Rest("too_large".into()));
    // With the socket open only the refused read is polled; closed, every read is.
    let open: Vec<String> = r.to_poll(true).into_iter().map(|(id, ..)| id).collect();
    assert_eq!(open, vec!["big"]);
    assert_eq!(r.to_poll(false).len(), 2);
    // Resubscribing leaves it out.
    assert_eq!(r.resubscribe_all().len(), 1);
    // Polling passes on only bodies that changed.
    assert!(matches!(
        r.polled("big", 200, b"{\"a\":1}".to_vec()),
        Some(Note::Answer { first: true, .. })
    ));
    assert!(r.polled("big", 200, b"{\"a\":1}".to_vec()).is_none());
    assert!(matches!(
        r.polled("big", 200, b"{\"a\":2}".to_vec()),
        Some(Note::Answer { first: false, .. })
    ));
    // `unavailable` is retried on the socket at the next connection.
    r.apply(&ServerFrame::Error {
        id: Some("small".into()),
        code: "unavailable".into(),
        detail: None,
    });
    assert_eq!(r.get("small").unwrap().via, Via::Rest("unavailable".into()));
    r.retry_unavailable();
    assert_eq!(r.get("small").unwrap().via, Via::Socket);
}

#[test]
fn registry_keeps_within_the_servers_limits() {
    let mut r = Registry::default();
    r.set_max(Some(2));
    assert!(r.subscribe("a", "/a", Default::default()).is_some());
    assert!(r.subscribe("b", "/b", Default::default()).is_some());
    assert!(r.subscribe("c", "/c", Default::default()).is_none());
    assert_eq!(r.get("c").unwrap().via, Via::Rest("too_many".into()));
    // A frame over 16 KiB is read over REST.
    let long = "x".repeat(protocol::MAX_CLIENT_FRAME_BYTES);
    let mut r = Registry::default();
    assert!(
        r.subscribe("q", "/transactions", protocol::query(&[("q", &long)]))
            .is_none()
    );
    assert_eq!(r.get("q").unwrap().via, Via::Rest("too_large".into()));
}

// ---- register merge ------------------------------------------------------------------------------

fn row(id: &str, amount: &str) -> Row {
    Row {
        id: id.into(),
        date: "2026-12-10".into(),
        payee: format!("Payee {id}"),
        amount: Amount::parse(amount).unwrap(),
        cleared: Cleared::Cleared,
    }
}

fn ids(rows: &[Row]) -> Vec<&str> {
    rows.iter().map(|r| r.id.as_str()).collect()
}

#[test]
fn a_new_row_at_the_top_pushes_the_head_down() {
    // Head of 3, plus 2 older rows.
    let old = vec![
        row("c", "-3.00"),
        row("b", "-2.00"),
        row("a", "-1.00"),
        row("z", "-9.00"),
        row("y", "-8.00"),
    ];
    let m = merge_head(
        &old,
        3,
        vec![row("d", "-4.00"), row("c", "-3.00"), row("b", "-2.00")],
    );
    assert_eq!(ids(&m.rows), vec!["d", "c", "b", "a", "z", "y"]);
    assert_eq!(m.added, vec!["d"]);
    assert!(m.changed.is_empty() && m.removed.is_empty());
    assert_eq!(m.head_len, 3);
}

#[test]
fn an_edited_row_keeps_its_previous_values() {
    let old = vec![row("b", "-2.00"), row("a", "-1.00")];
    let mut edited = row("a", "-1.50");
    edited.cleared = Cleared::Pending;
    let m = merge_head(&old, 2, vec![row("b", "-2.00"), edited]);
    assert_eq!(ids(&m.rows), vec!["b", "a"]);
    assert_eq!(m.changed.len(), 1);
    let (id, prev) = &m.changed[0];
    assert_eq!(id, "a");
    assert_eq!(prev.amount, Amount::parse("-1.00"));
    assert_eq!(prev.cleared, Some(Cleared::Cleared));
    assert_eq!(prev.payee, None);
    assert_eq!(
        prev.spoken(),
        format!(
            "was {}, was cleared",
            Amount::parse("-1.00").unwrap().spoken()
        )
    );
}

#[test]
fn a_deleted_row_leaves_and_the_next_row_moves_up() {
    // Head of 3 (c, b, a), then z: b is deleted, z moves into the head.
    let old = vec![
        row("c", "-3"),
        row("b", "-2"),
        row("a", "-1"),
        row("z", "-9"),
    ];
    let m = merge_head(
        &old,
        3,
        vec![row("c", "-3"), row("a", "-1"), row("z", "-9")],
    );
    assert_eq!(ids(&m.rows), vec!["c", "a", "z"]);
    assert_eq!(m.removed, vec!["b"]);
    assert!(m.added.is_empty());
    // The last head row deleted, the next one pulled up: removed, not kept.
    let m = merge_head(
        &old,
        3,
        vec![row("c", "-3"), row("b", "-2"), row("z", "-9")],
    );
    assert_eq!(ids(&m.rows), vec!["c", "b", "z"]);
    assert_eq!(m.removed, vec!["a"]);
}

#[test]
fn an_unchanged_head_is_a_noop() {
    let old = vec![row("b", "-2"), row("a", "-1"), row("z", "-9")];
    let m = merge_head(&old, 2, vec![row("b", "-2"), row("a", "-1")]);
    assert!(m.is_noop());
    assert_eq!(m.rows, old);
}

// ---- glow ----------------------------------------------------------------------------------------

fn changed(ids: &[&str], agent: bool, bulk: bool) -> Changed {
    serde_json::from_value(json!({
        "entities": ids.iter().map(|i| json!({"type": "transaction", "id": i})).collect::<Vec<_>>(),
        "request_ids": if agent { vec!["req-1"] } else { vec![] },
        "bulk": bulk,
    }))
    .unwrap()
}

fn merge(added: &[&str], changed: &[(&str, Previous)]) -> Merge {
    Merge {
        added: added.iter().map(|s| s.to_string()).collect(),
        changed: changed
            .iter()
            .map(|(i, p)| (i.to_string(), p.clone()))
            .collect(),
        ..Merge::default()
    }
}

#[test]
fn changed_rows_glow_with_previous_values_and_the_agent_tag() {
    let now = Instant::now();
    let mut g = Glows::default();
    g.notice(&changed(&["a", "n"], true, false), now);
    let prev = Previous {
        amount: Amount::parse("-1.00"),
        ..Previous::default()
    };
    let lit = g.merged(&merge(&["new"], &[("a", prev.clone())]), &|_| true, now);
    // Changed, added, and named-but-unchanged rows glow.
    assert_eq!(lit, vec!["a", "new", "n"]);
    let (a, strength) = g.get("a", now).unwrap();
    assert_eq!(a.previous, prev);
    assert!(a.by_agent);
    assert!((strength - 1.0).abs() < 1e-6);
    assert!(!g.get("new", now).unwrap().0.by_agent);
    assert!(g.get("n", now).unwrap().0.by_agent);
    // It fades and ends after the glow time.
    let (_, half) = g.get("a", now + glow::GLOW / 2).unwrap();
    assert!(half > 0.4 && half < 0.6);
    assert!(g.get("a", now + glow::GLOW).is_none());
    assert!(!g.prune(now + glow::GLOW));
}

#[test]
fn a_bulk_write_refreshes_without_glowing() {
    let now = Instant::now();
    let mut g = Glows::default();
    g.notice(&changed(&[], false, true), now);
    let lit = g.merged(&merge(&["x"], &[]), &|_| true, now);
    assert!(lit.is_empty());
    assert!(g.get("x", now).is_none());
}

#[test]
fn a_notice_without_an_update_glows_its_rows_after_a_second() {
    let now = Instant::now();
    let mut g = Glows::default();
    g.notice(&changed(&["a", "absent"], false, false), now);
    assert!(g.settle(&|id| id == "a", now).is_empty(), "too early");
    let lit = g.settle(&|id| id == "a", now + glow::NOTICE_WAIT);
    assert_eq!(lit, vec!["a"]);
    // The row the view does not hold waits for the update that may still bring it, until the
    // notice is too old to belong to one.
    assert!(g.has_pending_notices());
    assert!(
        g.settle(&|id| id == "a", now + Duration::from_secs(6))
            .is_empty()
    );
    assert!(!g.has_pending_notices());
}

#[test]
fn a_late_update_still_glows_with_the_agents_name() {
    // The agent's write is announced at once; the update with its new row comes more than a
    // second later (a busy server): the notice's settle must not drop the agent's name (#55).
    let now = Instant::now();
    let mut g = Glows::default();
    g.notice(&changed(&["new"], true, false), now);
    let at = now + glow::NOTICE_WAIT;
    assert!(g.settle(&|id| id != "new", at).is_empty());
    let late = now + Duration::from_millis(2500);
    let lit = g.merged(&merge(&["new"], &[]), &|_| true, late);
    assert_eq!(lit, vec!["new"]);
    assert!(
        g.get("new", late).unwrap().0.by_agent,
        "the agent's name stays with the late row"
    );
    assert!(!g.has_pending_notices());
}

#[test]
fn a_notice_waits_for_the_page_that_holds_its_row() {
    // The register subscribes to several pages: another page's answer may come first.
    let now = Instant::now();
    let mut g = Glows::default();
    g.notice(&changed(&["new"], true, false), now);
    let lit = g.merged(&merge(&[], &[]), &|id| id != "new", now);
    assert!(lit.is_empty());
    assert!(
        g.has_pending_notices(),
        "the notice still waits for its row"
    );
    let lit = g.merged(&merge(&["new"], &[]), &|_| true, now);
    assert_eq!(lit, vec!["new"]);
    assert!(
        g.get("new", now).unwrap().0.by_agent,
        "the agent's name stays with it"
    );
    assert!(!g.has_pending_notices());
}

#[test]
fn updates_without_a_notice_still_glow() {
    // Polling (no socket) has no row notices: the comparison alone lights the rows.
    let now = Instant::now();
    let mut g = Glows::default();
    let lit = g.merged(&merge(&["x"], &[]), &|_| true, now);
    assert_eq!(lit, vec!["x"]);
}

// ---- token timing --------------------------------------------------------------------------------

#[test]
fn tokens_refresh_a_minute_before_they_end() {
    assert_eq!(refresh_delay(Some(3600)), Some(Duration::from_secs(3540)));
    assert_eq!(refresh_delay(Some(100)), Some(Duration::from_secs(50)));
    assert_eq!(refresh_delay(None), None);
}

// ---- status line ---------------------------------------------------------------------------------

#[test]
fn the_status_line_says_what_live_updates_are_doing() {
    use purser_desktop::live::driver::State;
    use purser_desktop::live::{Status, words};
    assert_eq!(words(&Status::Off), "Live updates: off");
    assert_eq!(words(&Status::Live(State::Open)), "Live updates: on");
    assert_eq!(
        words(&Status::Live(State::Reconnecting("closed (1012)".into()))),
        "Live updates: reconnecting"
    );
    // DESIGN.md §4: the fallback says live updates are unavailable.
    assert_eq!(
        words(&Status::Live(State::Unavailable("proxy".into()))),
        "Live updates unavailable, refreshing every 30 seconds"
    );
}
