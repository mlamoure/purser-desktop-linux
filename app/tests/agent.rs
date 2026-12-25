//! The agent integration (issue #8): its words, the Markdown subset, row highlights and the
//! server shapes without a display; then the question and change flows, the queue while the
//! agent is away, follow-ups, pins and reference chips in-process, against the fake server's
//! scripted agent (synthetic data only).

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use gpui_component::Root;
use purser_desktop::agent::api::{
    AgentInfo, AgentState, ApiAnchor, Changes, Mode, Status, Summary, Thread,
};
use purser_desktop::agent::fake::FakeServer;
use purser_desktop::agent::markdown::{self, Block};
use purser_desktop::agent::store::AgentStore;
use purser_desktop::agent::{time, words};
use purser_desktop::commands;
use purser_desktop::config::Config;
use purser_desktop::nav::Route;
use purser_desktop::reads;
use purser_desktop::shell::agent_cards::PopoverKind;
use purser_desktop::shell::{self, Shell};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

// ---- without a display ------------------------------------------------------------------------------

fn summary(state: AgentState, queued: u32, claimed: u32, unseen: u32) -> Summary {
    Summary {
        queued,
        claimed,
        answered_unseen: unseen,
        agent: AgentInfo {
            state,
            name: "Ledger".into(),
            icon_url: None,
            last_heard_at: Some(time::format(time::now() - 600)),
            token_name: Some("Home agent".into()),
        },
    }
}

#[test]
fn the_agent_group_says_every_state() {
    assert_eq!(
        words::agent_label(&summary(AgentState::Never, 0, 0, 0)),
        "Connect your AI agent"
    );
    assert_eq!(
        words::agent_label(&summary(AgentState::Connected, 0, 0, 0)),
        "Ledger connected"
    );
    assert_eq!(
        words::agent_label(&summary(AgentState::Connected, 0, 1, 2)),
        "Ledger working, 2 new answers"
    );
    assert_eq!(
        words::agent_label(&summary(AgentState::Disconnected, 3, 0, 1)),
        "Ledger 1 new answer"
    );
    assert_eq!(
        words::agent_label(&summary(AgentState::Disconnected, 3, 0, 0)),
        "Ledger not connected"
    );
    assert_eq!(words::agent_name("  "), "Agent");
    assert_eq!(words::queue_chip(2), "2 queued");
    let (h, n) = words::queue_popover(1, "Ledger", 1);
    assert_eq!(h, "1 waiting for Ledger");
    assert!(n.ends_with("expire after 1 day."));
    let s = summary(AgentState::Disconnected, 0, 0, 0);
    let (heading, body) = words::disconnected_card(&s.agent, 7, time::now());
    assert_eq!(heading, "Ledger isn’t connected right now.");
    assert!(body.starts_with("Last heard from 10 minutes ago, with the token Home agent."));
    assert!(body.ends_with("Unanswered items expire after 7 days."));
    let (socket, instructions) = words::connect_instructions("https://purser.example.com:8443");
    assert_eq!(socket, "wss://purser.example.com:8443/agent-ui/socket");
    assert!(instructions.contains(&socket));
    assert_eq!(
        words::answer_footer("Ledger", "just now", Some(0)),
        "Ledger · just now · made no changes"
    );
    assert_eq!(
        words::answer_footer("Ledger", "just now", Some(1)),
        "Ledger · just now · changed 1 row"
    );
}

#[test]
fn answers_render_the_markdown_subset_and_nothing_else() {
    let blocks = markdown::parse(
        "About **Northwind** and *November*:\n\n- one `code`\n- two [link](https://example.com)\n\n1. first\n2. second\n\n```\nraw <b>html</b>\n```\n<script>x</script>",
    );
    assert_eq!(blocks.len(), 5);
    match &blocks[0] {
        Block::Paragraph(spans) => {
            assert!(spans.iter().any(|s| s.strong && s.text == "Northwind"));
            assert!(spans.iter().any(|s| s.em && s.text == "November"));
        }
        b => panic!("{b:?}"),
    }
    match &blocks[1] {
        Block::List {
            ordered: false,
            items,
        } => {
            assert!(items[0].iter().any(|s| s.code && s.text == "code"));
            // A link keeps its words, never its address.
            assert_eq!(markdown::plain(&items[1]), "two link");
        }
        b => panic!("{b:?}"),
    }
    assert!(matches!(&blocks[2], Block::List { ordered: true, items } if items.len() == 2));
    assert_eq!(blocks[3], Block::Code("raw <b>html</b>".into()));
    // HTML is text, never markup.
    assert_eq!(blocks[4].plain(), "<script>x</script>");
    let plain = markdown::plain_text(&markdown::parse(
        "You spent $412.38. Nothing looks unusual.",
    ));
    assert_eq!(plain, "You spent $412.38. Nothing looks unusual.");
}

