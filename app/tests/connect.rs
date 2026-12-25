//! Connecting and the signed-in grant against an in-process HTTPS Purser stand-in
//! (`common`): the pinned CA, a wrong fingerprint, system trust, discovery checks, and the
//! token rules of issue #4's comments (one refresh at a time, 401 → refresh → retry once,
//! a revoked grant signs out, sign-out revokes).

mod common;

use purser_desktop::auth::{ConnectLink, Trust};
use purser_desktop::grant::{Credential, Grant};
use purser_desktop::net::{NetError, Server};
use purser_desktop::secrets::{MemoryStore, SecretStore};
use std::sync::Arc;

fn pinned(m: &common::Mock, fp: [u8; 32]) -> ConnectLink {
    ConnectLink {
        server: m.base.clone(),
        trust: Trust::PurserCa(fp),
    }
}

async fn signed_in(m: &common::Mock) -> (Arc<Grant>, Arc<MemoryStore>) {
    let server = Server::new(&pinned(m, m.ca.fingerprint())).unwrap();
    let meta = server.discover().await.unwrap();
    let tokens = server
        .exchange(
            &meta,
            "good-code",
            "verifier",
            "http://127.0.0.1:1/callback",
        )
        .await
        .unwrap();
    let store = MemoryStore::new();
    let (grant, _) = Grant::from_exchange(server, meta, store.clone(), tokens).await;
    (grant, store)
}

