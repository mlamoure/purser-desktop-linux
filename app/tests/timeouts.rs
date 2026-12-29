//! How long the app waits for the server (issue #173): a request whose answer stops coming fails
//! as a server that cannot be reached, and one that is slow but still coming is never cut. The
//! limits are the app's own, shortened.

mod common;

use purser_desktop::auth::{ConnectLink, Trust};
use purser_desktop::kit::notice::read_failure;
use purser_desktop::net::{NetError, NetResult, Server, Timeouts};
use serde_json::Value;
use std::time::{Duration, Instant};

const SILENT: Duration = Duration::from_millis(500);

async fn server() -> (common::Mock, Server) {
    let m = common::start().await;
    let link = ConnectLink {
        server: m.base.clone(),
        trust: Trust::PurserCa(m.ca.fingerprint()),
    };
    let timeouts = Timeouts {
        silent: SILENT,
        patient: Duration::from_secs(20),
        ..Timeouts::default()
    };
    let server = Server::with_timeouts(&link, None, timeouts).unwrap();
    (m, server)
}

#[test]
fn the_limits_the_app_ships_with() {
    let t = Timeouts::default();
    assert_eq!(
        [t.connect, t.lost, t.silent, t.patient].map(|d| d.as_secs()),
        [10, 30, 60, 900]
    );
}

fn unreachable<T: std::fmt::Debug>(what: &str, r: NetResult<T>) {
    let e = r.expect_err(what);
    assert!(matches!(e, NetError::Unreachable(_)), "{what}: {e:?}");
    assert_eq!(
        read_failure(&e),
        "Purser could not reach your server. Check the network connection and try again."
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_that_stops_coming_is_a_server_out_of_reach_for_every_kind_of_request() {
    let (_m, s) = server().await;
    let started = Instant::now();
    for path in ["/test/silent", "/test/half"] {
        unreachable(path, s.get_json::<Value>("t", path).await);
        unreachable(path, s.get_raw("t", path, &[]).await);
        let post = reqwest::Method::POST;
        unreachable(path, s.send_json("t", post.clone(), path, None).await);
        unreachable(path, s.send_json_status("t", post, path, None).await);
    }
    assert!(started.elapsed() < 8 * SILENT + Duration::from_secs(4));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_answer_that_keeps_coming_completes() {
    let (_m, s) = server().await;
    let started = Instant::now();
    let read: Vec<String> = s.get_json("t", "/test/pieces").await.unwrap();
    assert_eq!(read.len(), common::PIECES);
    let (status, bytes) = s.get_raw("t", "/test/pieces", &[]).await.unwrap();
    assert_eq!((status, bytes.first()), (200, Some(&b'[')));
    assert!(started.elapsed() > 4 * SILENT, "it was not slow");
}

#[tokio::test(flavor = "multi_thread")]
async fn work_the_server_does_in_silence_is_waited_for() {
    let (_m, s) = server().await;
    let post = reqwest::Method::POST;
    for path in [
        "/import/csv/preview",
        "/categorize/ask",
        "/connections/sync",
        "/connections/c1/sync",
        "/connections/c1/refetch",
        "/prices/fetch",
        "/plaid/links/l1/poll",
        "/webhooks/deliver",
    ] {
        let done = s.send_json("t", post.clone(), path, None).await;
        assert!(done.is_ok(), "{path}: {done:?}");
    }
    unreachable(
        "any other request",
        s.send_json("t", post, "/test/work", None).await,
    );
}
