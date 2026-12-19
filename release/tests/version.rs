use purser_release::version::{self, CalVer, Window};

fn v(s: &str) -> CalVer {
    CalVer::parse(s).expect(s)
}

#[test]
fn parses_calver_and_release_tags() {
    assert_eq!(
        v("2026.12.5"),
        CalVer {
            year: 2026,
            month: 12,
            patch: 5
        }
    );
    assert_eq!(v("v2027.1.0"), v("2027.1.0"));
    assert_eq!(v("2026.12.5").to_string(), "2026.12.5");
}

#[test]
fn refuses_what_is_not_calver() {
    for bad in [
        "",
        "2026",
        "2026.12",
        "2026.12.5.1",
        "2026.13.1",
        "2026.0.1",
        "2026.01.1",
        "2026.12.05",
        "26.12.1",
        "2026.12.1rc1",
        "2026.12.-1",
        " 2026.12.1",
        "0.18.0",
        "vv2026.12.1",
    ] {
        assert!(CalVer::parse(bad).is_none(), "{bad:?} parsed");
    }
}

#[test]
fn orders_by_year_month_patch_not_text() {
    assert!(v("2026.12.10") > v("2026.12.9"));
    assert!(v("2027.1.1") > v("2026.12.99"));
    assert!(v("2026.10.1") > v("2026.9.30"));
}

#[test]
fn this_build_is_a_calver() {
    // The workspace version is the server release this build supports.
    let _ = version::current();
}

#[test]
fn same_release_is_supported_quietly() {
    let w = version::check(v("2026.12.6"), Some("2026.12.6"), Some("2026.12.5"));
    assert_eq!(w, Window::Supported { newer_app: None });
    assert!(w.is_supported());
    assert_eq!(w.message(), None);
}

#[test]
fn previous_release_is_accepted_with_an_update_hint() {
    let w = version::check(v("2026.12.5"), Some("2026.12.6"), Some("2026.12.5"));
    assert_eq!(
        w,
        Window::Supported {
            newer_app: Some(v("2026.12.6"))
        }
    );
    assert!(w.message().unwrap().contains("update to Purser for Linux"));
}

#[test]
fn across_a_month_boundary_the_previous_release_is_still_accepted() {
    let w = version::check(v("2026.12.9"), Some("2027.1.1"), Some("2026.12.9"));
    assert!(w.is_supported());
}

#[test]
fn an_app_older_than_the_window_must_update() {
    let w = version::check(v("2026.12.4"), Some("2026.12.6"), Some("2026.12.5"));
    assert_eq!(
        w,
        Window::UpdateApp {
            app: v("2026.12.4"),
            server: v("2026.12.6")
        }
    );
    let msg = w.message().unwrap();
    assert!(
        msg.contains("Update Purser for Linux to 2026.12.6"),
        "{msg}"
    );
}

#[test]
fn a_server_older_than_the_app_must_update() {
    let w = version::check(v("2026.12.6"), Some("2026.12.5"), Some("2026.12.4"));
    assert_eq!(
        w,
        Window::UpdateServer {
            app: v("2026.12.6"),
            server: v("2026.12.5")
        }
    );
    let msg = w.message().unwrap();
    assert!(
        msg.contains("Update Purser on the server to 2026.12.6"),
        "{msg}"
    );
}

#[test]
fn without_an_oldest_release_only_the_same_release_is_accepted() {
    assert!(version::check(v("2026.12.6"), Some("2026.12.6"), None).is_supported());
    assert_eq!(
        version::check(v("2026.12.5"), Some("2026.12.6"), None),
        Window::UpdateApp {
            app: v("2026.12.5"),
            server: v("2026.12.6")
        }
    );
}

#[test]
fn a_server_that_does_not_say_its_release_is_refused() {
    let w = version::check(v("2026.12.6"), None, None);
    assert!(!w.is_supported());
    assert!(w.message().unwrap().contains("does not say"));
    let w = version::check(v("2026.12.6"), Some("0.18.0"), None);
    assert_eq!(
        w,
        Window::Unknown {
            app: v("2026.12.6"),
            reported: Some("0.18.0".into())
        }
    );
    let w = version::check(v("2026.12.6"), Some("2026.12.6"), Some("soon"));
    assert!(!w.is_supported());
}