#[test]
fn timestamps_round_trip_and_read_as_relative_words() {
    let t = time::parse("2026-12-13T21:05:07.123456+00:00").unwrap();
    assert_eq!(time::format(t), "2026-12-13T21:05:07+00:00");
    assert_eq!(time::parse("2026-12-13T16:05:07-05:00"), Some(t));
    assert_eq!(time::parse("2026-12-13T21:05:07Z"), Some(t));
    assert_eq!(time::parse("nonsense"), None);
    assert_eq!(
        time::relative("2026-12-13T21:05:07Z", t + 10).unwrap(),
        "just now"
    );
    assert_eq!(
        time::relative("2026-12-13T21:05:07Z", t + 180).unwrap(),
        "3 minutes ago"
    );
    assert_eq!(
        time::relative("2026-12-13T21:05:07Z", t + 2 * 3600).unwrap(),
        "2 hours ago"
    );
    assert_eq!(
        time::relative("2026-12-13T21:05:07Z", t + 30 * 3600).unwrap(),
        "yesterday"
    );
    assert_eq!(
        time::relative("2026-12-13T21:05:07Z", t + 40 * 86_400).unwrap(),
        "Dec 13, 2026"
    );
}

#[test]
fn server_bodies_decode() {
    // Shapes as the server's openapi.json documents them (RequestOut, PanelChangesOut).
    let thread: Thread = serde_json::from_value(serde_json::json!({
        "id": "6f1c0d3e-0000-4000-8000-000000000001", "mode": "change", "status": "answered",
        "kinds": ["transaction"], "created_at": "2026-12-13T10:00:00+00:00",
        "queued_at": "2026-12-13T10:00:00+00:00", "text_preview": "Rename it", "follow_up": false,
        "anchors": [{"kind": "transaction", "transaction_id": "6f1c0d3e-0000-4000-8000-0000000000aa",
                     "account_id": null, "label": "Transaction · Contoso", "filters": null}],
        "view": {"route": "/accounts/x", "filters": null}, "asker_name": "Synthetic Person",
        "prompt": null, "prompt_version": "abc", "claim_id": null, "claimed_by": null,
        "claimed_at": null, "lease_until": null, "answered_at": "2026-12-13T10:01:00+00:00",
        "outcome": "answered", "seen_at": null,
        "entries": [
          {"id": "e1", "seq": 1, "at": "2026-12-13T10:00:00+00:00", "kind": "question",
           "author_name": "Synthetic Person", "text": "Rename it", "refs": [],
           "suggested_change": null, "mode": "change", "outcome": null},
          {"id": "e2", "seq": 2, "at": "2026-12-13T10:01:00+00:00", "kind": "answer",
           "author_name": null, "text": "Done.", "refs": [{"kind": "transaction", "id": "t", "label": "Contoso"}],
           "suggested_change": null, "mode": "change", "outcome": "answered"}
        ]
    }))
    .unwrap();
    assert_eq!(thread.answer_to_see().map(|e| e.id.as_str()), Some("e2"));
    assert_eq!(thread.follow_up_mode(), Mode::Change);
    assert!(
        matches!(&thread.anchors[0], ApiAnchor::Transaction { label: Some(l), .. } if l == "Transaction · Contoso")
    );
    let changes: Changes = serde_json::from_value(serde_json::json!({
        "reported": [], "record": [{"audit_id": "a", "seq": 3, "at": "2026-12-13T10:00:30+00:00",
            "entity_type": "transaction", "entity_id": "t", "action": "transaction.update",
            "before": {"payee": "Contoso"}, "after": {"payee": "Contoso Coffee"}, "undo": null}],
        "unreported": [{"kind": "transaction", "id": "t"}], "overlap": false,
        "answer_record_counts": {"e2": 1}, "active_record_count": 0
    }))
    .unwrap();
    assert_eq!(
        changes.count_for_answer("e2"),
        1,
        "Purser's record counts when nothing was reported"
    );
    assert!(changes.is_unreported("transaction", "t"));
    assert_eq!(
        changes.entities(),
        vec![("transaction".to_string(), "t".to_string())]
    );
    // A new request serializes without nulls the server would refuse (additionalProperties).
    let anchor = ApiAnchor::Page {
        route: "/".into(),
        title: "Overview".into(),
        filters: None,
        label: None,
    };
    assert_eq!(
        serde_json::to_value(&anchor).unwrap(),
        serde_json::json!({"kind": "page", "route": "/", "title": "Overview"})
    );
}