fn no_reuse(m: &common::Mock) {
    let s = m.state.lock().unwrap();
    assert!(!s.reuse_detected, "a spent refresh token was presented");
    let mut seen = s.refresh_seen.clone();
    seen.sort();
    seen.dedup();
    assert_eq!(
        seen.len(),
        s.refresh_seen.len(),
        "a refresh token was sent twice"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_pinned_ca_connects() {
    let m = common::start().await;
    let server = Server::new(&pinned(&m, m.ca.fingerprint())).unwrap();
    let meta = server.discover().await.unwrap();
    assert_eq!(
        meta.purser_version.as_deref(),
        Some(env!("CARGO_PKG_VERSION"))
    );
    assert!(meta.revocation_endpoint.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_fingerprint_is_refused_and_names_what_was_presented() {
    let m = common::start().await;
    let other = common::ca("Someone else").fingerprint();
    let err = Server::new(&pinned(&m, other))
        .unwrap()
        .discover()
        .await
        .unwrap_err();
    assert_eq!(
        err,
        NetError::IdentityChanged {
            pinned: other,
            presented: Some(m.ca.fingerprint()),
        }
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn system_trust_accepts_a_trusted_certificate() {
    let m = common::start().await;
    let link = ConnectLink {
        server: m.base.clone(),
        trust: Trust::System,
    };
    let server = Server::with_roots(&link, Some(m.ca.roots())).unwrap();
    server.discover().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn system_trust_refuses_a_certificate_it_does_not_trust() {
    // Purser's own CA reached by address, without the link's fingerprint.
    let m = common::start().await;
    let link = ConnectLink {
        server: m.base.clone(),
        trust: Trust::System,
    };
    let other = common::ca("Public CA");
    let err = Server::with_roots(&link, Some(other.roots()))
        .unwrap()
        .discover()
        .await
        .unwrap_err();
    assert!(matches!(err, NetError::Untrusted(_)), "{err:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn discovery_refuses_an_issuer_that_is_not_the_address() {
    let m = common::start().await;
    m.state.lock().unwrap().issuer = Some("https://elsewhere.example.com".into());
    let err = Server::new(&pinned(&m, m.ca.fingerprint()))
        .unwrap()
        .discover()
        .await
        .unwrap_err();
    assert!(err.to_string().contains("elsewhere.example.com"), "{err}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_401_refreshes_once_and_retries_with_the_new_token() {
    let m = common::start().await;
    let (grant, store) = signed_in(&m).await;
    let mut watch = grant.watch();
    let _: serde_json::Value = grant.get_json("/accounts").await.unwrap();
    assert_eq!(m.state.lock().unwrap().refresh_calls, 0);

    // The access token stops working (as it does the instant another refresh commits).
    m.state.lock().unwrap().access_valid.clear();
    let _: serde_json::Value = grant.get_json("/accounts").await.unwrap();
    assert_eq!(m.state.lock().unwrap().refresh_calls, 1);
    assert_eq!(grant.refresh_count(), 1);

    // The /live socket hears the new credential, generation 2.
    watch.changed().await.unwrap();
    assert!(matches!(
        &*watch.borrow(),
        Credential::Access { generation: 2, .. }
    ));
    // The rotated refresh token is what is stored.
    let current = m.state.lock().unwrap().refresh_current.clone();
    assert_eq!(store.get(m.base.as_str()).await.unwrap(), Some(current));
    no_reuse(&m);
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_requests_share_one_refresh() {
    let m = common::start().await;
    let (grant, _) = signed_in(&m).await;
    m.state.lock().unwrap().access_valid.clear();
    let reads = (0..12).map(|_| {
        let g = grant.clone();
        tokio::spawn(async move { g.get_json::<serde_json::Value>("/accounts").await })
    });
    for r in futures::future::join_all(reads).await {
        r.unwrap().unwrap();
    }
    assert_eq!(m.state.lock().unwrap().refresh_calls, 1);
    no_reuse(&m);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_resumes_from_the_stored_token_with_one_refresh() {
    let m = common::start().await;
    let (first, store) = signed_in(&m).await;
    drop(first);
    let refresh = store.get(m.base.as_str()).await.unwrap().unwrap();
    let server = Server::new(&pinned(&m, m.ca.fingerprint())).unwrap();
    let meta = server.discover().await.unwrap();
    let grant = Grant::resume(server, meta, store.clone(), refresh);
    assert_eq!(*grant.watch().borrow(), Credential::Pending);
    let reads = (0..8).map(|_| {
        let g = grant.clone();
        tokio::spawn(async move { g.get_json::<serde_json::Value>("/accounts").await })
    });
    for r in futures::future::join_all(reads).await {
        r.unwrap().unwrap();
    }
    assert_eq!(m.state.lock().unwrap().refresh_calls, 1);
    no_reuse(&m);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_revoked_grant_signs_out_and_forgets_the_token() {
    let m = common::start().await;
    let (grant, store) = signed_in(&m).await;
    {
        let mut s = m.state.lock().unwrap();
        s.revoked = true;
        s.access_valid.clear();
    }
    let err = grant
        .get_json::<serde_json::Value>("/accounts")
        .await
        .unwrap_err();
    assert!(matches!(err, NetError::InvalidGrant(_)), "{err:?}");
    assert_eq!(*grant.watch().borrow(), Credential::SignedOut);
    assert_eq!(store.get(m.base.as_str()).await.unwrap(), None);
    // Nothing more is sent: the grant is over.
    let calls = m.state.lock().unwrap().refresh_calls;
    assert!(grant.access().await.is_err());
    assert_eq!(m.state.lock().unwrap().refresh_calls, calls);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_socket_refusing_an_old_generation_does_not_refresh_twice() {
    let m = common::start().await;
    let (grant, _) = signed_in(&m).await;
    m.state.lock().unwrap().access_valid.clear();
    // Two callers saw generation 1 refused (a REST 401 and the socket's 4401).
    let (a, b) = tokio::join!(grant.unauthorized(1), grant.unauthorized(1));
    assert_eq!(a.unwrap().1, 2);
    assert_eq!(b.unwrap().1, 2);
    assert_eq!(m.state.lock().unwrap().refresh_calls, 1);
    no_reuse(&m);
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_out_revokes_the_grant_and_deletes_the_token() {
    let m = common::start().await;
    let (grant, store) = signed_in(&m).await;
    grant.sign_out().await;
    assert_eq!(m.state.lock().unwrap().revoke_calls, 1);
    assert_eq!(store.get(m.base.as_str()).await.unwrap(), None);
    assert_eq!(*grant.watch().borrow(), Credential::SignedOut);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bad_code_is_invalid_grant() {
    let m = common::start().await;
    let server = Server::new(&pinned(&m, m.ca.fingerprint())).unwrap();
    let meta = server.discover().await.unwrap();
    let err = server
        .exchange(
            &meta,
            "stale-code",
            "verifier",
            "http://127.0.0.1:1/callback",
        )
        .await
        .unwrap_err();
    assert!(matches!(err, NetError::InvalidGrant(_)));
}

/// Issue #99: the refusal's code reaches the pages from a read and a write
/// alike.
#[tokio::test(flavor = "multi_thread")]
async fn a_refusal_keeps_its_code_on_reads_and_writes() {
    use purser_desktop::kit::notice::{SIGN_IN_AGAIN, error_sentence, must_sign_in_again};
    let m = common::start().await;
    let (grant, _) = signed_in(&m).await;
    let read = grant
        .get_json::<serde_json::Value>("/config")
        .await
        .unwrap_err();
    let write = grant
        .send_json(
            reqwest::Method::PUT,
            "/config",
            Some(&serde_json::json!({})),
        )
        .await
        .unwrap_err();
    for e in [read, write] {
        assert!(must_sign_in_again(&e), "{e}");
        assert_eq!(error_sentence(&e).0, SIGN_IN_AGAIN);
    }
}
