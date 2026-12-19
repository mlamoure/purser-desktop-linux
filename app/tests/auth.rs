//! The connection link, a pasted address, PKCE, the authorize URL and the loopback callback.

use purser_desktop::auth::{
    CLIENT_ID, Callback, ConnectLink, LinkError, Pkce, Trust, authorize_url, clean_device_name,
    format_fingerprint, parse_callback, s256, spoken_fingerprint,
};
use url::Url;

const FP: &str = "sha256:0a884b91b463702c1ab29bbeb641c9896d9aa1a93bee2b60109919c4a5b90046";
const ISS: &str = "https://purser.example.com:8443";

#[test]
fn a_link_with_a_fingerprint_pins_purser_ca() {
    let l = ConnectLink::parse(&format!(
        "purser://connect?url=https://purser.example.com:8443&fp={FP}"
    ))
    .unwrap();
    assert_eq!(l.server.as_str(), "https://purser.example.com:8443/");
    let Trust::PurserCa(fp) = l.trust else {
        panic!("not pinned")
    };
    assert_eq!(fp[0], 0x0a);
    assert_eq!(format_fingerprint(&fp), FP);
    assert!(spoken_fingerprint(&fp).starts_with("sha256 0a88 4b91 "));
    assert_eq!(l.host_line(), "purser.example.com:8443");
}

#[test]
fn a_link_with_trust_system_uses_system_trust() {
    // The server's link when PURSER_PUBLIC_URL is already https (purser #1332).
    let l =
        ConnectLink::parse("purser://connect?url=https://purser.example.com&trust=system").unwrap();
    assert_eq!(l.trust, Trust::System);
    assert_eq!(l.host_line(), "purser.example.com");
}

#[test]
fn the_server_url_is_reduced_to_its_origin() {
    let l = ConnectLink::parse_input("https://purser.example.com:8443/settings?x=1#y").unwrap();
    assert_eq!(l.server.as_str(), "https://purser.example.com:8443/");
}

#[test]
fn a_pasted_address_is_https_with_system_trust() {
    for input in [
        "purser.example.com",
        "  https://purser.example.com/  ",
        "HTTPS://purser.example.com",
    ] {
        let l = ConnectLink::parse_input(input).unwrap();
        assert_eq!(l.server.as_str(), "https://purser.example.com/", "{input}");
        assert_eq!(l.trust, Trust::System);
    }
    let l = ConnectLink::parse_input("purser.example.com:8443").unwrap();
    assert_eq!(l.server.as_str(), "https://purser.example.com:8443/");
}

#[test]
fn plain_http_is_refused_everywhere() {
    for input in [
        "purser://connect?url=http://purser.example.com:8000",
        "http://purser.example.com:8000",
        "http://192.168.1.20:8000",
        "HTTP://purser.example.com",
    ] {
        assert_eq!(
            ConnectLink::parse_input(input).unwrap_err(),
            LinkError::PlainHttp,
            "{input}"
        );
    }
    assert!(LinkError::PlainHttp.to_string().contains("HTTPS only"));
}

#[test]
fn bad_links_are_refused() {
    assert_eq!(
        ConnectLink::parse_input("   ").unwrap_err(),
        LinkError::Empty
    );
    assert_eq!(
        ConnectLink::parse("https://purser.example.com").unwrap_err(),
        LinkError::NotAConnectLink
    );
    assert_eq!(
        ConnectLink::parse_input("ftp://purser.example.com").unwrap_err(),
        LinkError::NotAConnectLink
    );
    assert_eq!(
        ConnectLink::parse("purser://connect?fp=x").unwrap_err(),
        LinkError::NoServer
    );
    assert_eq!(
        ConnectLink::parse("purser://connect?url=https://a.example.com&fp=sha256:abcd")
            .unwrap_err(),
        LinkError::BadFingerprint
    );
    assert_eq!(
        ConnectLink::parse_input("https://user:pw@purser.example.com").unwrap_err(),
        LinkError::NoServer
    );
}

#[test]
fn pkce_is_s256_of_the_verifier() {
    // RFC 7636 appendix B.
    assert_eq!(
        s256("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );
    let p = Pkce::new();
    assert_eq!(p.challenge, s256(&p.verifier));
    assert!(p.verifier.len() >= 43);
    // The server requires a 43-character base64url challenge.
    assert_eq!(p.challenge.len(), 43);
    assert_ne!(Pkce::new().state, p.state);
}

#[test]
fn authorize_url_carries_pkce_state_loopback_and_device_name() {
    let p = Pkce::new();
    let ep = Url::parse("https://purser.example.com:8443/oauth/authorize").unwrap();
    let u = authorize_url(&ep, "http://127.0.0.1:4711/callback", &p, "desk-7");
    let q: std::collections::HashMap<_, _> = u.query_pairs().into_owned().collect();
    assert_eq!(q["response_type"], "code");
    assert_eq!(q["client_id"], CLIENT_ID);
    assert_eq!(CLIENT_ID, "purser-linux");
    assert_eq!(q["code_challenge_method"], "S256");
    assert_eq!(q["code_challenge"], p.challenge);
    assert_eq!(q["state"], p.state);
    assert_eq!(q["redirect_uri"], "http://127.0.0.1:4711/callback");
    assert_eq!(q["device_name"], "desk-7");
}

#[test]
fn callback_checks_state_and_issuer() {
    assert_eq!(
        parse_callback(
            &format!("GET /callback?code=abc&state=s1&iss={ISS} HTTP/1.1"),
            "s1",
            ISS
        )
        .unwrap(),
        Callback::Code("abc".into())
    );
    // No iss (an older server) is accepted; a different one is not (RFC 9207).
    assert!(parse_callback("GET /callback?code=abc&state=s1 HTTP/1.1", "s1", ISS).is_ok());
    assert!(
        parse_callback(
            "GET /callback?code=abc&state=s1&iss=https://evil.example.com HTTP/1.1",
            "s1",
            ISS
        )
        .is_err()
    );
    assert!(parse_callback("GET /callback?code=abc&state=forged HTTP/1.1", "s1", ISS).is_err());
    assert!(parse_callback("GET /other?code=abc&state=s1 HTTP/1.1", "s1", ISS).is_err());
    assert_eq!(
        parse_callback(
            "GET /callback?error=access_denied&error_description=refused&state=s1 HTTP/1.1",
            "s1",
            ISS
        )
        .unwrap(),
        Callback::Denied("access_denied: refused".into())
    );
}

#[test]
fn device_names_are_cleaned_as_the_server_does() {
    assert_eq!(clean_device_name("  my\tlaptop\n "), "my laptop");
    assert_eq!(clean_device_name(&"x".repeat(150)).len(), 100);
    assert!(!clean_device_name("   ").is_empty());
}