#[test]
fn the_fake_server_keeps_the_lifecycle() {
    use purser_desktop::agent::backend::Backend;
    let fake = FakeServer::new();
    let block =
        |f: purser_desktop::agent::backend::Fut<serde_json::Value>| futures::executor::block_on(f);
    let create = |text: &str| {
        block(fake.post(
            "/agent-requests",
            Some(serde_json::json!({"mode": "question", "text": text,
                "anchors": [{"kind": "page", "route": "/", "title": "Overview"}]})),
        ))
    };
    assert!(create("").is_err(), "empty text is refused");
    let t: Thread = serde_json::from_value(create("What changed?").unwrap()).unwrap();
    assert_eq!(t.status, Status::Queued);
    // A reply during the claim returns the request to the queue after the answer.
    let id = fake.claim_next().unwrap();
    block(fake.post(
        &format!("/agent-requests/{id}/reply"),
        Some(serde_json::json!({"text": "And October?"})),
    ))
    .unwrap();
    fake.answer(
        &id,
        "First answer",
        vec![],
        vec![],
        None,
        purser_desktop::agent::api::Outcome::Answered,
    )
    .unwrap();
    assert_eq!(fake.status(&id), Some(Status::Queued));
    assert_eq!(fake.run_scripted_agent(), 1);
    assert_eq!(fake.status(&id), Some(Status::Answered));
    // Clear and resend.
    let t2: Thread = serde_json::from_value(create("Second").unwrap()).unwrap();
    let cleared = block(fake.post("/agent-requests/clear", None)).unwrap();
    assert_eq!(cleared["cleared"], 1);
    let again: Thread = serde_json::from_value(
        block(fake.post(&format!("/agent-requests/{}/resend", t2.id), None)).unwrap(),
    )
    .unwrap();
    assert_eq!(again.status, Status::Queued);
    assert_ne!(again.id, t2.id);
}

// ---- in-process flows ------------------------------------------------------------------------------

struct App<'a> {
    shell: Entity<Shell>,
    store: Entity<AgentStore>,
    fake: FakeServer,
    cx: &'a mut VisualTestContext,
    report: PathBuf,
}

fn open(cx: &mut TestAppContext, connected: bool) -> App<'_> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let report = std::env::temp_dir().join(format!(
        "purser-agent-test-{}-{}.jsonl",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_file(&report);
    cx.update(|cx| {
        gpui_component::init(cx);
        let bindings = commands::key_bindings(cx);
        cx.bind_keys(bindings);
    });
    let slot: Rc<RefCell<Option<Entity<Shell>>>> = Rc::default();
    let config = Config {
        synthetic: true,
        synthetic_rows: 40,
        report: Some(report.clone()),
        watch_desktop: false,
        ..Config::default()
    };
    let s = slot.clone();
    let (_root, vcx) = cx.add_window_view(move |window, cx| {
        let view = shell::build(config, window, cx);
        *s.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    vcx.run_until_parked();
    let shell = slot.borrow().clone().expect("shell built");
    let store = shell.read_with(vcx, |s, _| s.agent_store().clone());
    let fake = vcx.update(|_, cx| store.read(cx).fake().cloned().expect("synthetic server"));
    fake.set_name("Ledger");
    let mut app = App {
        shell,
        store,
        fake,
        cx: vcx,
        report,
    };
    if connected {
        app.fake.connect();
    }
    app.refresh();
    app
}

impl App<'_> {
    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }

    fn type_text(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.cx.run_until_parked();
    }

    fn click(&mut self, selector: &'static str) {
        let b = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("nothing drawn as {selector:?}"));
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.cx.run_until_parked();
    }

    fn drawn(&mut self, selector: &'static str) -> bool {
        self.cx.debug_bounds(selector).is_some()
    }

    /// The polling fallback's next round (30 seconds later).
    fn poll(&mut self) {
        self.cx.executor().advance_clock(reads::POLL_EVERY);
        self.cx.run_until_parked();
    }

    fn refresh(&mut self) {
        let store = self.store.clone();
        self.cx
            .update(|_, cx| store.update(cx, |s, cx| s.refresh_all(cx)));
        self.cx.run_until_parked();
    }

    fn read<T>(&mut self, f: impl FnOnce(&AgentStore) -> T) -> T {
        let store = self.store.clone();
        self.cx.update(|_, cx| f(store.read(cx)))
    }

    fn popover(&mut self) -> Option<PopoverKind> {
        let shell = self.shell.clone();
        self.cx.update(|_, cx| shell.read(cx).agent_popover(cx))
    }

    fn compose(&mut self) -> Option<(Mode, usize)> {
        let shell = self.shell.clone();
        self.cx
            .update(|_, cx| shell.read(cx).compose_state(cx).map(|(m, a)| (m, a.len())))
    }

    fn route(&mut self) -> Route {
        let shell = self.shell.clone();
        self.cx.update(|_, cx| shell.read(cx).route(cx))
    }

    fn go_to_account(&mut self) {
        self.keys("ctrl-k");
        self.type_text("everyday");
        self.keys("enter");
        assert!(matches!(self.route(), Route::Account { .. }));
    }

    fn events(&self, kind: &str) -> Vec<serde_json::Value> {
        std::fs::read_to_string(&self.report)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .filter(|e| e["event"] == kind)
            .map(|e| e["data"].clone())
            .collect()
    }
}

impl Drop for App<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.report);
    }
}

