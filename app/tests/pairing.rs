//! The paired server file, the version window, the single-instance link hand-off, the
//! Connect screen's words.

use purser_desktop::auth::{ConnectLink, Trust};
use purser_desktop::connect;
use purser_desktop::instance::{self, Instance};
use purser_desktop::pairing::{self, Paired};
use purser_desktop::version;

fn scratch(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("purser-pairing-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

#[test]
fn a_pairing_round_trips_and_keeps_no_secret() {
    let dir = scratch("roundtrip");
    let link = ConnectLink::parse(
        "purser://connect?url=https://purser.example.com:8443&fp=sha256:0a884b91b463702c1ab29bbeb641c9896d9aa1a93bee2b60109919c4a5b90046",
    )
    .unwrap();
    let p = Paired {
        link,
        device_name: "desk-7".into(),
    };
    assert_eq!(pairing::load(&dir), None);
    pairing::save(&dir, &p).unwrap();
    assert_eq!(pairing::load(&dir), Some(p.clone()));
    let text = std::fs::read_to_string(dir.join("server.toml")).unwrap();
    assert!(text.contains("trust = \"purser_ca\""));
    assert!(!text.contains("token"));
    pairing::forget(&dir).unwrap();
    assert_eq!(pairing::load(&dir), None);

    let sys = Paired {
        link: ConnectLink::parse_input("purser.example.com").unwrap(),
        device_name: "desk-7".into(),
    };
    pairing::save(&dir, &sys).unwrap();
    assert_eq!(pairing::load(&dir).unwrap().link.trust, Trust::System);
}

#[test]
fn a_damaged_or_plain_http_pairing_reads_as_none() {
    let dir = scratch("damaged");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("server.toml"), "not toml [").unwrap();
    assert_eq!(pairing::load(&dir), None);
    std::fs::write(
        dir.join("server.toml"),
        "[server]\nurl = \"http://purser.example.com/\"\ntrust = \"system\"\ndevice_name = \"x\"\n",
    )
    .unwrap();
    assert_eq!(pairing::load(&dir), None);
}

#[test]
fn the_version_window() {
    // The app's check is purser-release's (release/tests/version.rs has the cases); this pins
    // the re-export the connect flow uses and the words it shows.
    let v = |s| version::CalVer::parse(s).unwrap();
    let ok = |app, server, oldest| version::check(v(app), Some(server), Some(oldest));
    assert!(ok("2026.12.5", "2026.12.5", "2026.12.4").is_supported());
    assert!(ok("2026.12.4", "2026.12.5", "2026.12.4").is_supported());
    let app_old = ok("2026.12.3", "2026.12.5", "2026.12.4").message().unwrap();
    assert!(
        app_old.contains("Update Purser for Linux to 2026.12.5"),
        "{app_old}"
    );
    let server_old = ok("2026.12.6", "2026.12.5", "2026.12.4").message().unwrap();
    assert!(
        server_old.contains("Update Purser on the server"),
        "{server_old}"
    );
    assert!(!version::check(v("2026.12.5"), None, None).is_supported());
    assert!(!version::check(v("2026.12.5"), Some("dev"), None).is_supported());
    // The app is built at the workspace CalVer, so the check always runs.
    assert_eq!(version::current().to_string(), env!("CARGO_PKG_VERSION"));
}

#[test]
fn a_second_start_hands_its_link_to_the_first() {
    let dir = scratch("instance");
    let path = dir.join("instance.sock");
    let Instance::First(rx) = instance::claim_at(&path, None) else {
        panic!("the first start is the instance")
    };
    let link = "purser://connect?url=https://purser.example.com&trust=system";
    assert!(matches!(
        instance::claim_at(&path, Some(link)),
        Instance::Forwarded
    ));
    assert_eq!(rx.recv_blocking().unwrap(), link);
    // The socket directory is the person's own.
    use std::os::unix::fs::PermissionsExt as _;
    let mode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o700);
}

#[test]
fn the_connect_words_name_the_server_and_the_way_back() {
    let w = connect::identity_words("purser.example.com:8443");
    assert!(w.contains("purser.example.com:8443"));
    assert!(w.contains("re-pair"));
    let n = connect::signed_out_notice("purser.example.com");
    assert!(n.contains("signed out"));
    let path = "Settings → Agents & API → Signed-in devices";
    assert!(connect::LINK_HELP.contains(path));
    assert!(connect::DEVICE_HELP.contains(path));
    assert!(connect::LINK_HELP.contains("Connect a device"));
    let wrong = connect::wrong_fingerprint("h", None);
    assert!(wrong.contains("will not connect"));
}

#[test]
fn inside_the_flatpak_the_socket_is_in_the_shared_app_directory() {
    // Each `flatpak run` has a private $XDG_RUNTIME_DIR; only app/<id>/ is shared between the
    // app's instances, so a second start finds the first only there.
    let run = std::path::Path::new("/run/user/1000");
    assert_eq!(
        instance::socket_path_in(run, Some("io.github.mlamoure.Purser")),
        run.join("app/io.github.mlamoure.Purser/instance.sock")
    );
    assert_eq!(
        instance::socket_path_in(run, None),
        run.join("purser-desktop/instance.sock")
    );
}
