use purser_release::logs::{self, Packaging, ReportContext};
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

fn ctx() -> ReportContext {
    ReportContext {
        app_version: "2026.12.5".into(),
        server_version: Some("2026.12.5".into()),
        packaging: Packaging::Flatpak,
        desktop: Some("Hyprland".into()),
        session_type: Some("wayland".into()),
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("purser-release-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn touch(path: &PathBuf, text: &str, age_s: u64) {
    fs::write(path, text).unwrap();
    let f = fs::File::options().write(true).open(path).unwrap();
    f.set_modified(SystemTime::now() - Duration::from_secs(age_s))
        .unwrap();
}

#[test]
fn report_has_a_header_and_the_logs_oldest_first() {
    let dir = scratch("order");
    touch(&dir.join("purser.1.log"), "older line\n", 120);
    touch(&dir.join("purser.log"), "newer line\n", 0);
    touch(&dir.join("notes.txt"), "not a log\n", 0);
    let text = logs::bug_report(&dir, &ctx(), logs::MAX_LOG_BYTES).unwrap();
    assert!(text.starts_with("Purser for Linux 2026.12.5\nServer: 2026.12.5\n"));
    assert!(text.contains("Installed as: Flatpak"));
    assert!(text.contains("Desktop: Hyprland (wayland)"));
    let older = text.find("older line").unwrap();
    let newer = text.find("newer line").unwrap();
    assert!(older < newer);
    assert!(!text.contains("not a log"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn report_keeps_the_newest_lines_within_the_limit() {
    let dir = scratch("limit");
    let body: String = (0..1000).map(|i| format!("line {i:04}\n")).collect();
    touch(&dir.join("purser.log"), &body, 0);
    let text = logs::bug_report(&dir, &ctx(), 100).unwrap();
    assert!(text.contains("(older lines left out)"));
    assert!(text.ends_with("line 0999\n"));
    assert!(!text.contains("line 0000"));
    // Cut at a line boundary.
    let tail = text.split("(older lines left out)\n").nth(1).unwrap();
    assert!(tail.starts_with("line "), "{tail:?}");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn no_log_directory_is_not_an_error() {
    let dir = std::env::temp_dir().join("purser-release-does-not-exist");
    let text = logs::bug_report(&dir, &ctx(), logs::MAX_LOG_BYTES).unwrap();
    assert!(text.contains("(no logs yet)"));
}

#[test]
fn credentials_are_masked() {
    let masked = logs::mask_credentials(
        "GET /x Authorization: Bearer abc.def-123\n\
         body grant_type=refresh_token&refresh_token=r-secret&client_id=purser\n\
         {\"access_token\": \"a-secret\", \"expires_in\": 3600}\n\
         callback ?code=c-secret&state=s1 code_verifier=v-secret\n\
         postcode=12345 barcode: 99\n",
    );
    for secret in [
        "abc.def-123",
        "r-secret",
        "a-secret",
        "c-secret",
        "v-secret",
    ] {
        assert!(!masked.contains(secret), "{secret} left in:\n{masked}");
    }
    assert!(masked.contains("Bearer [masked]"));
    assert!(masked.contains("grant_type=refresh_token&"));
    assert!(masked.contains("client_id=purser"));
    assert!(masked.contains("\"expires_in\": 3600"));
    assert!(masked.contains("state=s1"));
    assert!(masked.contains("postcode=12345 barcode: 99"));
}

#[test]
fn log_dir_follows_xdg_state_home() {
    // One test touches the environment, so no other test races it.
    unsafe { std::env::set_var("XDG_STATE_HOME", "/tmp/state-example") };
    assert_eq!(
        logs::log_dir().unwrap(),
        PathBuf::from("/tmp/state-example/purser/logs")
    );
    unsafe { std::env::set_var("XDG_STATE_HOME", "relative/is/ignored") };
    unsafe { std::env::set_var("HOME", "/home/example") };
    assert_eq!(
        logs::log_dir().unwrap(),
        PathBuf::from("/home/example/.local/state/purser/logs")
    );
}

#[test]
fn the_log_file_is_private_and_appended() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = scratch("file").join("logs");
    {
        let mut f = logs::open_log_file(&dir).unwrap();
        std::io::Write::write_all(&mut f, b"first\n").unwrap();
    }
    {
        let mut f = logs::open_log_file(&dir).unwrap();
        std::io::Write::write_all(&mut f, b"second\n").unwrap();
    }
    let path = dir.join(logs::LOG_FILE);
    assert_eq!(fs::read_to_string(&path).unwrap(), "first\nsecond\n");
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
        0o700
    );
    fs::remove_dir_all(dir.parent().unwrap()).unwrap();
}

#[test]
fn a_full_log_file_becomes_the_previous_one() {
    let dir = scratch("rotate");
    let big = vec![b'x'; logs::MAX_LOG_FILE_BYTES as usize + 1];
    fs::write(dir.join(logs::PREVIOUS_LOG_FILE), "oldest\n").unwrap();
    fs::write(dir.join(logs::LOG_FILE), &big).unwrap();
    let mut f = logs::open_log_file(&dir).unwrap();
    std::io::Write::write_all(&mut f, b"fresh\n").unwrap();
    assert_eq!(
        fs::read_to_string(dir.join(logs::LOG_FILE)).unwrap(),
        "fresh\n"
    );
    assert_eq!(
        fs::metadata(dir.join(logs::PREVIOUS_LOG_FILE))
            .unwrap()
            .len(),
        big.len() as u64,
        "the full file replaced the one before"
    );
    // The report reads both, oldest first, and stays within its limit.
    let text = logs::bug_report(&dir, &ctx(), logs::MAX_LOG_BYTES).unwrap();
    assert!(text.ends_with("fresh\n"));
    assert!(text.contains("(older lines left out)"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn tee_writes_both_and_survives_a_failing_file() {
    use std::io::Write as _;
    struct Broken;
    impl std::io::Write for Broken {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("disk full"))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut both = logs::Tee {
        first: Vec::new(),
        second: Some(Vec::new()),
    };
    both.write_all(b"line\n").unwrap();
    assert_eq!(both.first, b"line\n");
    assert_eq!(both.second.as_deref(), Some(&b"line\n"[..]));

    let mut broken = logs::Tee {
        first: Vec::new(),
        second: Some(Broken),
    };
    broken.write_all(b"one\n").unwrap();
    broken.write_all(b"two\n").unwrap();
    assert_eq!(broken.first, b"one\ntwo\n");
    assert!(broken.second.is_none(), "the failing file is dropped");
}