#[gpui::test]
fn before_any_agent_connected_the_tools_point_to_the_connect_steps(cx: &mut TestAppContext) {
    let mut app = open(cx, false);
    assert_eq!(app.read(|s| s.agent_state()), Some(AgentState::Never));
    // The key asks nothing: the connect steps open instead.
    app.keys("j a");
    assert_eq!(app.compose(), None);
    assert_eq!(app.popover(), Some(PopoverKind::Connect));
    assert!(app.drawn("connect-copy"));
    app.click("connect-tabs-1");
    assert!(!app.drawn("connect-copy"));
    app.keys("escape");
    assert_eq!(app.popover(), None);
    // The agent button opens them too; once an agent calls in, the steps say so.
    app.click("agent-button");
    assert_eq!(app.popover(), Some(PopoverKind::Connect));
    app.fake.connect();
    app.poll();
    assert_eq!(app.read(|s| s.agent_state()), Some(AgentState::Connected));
    // An administrator's steps end in Not now (the web's); Esc closes them.
    assert!(app.drawn("connect-not-now"));
    app.keys("escape");
    assert_eq!(app.popover(), None);
}

#[gpui::test]
fn a_question_is_answered_in_the_panel(cx: &mut TestAppContext) {
    let mut app = open(cx, true);
    app.go_to_account();
    app.keys("j j a");
    assert_eq!(app.compose(), Some((Mode::Question, 1)));
    app.type_text("Is this usual?");
    app.keys("ctrl-enter");
    assert_eq!(app.compose(), None, "sent: the popover closes");
    let sent = app.events("agent_request_sent");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["status"], "queued");
    let id = sent[0]["id"].as_str().unwrap().to_string();
    // The panel shows the new thread at once.
    assert_eq!(app.read(|s| s.open.clone()), Some(id.clone()));
    assert_eq!(
        app.read(|s| s.thread.as_ref().map(|t| t.status)),
        Some(Status::Queued)
    );
    // The agent answers; the next poll brings the answer, and opening it marks it seen.
    assert_eq!(app.fake.run_scripted_agent(), 1);
    app.poll();
    let thread = app.read(|s| s.thread.clone()).unwrap();
    assert_eq!(thread.status, Status::Answered);
    let answer = thread.latest_answer().unwrap().text.clone().unwrap();
    assert!(answer.contains("Nothing looks unusual"));
    assert!(
        app.fake
            .calls()
            .iter()
            .any(|c| c == &format!("POST /agent-requests/{id}/seen"))
    );
    app.poll();
    assert_eq!(
        app.read(|s| s.summary.as_ref().map(|s| s.answered_unseen)),
        Some(0)
    );
    assert!(
        app.drawn("agent-suggested"),
        "the suggested change is offered"
    );
    // The reference chip focuses its row on this page.
    app.keys("k k");
    let tx = match &thread.anchors[0] {
        ApiAnchor::Transaction { transaction_id, .. } => transaction_id.clone(),
        a => panic!("{a:?}"),
    };
    let chip = thread.latest_answer().unwrap().refs[0].id.clone();
    assert_eq!(chip, tx);
    app.cx
        .update(|window, cx| shell::reveal("transaction", &tx, window, cx));
    app.cx.run_until_parked();
    let revealed = app.events("row_revealed");
    assert_eq!(revealed.last().unwrap()["id"], tx.as_str());
    assert_eq!(revealed.last().unwrap()["row"], 2);
    // The suggested change opens the popover in change mode with its words.
    app.click("agent-suggested");
    assert_eq!(app.compose(), Some((Mode::Change, 1)));
    app.keys("escape");
    // Back to the thread list: the thread is there.
    app.click("agent-back");
    assert_eq!(app.read(|s| s.open.clone()), None);
    assert_eq!(app.read(|s| s.threads.len()), 1);
    app.click("agent-thread-0");
    assert_eq!(app.read(|s| s.open.clone()), Some(id));
}

#[gpui::test]
fn a_change_request_works_lights_up_its_rows_and_reports_done(cx: &mut TestAppContext) {
    let mut app = open(cx, true);
    app.go_to_account();
    // Shift+j adds rows to the selection; c asks about all of them.
    app.keys("j shift-j shift-j c");
    assert_eq!(app.compose(), Some((Mode::Change, 3)));
    app.type_text("Mark these reviewed");
    app.click("ask-send");
    assert_eq!(app.compose(), None);
    let id = app.events("agent_request_sent")[0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    // Claimed: the working strip shows.
    app.fake.claim_next().unwrap();
    app.poll();
    let working = app.read(|s| s.working());
    assert_eq!(working.len(), 1);
    assert_eq!(working[0].first_line, "Mark these reviewed");
    assert!(app.drawn("working-show"));
    // The agent answers (it renamed the first row's payee): Request done, the row glows with
    // the agent's name and the old payee struck through, and the row carries a pin.
    assert_eq!(app.fake.run_scripted_agent(), 0, "already claimed");
    let thread: Thread = app.read(|s| s.thread.clone()).unwrap();
    let tx = thread.anchors[0].transaction_id().unwrap().to_string();
    let old = purser_desktop::data::synthetic_by_id(&tx).unwrap().payee;
    app.fake
        .change_payee(&tx, &format!("{old} (reviewed)"))
        .unwrap();
    app.fake
        .answer(
            &id,
            "Renamed it.",
            vec![],
            vec![("transaction".into(), tx.clone(), "Renamed".into())],
            None,
            purser_desktop::agent::api::Outcome::Answered,
        )
        .unwrap();
    app.poll();
    app.cx.run_until_parked();
    let done = app.read(|s| s.completions());
    assert_eq!(done.len(), 1);
    assert_eq!(done[0].count, 1);
    assert!(app.read(|s| s.working().is_empty()));
    let announced = app.events("agent_request_done");
    assert_eq!(announced.len(), 1, "announced once");
    assert_eq!(announced[0]["changed"], 1);
    let glow = app.events("row_glow");
    assert_eq!(glow.last().unwrap()["id"], tx.as_str());
    assert_eq!(glow.last().unwrap()["agent"], "Ledger");
    assert_eq!(glow.last().unwrap()["previous"]["payee"], old.as_str());
    assert_eq!(app.read(|s| s.pins.get(&tx).cloned()), Some(id.clone()));
    // Show what changed from the card opens the thread with the record shown.
    app.click("done-what-changed");
    assert_eq!(app.read(|s| s.open.clone()), Some(id));
    assert!(app.drawn("agent-what-changed"));
    // Dismissing the card ends following the request.
    app.click("done-dismiss");
    assert!(app.read(|s| s.completions().is_empty()));
}

#[gpui::test]
fn asking_while_the_agent_is_away_waits_in_the_queue(cx: &mut TestAppContext) {
    let mut app = open(cx, true);
    app.fake.disconnect();
    app.poll();
    assert_eq!(
        app.read(|s| s.agent_state()),
        Some(AgentState::Disconnected)
    );
    // The popover warns, and sending still works: the request waits.
    app.keys("p");
    assert_eq!(app.compose(), Some((Mode::Question, 1)));
    assert!(app.drawn("ask-send"));
    app.type_text("What is due this week?");
    app.keys("ctrl-enter");
    app.keys("p");
    app.type_text("And next week?");
    app.keys("ctrl-enter");
    assert_eq!(app.read(|s| s.queued()), 2);
    assert!(app.drawn("agent-queue"));
    // The queue popover: a count, never a list; Clear queue asks first.
    app.click("agent-queue");
    assert_eq!(app.popover(), Some(PopoverKind::Queue));
    app.click("queue-clear");
    app.click("queue-clear-confirm");
    assert_eq!(app.popover(), None);
    assert_eq!(app.events("agent_queue_cleared")[0]["cleared"], 2);
    assert_eq!(app.read(|s| s.queued()), 0);
    // The open thread says it was cleared, and Resend queues it again.
    app.cx.run_until_parked();
    assert_eq!(
        app.read(|s| s.thread.as_ref().map(|t| t.status)),
        Some(Status::Cleared)
    );
    app.click("agent-resend");
    assert_eq!(app.read(|s| s.queued()), 1);
    assert_eq!(app.events("agent_resent").len(), 1);
    // The agent comes back and answers what waited.
    app.fake.connect();
    assert_eq!(app.fake.run_scripted_agent(), 1);
    app.poll();
    assert_eq!(app.read(|s| s.queued()), 0);
}

#[gpui::test]
fn a_follow_up_goes_back_to_the_agent(cx: &mut TestAppContext) {
    let mut app = open(cx, true);
    app.keys("j a");
    app.type_text("Summarise this");
    app.keys("ctrl-enter");
    app.fake.run_scripted_agent();
    app.poll();
    assert_eq!(
        app.read(|s| s.thread.as_ref().map(|t| t.status)),
        Some(Status::Answered)
    );
    // The follow-up box: type, Ctrl+Enter.
    app.click("agent-follow-send"); // nothing typed: nothing sent
    assert!(app.events("agent_reply_sent").is_empty());
    app.click("follow-mode-1");
    // "Ask a follow-up" (the Request done card's path) puts the focus in the follow-up box.
    app.cx.update(|window, cx| {
        purser_desktop::shell::agent_panel::show_thread(app_open_thread(cx), true, window, cx)
    });
    app.cx.run_until_parked();
    app.type_text("Now fix it");
    app.keys("ctrl-enter");
    let replies = app.events("agent_reply_sent");
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0]["mode"], "change");
    assert_eq!(
        app.read(|s| s.thread.as_ref().map(|t| t.status)),
        Some(Status::Queued)
    );
    app.fake.run_scripted_agent();
    app.poll();
    assert_eq!(
        app.read(|s| s.thread.as_ref().map(|t| t.status)),
        Some(Status::Answered)
    );
}

fn app_open_thread(cx: &mut gpui::App) -> Option<String> {
    purser_desktop::agent::store::global(cx).and_then(|s| s.read(cx).open.clone())
}

#[test]
fn a_changed_row_is_read_again_relative_to_its_account() {
    use purser_desktop::data::{row_from_detail, synthetic_row};
    let before = synthetic_row(0, 10);
    let detail = serde_json::json!({
        "id": before.id, "date": "2026-12-12", "payee": "Contoso Coffee (reviewed)",
        "amount": null, "status": "posted",
        "postings": [
            {"account_id": "acct-1", "amount": "-4.25"},
            {"account_id": "category-dining", "amount": "4.25"}
        ]
    });
    let row = row_from_detail(&detail, Some("acct-1"), &before).unwrap();
    assert_eq!(row.payee, "Contoso Coffee (reviewed)");
    assert_eq!(row.amount.display(), "-$4.25");
    assert_eq!(row.id, before.id);
    // No posting on this account: the amount stays as the register had it.
    let row = row_from_detail(&detail, Some("acct-2"), &before).unwrap();
    assert_eq!(row.amount, before.amount);
}

#[test]
fn an_agents_change_glows_even_while_a_bulk_notice_is_pending() {
    use purser_desktop::live::glow::{Glows, Previous};
    use purser_desktop::live::protocol::Changed;
    let mut g = Glows::default();
    let now = std::time::Instant::now();
    // The person's own write just sent a bulk notice (it holds back an update's glows).
    g.notice(
        &Changed {
            bulk: true,
            ..Default::default()
        },
        now,
    );
    let old = Previous {
        payee: Some("Contoso".into()),
        ..Default::default()
    };
    g.agent_changed("t1", old.clone(), now);
    let (glow, _) = g.get("t1", now).expect("glows");
    assert!(glow.by_agent);
    assert_eq!(glow.previous, old);
    // Read again with nothing left to compare: the old values stay.
    g.agent_changed("t1", Previous::default(), now);
    assert_eq!(g.get("t1", now).unwrap().0.previous, old);
}

#[test]
fn the_same_amount_written_differently_is_no_change() {
    use purser_desktop::data::{Row, row_from_detail};
    use purser_desktop::money::Amount;
    let before = Row {
        id: "t".into(),
        date: "2026-12-13".into(),
        payee: "Contoso".into(),
        amount: Amount::parse("-259.8700").unwrap(),
        cleared: purser_desktop::data::Cleared::NotCleared,
    };
    let detail = serde_json::json!({"date": "2026-12-13", "payee": "Contoso (reviewed)", "status": "expected",
        "postings": [{"account_id": "a", "amount": "-259.8700"}, {"account_id": "c", "amount": "259.8700"}]});
    let row = row_from_detail(&detail, Some("a"), &before).unwrap();
    assert_eq!(row.amount, before.amount, "only the payee changed");
    assert_eq!(row.payee, "Contoso (reviewed)");
}

#[test]
fn reference_chips_open_what_the_app_has_and_the_seams_build_server_anchors() {
    use purser_desktop::shell::agent_view::reachable;
    for kind in [
        "transaction",
        "account",
        "schedule",
        "budget",
        "rule",
        "category",
        "holding",
    ] {
        assert!(reachable(kind), "{kind}");
    }
    for kind in ["unknown", ""] {
        assert!(!reachable(kind), "{kind}");
    }
    // A scheduled item (Bills & income's seam) and an occurrence of it.
    let a = purser_desktop::pages::bills::agent_anchor(
        "0c9a77e2-1f6b-4a0d-8e31-55aa66bb77cc",
        Some("2026-12-18"),
        "Scheduled item · Example Utility · Dec 18, 2026".into(),
    );
    assert_eq!(
        serde_json::to_value(&a.api).unwrap(),
        serde_json::json!({
            "kind": "schedule_item",
            "schedule_id": "0c9a77e2-1f6b-4a0d-8e31-55aa66bb77cc",
            "occurrence_date": "2026-12-18",
            "label": "Scheduled item · Example Utility · Dec 18, 2026",
        })
    );
    // The page with Bills & income's edit link names the web's route and filter.
    let p =
        purser_desktop::shell::agent_panel::Anchor::page(&Route::EditSchedule { id: "s1".into() });
    let v = serde_json::to_value(&p.api).unwrap();
    assert_eq!(v["route"], "/schedules");
    assert_eq!(v["filters"]["edit"], "s1");
}

#[test]
fn selection_and_audit_context_use_the_web_routes() {
    use purser_desktop::{nav::Route, shell::agent_panel::web_route};
    let (route, filters) = web_route(&Route::Selection {
        ids: vec!["one".into(), "two".into()],
        note: "Review".into(),
    });
    assert_eq!(route, "/selection");
    assert_eq!(filters.unwrap()["id"], serde_json::json!(["one", "two"]));
    let (route, filters) = web_route(&Route::Settings {
        section: "audit/request-7".into(),
    });
    assert_eq!(route, "/settings/audit");
    assert_eq!(filters.unwrap()["request_id"], "request-7");
}

#[test]
fn questions_follow_the_pick_and_mode_without_losing_web_thread_context() {
    use purser_desktop::agent::api::StartingQuestions;
    use serde_json::json;
    let questions: StartingQuestions = serde_json::from_value(json!({
        "chart": {"question":["Compare periods"], "change":["Generic chart change"]},
        "chart.investment_performance": {"question":["Performance"]},
        "allocation.unclassified": {"change":["Classify"]},
        "lot.not_in_a_lot": {"question":["Missing lot"]},
        "lot": {"question":["Lot"]},
        "sale.no_lot": {"question":["Sale"]},
        "tax_summary.losses": {"question":["Losses"]},
        "many": {"question":["Compare picks"]}
    }))
    .unwrap();
    let mut picks = Vec::new();
    for (body, expected) in [
        (
            json!({"kind":"chart","chart":"investment_performance","range":"1y","symbol":"ABC","benchmark":["DEF","GHI"],"mode":"growth"}),
            "Performance",
        ),
        (
            json!({"kind":"chart","chart":"forecast","range":"1m"}),
            "Compare periods",
        ),
        (
            json!({"kind":"lot","symbol":"ABC","account_id":"acct","lot_id":null}),
            "Missing lot",
        ),
        (
            json!({"kind":"lot","symbol":"ABC","account_id":"acct","lot_id":"lot-1"}),
            "Lot",
        ),
        (json!({"kind":"sale","event_id":"evt"}), "Sale"),
        (
            json!({"kind":"tax_summary","year":2025,"part":"losses"}),
            "Losses",
        ),
    ] {
        let pick: ApiAnchor = serde_json::from_value(body.clone()).unwrap();
        assert_eq!(serde_json::to_value(&pick).unwrap(), body);
        assert_eq!(
            questions.suggestions(Mode::Question, std::iter::once(&pick)),
            &[expected]
        );
        picks.push(pick);
    }
    assert!(
        questions
            .suggestions(Mode::Change, picks[..1].iter())
            .is_empty()
    );
    assert!(
        questions
            .suggestions(Mode::Question, std::iter::empty())
            .is_empty()
    );
    assert_eq!(
        questions.suggestions(Mode::Question, picks.iter()),
        &["Compare picks"]
    );
    let allocation: ApiAnchor =
        serde_json::from_value(json!({"kind":"allocation","view":"unclassified"})).unwrap();
    assert_eq!(
        questions.suggestions(Mode::Change, std::iter::once(&allocation)),
        &["Classify"]
    );
    assert!(questions.suggestions(Mode::Change, picks.iter()).is_empty());
}

#[gpui::test]
fn starting_questions_are_cached_editable_drafts(cx: &mut TestAppContext) {
    let mut app = open(cx, true);
    app.go_to_account();
    let reads = |fake: &FakeServer| {
        fake.calls()
            .iter()
            .filter(|s| s.as_str() == "GET /agent-requests/questions")
            .count()
    };
    assert_eq!(reads(&app.fake), 0);
    app.keys("j j a");
    assert!(app.drawn("ask-question-0"));
    app.keys("escape");
    app.keys("a");
    app.type_text("replace me");
    app.click("ask-mode-1");
    app.click("ask-question-0");
    assert_eq!(app.compose(), Some((Mode::Change, 1)));
    assert!(app.events("agent_request_sent").is_empty());
    app.keys("end");
    app.type_text(" Please.");
    app.keys("ctrl-enter");
    let thread = app.read(|s| s.thread.clone()).unwrap();
    assert_eq!(thread.mode, Mode::Change);
    assert_eq!(
        thread.entries[0].text.as_deref(),
        Some("Update the category. Please.")
    );
    assert_eq!(reads(&app.fake), 1);
}

#[gpui::test]
fn an_unavailable_catalog_does_not_block_asking(cx: &mut TestAppContext) {
    let mut app = open(cx, true);
    app.go_to_account();
    app.fake.set_offline(true);
    app.keys("j j a");
    assert_eq!(app.compose(), Some((Mode::Question, 1)));
    assert!(!app.drawn("ask-question-0"));
    app.type_text("My question");
    app.fake.set_offline(false);
    app.keys("ctrl-enter");
    assert_eq!(
        app.read(|s| s.thread.as_ref().and_then(|t| t.entries[0].text.clone()))
            .as_deref(),
        Some("My question")
    );
}

/// R3: Ask keeps what was typed until it is sent (closing and opening it again on the same page
/// brings the words back), and "+ add another item" picks one more item for the same request.
#[gpui::test]
fn ask_keeps_its_words_and_adds_another_item(cx: &mut TestAppContext) {
    let mut app = open(cx, true);
    app.go_to_account();
    app.keys("j a");
    assert_eq!(app.compose(), Some((Mode::Question, 1)));
    app.type_text("Is this usual?");
    app.keys("escape");
    assert_eq!(app.compose(), None);
    app.keys("a");
    let shell = app.shell.clone();
    let text = |app: &mut App| {
        app.cx.update(|_, cx| {
            shell
                .read(cx)
                .ask_popover()
                .map(|p| p.read(cx).text(cx))
                .unwrap_or_default()
        })
    };
    assert_eq!(text(&mut app), "Is this usual?", "the words come back");
    // + add another item: back to pick mode; the next row joins, with the words kept.
    app.click("ask-add-item");
    assert_eq!(app.compose(), None);
    assert!(
        app.cx
            .update(|_, cx| purser_desktop::shell::agent_panel::picking(cx))
            .is_some(),
        "pick mode"
    );
    app.keys("j enter");
    assert_eq!(app.compose(), Some((Mode::Question, 2)));
    assert_eq!(text(&mut app), "Is this usual?");
    // Esc while adding goes back to the request as it was.
    app.click("ask-add-item");
    app.keys("escape");
    assert_eq!(app.compose(), Some((Mode::Question, 2)));
    // Sent: the words are spent.
    app.keys("ctrl-enter");
    assert_eq!(app.compose(), None);
    app.keys("a");
    assert_eq!(text(&mut app), "");
}

/// R1, R2: the chips of a thread go somewhere, and transaction references are told apart.
#[gpui::test]
fn thread_chips_open_their_items_and_say_which_row(cx: &mut TestAppContext) {
    let mut app = open(cx, true);
    app.go_to_account();
    app.keys("j j a");
    app.type_text("Is this usual?");
    app.keys("ctrl-enter");
    assert_eq!(app.fake.run_scripted_agent(), 1);
    app.poll();
    let thread = app.read(|s| s.thread.clone()).unwrap();
    let r = thread.latest_answer().unwrap().refs[0].clone();
    let words = app.read(|s| s.ref_words(&r));
    // "Payee · amount · date", from the row's own read.
    assert_eq!(words.matches(" · ").count(), 2, "{words}");
    assert!(words.contains(", 20"), "{words}");
    // The About chip of the question opens its row (here, on the same page).
    let about = format!("agent-about-{}-0", thread.entries[0].id);
    let about: &'static str = Box::leak(about.into_boxed_str());
    app.click(about);
    let opened = app.events("agent_anchor_opened");
    assert_eq!(opened.last().unwrap()["kind"], "transaction");
    let revealed = app.events("agent_reference");
    assert_eq!(revealed.last().unwrap()["kind"], "transaction");
}

#[test]
fn the_panel_names_pages_the_web_names() {
    use purser_desktop::shell::agent_panel::{route_from_web, web_route};
    for route in [
        Route::Overview,
        Route::NeedsAttention {
            type_key: Some("late_bills".into()),
        },
        Route::EditSchedule { id: "s1".into() },
        Route::Spending,
        Route::Budgets,
        Route::Settings {
            section: "agents".into(),
        },
        Route::Holding {
            account_id: "a1".into(),
            symbol: "BRK B".into(),
        },
    ] {
        let (path, filters) = web_route(&route);
        assert_eq!(
            route_from_web(&path, filters.as_ref()),
            Some(route.clone()),
            "{path}"
        );
    }
    assert_eq!(route_from_web("/nowhere", None), None);
}

/// The connect steps link to API tokens for an administrator, and Not now asks before it hides
/// the agent tools for everyone (the web's words).
#[gpui::test]
fn the_connect_steps_link_to_tokens_and_offer_not_now(cx: &mut TestAppContext) {
    let mut app = open(cx, false);
    app.click("agent-button");
    assert_eq!(app.popover(), Some(PopoverKind::Connect));
    // Not now asks first; Cancel keeps the tools.
    app.click("connect-not-now");
    assert!(app.drawn("connect-hide"));
    app.click("connect-hide-cancel");
    assert!(!app.drawn("connect-hide"));
    app.click("connect-not-now");
    app.click("connect-hide");
    assert_eq!(app.popover(), None, "hidden: the steps close");
    assert!(app.fake.calls().iter().any(|c| c == "PUT /config"));
    assert_eq!(app.events("agent_tools_hidden").len(), 1);
    // Create a token… goes to API tokens.
    app.click("agent-button");
    assert!(app.drawn("connect-create-token"));
    app.click("connect-create-token");
    assert_eq!(app.popover(), None);
    assert_eq!(
        app.route(),
        Route::Settings {
            section: "agents".into()
        }
    );
}

#[test]
fn a_sorted_list_tells_the_agent_its_order() {
    use purser_desktop::nav::Route;
    use purser_desktop::shell::agent_panel::{route_from_web, web_route};
    let here = Route::Transactions {
        query: "q=coffee&sort=payee&direction=asc".into(),
    };
    let (path, filters) = web_route(&here);
    let filters = filters.unwrap();
    assert_eq!(
        (&filters["q"], &filters["sort"], &filters["direction"]),
        (
            &serde_json::json!("coffee"),
            &serde_json::json!("payee"),
            &serde_json::json!("asc")
        )
    );
    // And a page the agent names opens in that order.
    let Some(Route::Transactions { query }) = route_from_web(&path, Some(&filters)) else {
        panic!("Transactions");
    };
    assert_eq!(
        purser_desktop::register::order::Order::parse(&query),
        purser_desktop::register::order::Order::parse("sort=payee&direction=asc")
    );
}
