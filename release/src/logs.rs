//! The app's logs and the "Copy logs" action (DESIGN.md §13).
//!
//! Logs stay on the machine. Nothing is ever sent: a person who reports a bug presses "Copy logs"
//! and pastes the text into the report themselves. This module finds the log directory and builds
//! that text; the app shell wires the action to the clipboard (placeholder until it does).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// How the running app was installed, for the report header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Packaging {
    Flatpak,
    Other,
}

impl Packaging {
    /// Flatpak puts `/.flatpak-info` in every sandbox and sets `FLATPAK_ID`.
    pub fn detect() -> Packaging {
        if std::env::var_os("FLATPAK_ID").is_some() || Path::new("/.flatpak-info").exists() {
            Packaging::Flatpak
        } else {
            Packaging::Other
        }
    }

    fn label(self) -> &'static str {
        match self {
            Packaging::Flatpak => "Flatpak",
            Packaging::Other => "native package or build",
        }
    }
}

/// The log directory: `$XDG_STATE_HOME/purser/logs`, else `~/.local/state/purser/logs`. Inside
/// the Flatpak, `XDG_STATE_HOME` is the app's own `~/.var/app/<id>/.local/state`.
pub fn log_dir() -> Option<PathBuf> {
    let state = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))?;
    Some(state.join("purser").join("logs"))
}

/// The log file the app writes, in [`log_dir`].
pub const LOG_FILE: &str = "purser.log";
/// The previous log file, kept when the current one passes [`MAX_LOG_FILE_BYTES`].
pub const PREVIOUS_LOG_FILE: &str = "purser.1.log";
/// The log file's size at which the app starts a new one (checked at start-up): the logs on disk
/// stay under twice this.
pub const MAX_LOG_FILE_BYTES: u64 = 1024 * 1024;

/// Open the log file for appending, private to the person (the directory is mode 700, the file
/// 600). A file that has grown past [`MAX_LOG_FILE_BYTES`] becomes [`PREVIOUS_LOG_FILE`] first,
/// replacing the one before.
pub fn open_log_file(dir: &Path) -> io::Result<fs::File> {
    use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
    fs::create_dir_all(dir)?;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    let path = dir.join(LOG_FILE);
    if fs::metadata(&path).is_ok_and(|m| m.len() > MAX_LOG_FILE_BYTES) {
        fs::rename(&path, dir.join(PREVIOUS_LOG_FILE))?;
    }
    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)
}

/// A writer that sends every write to both `first` (stderr, for whoever started the app) and
/// `second` (the log file). A failure of the second never loses the first.
pub struct Tee<A, B> {
    pub first: A,
    pub second: Option<B>,
}

impl<A: io::Write, B: io::Write> io::Write for Tee<A, B> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if let Some(second) = &mut self.second
            && second.write_all(buf).is_err()
        {
            // The disk is full or gone: keep logging to stderr only.
            self.second = None;
        }
        self.first.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        if let Some(second) = &mut self.second {
            let _ = second.flush();
        }
        self.first.flush()
    }
}

/// What the report header says about the running app. Never the server's address, the person's
/// name or any figure: the person decides what else to share.
#[derive(Clone, Debug)]
pub struct ReportContext {
    pub app_version: String,
    /// The server's release, once connected.
    pub server_version: Option<String>,
    pub packaging: Packaging,
    /// `XDG_CURRENT_DESKTOP` and `XDG_SESSION_TYPE`, as the app saw them.
    pub desktop: Option<String>,
    pub session_type: Option<String>,
}

impl ReportContext {
    pub fn from_env(server_version: Option<String>) -> ReportContext {
        ReportContext {
            app_version: crate::version::current().to_string(),
            server_version,
            packaging: Packaging::detect(),
            desktop: std::env::var("XDG_CURRENT_DESKTOP").ok(),
            session_type: std::env::var("XDG_SESSION_TYPE").ok(),
        }
    }
}

/// The most log text a report carries, newest last: enough for a bug, small enough to paste.
pub const MAX_LOG_BYTES: usize = 256 * 1024;

/// The text "Copy logs" puts on the clipboard: a short header, then the newest `max_bytes` of the
/// `*.log` files in `dir`, oldest file first. Credentials are masked as a safety net (the app
/// never logs them). A missing directory yields the header and a note, not an error.
pub fn bug_report(dir: &Path, ctx: &ReportContext, max_bytes: usize) -> io::Result<String> {
    let mut out = format!(
        "Purser for Linux {}\nServer: {}\nInstalled as: {}\nDesktop: {} ({})\n\n",
        ctx.app_version,
        ctx.server_version.as_deref().unwrap_or("not connected"),
        ctx.packaging.label(),
        ctx.desktop.as_deref().unwrap_or("unknown"),
        ctx.session_type.as_deref().unwrap_or("unknown session"),
    );
    let mut files = match fs::read_dir(dir) {
        Ok(entries) => entries
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "log") && p.is_file())
            .filter_map(|p| Some((fs::metadata(&p).ok()?.modified().ok()?, p)))
            .collect::<Vec<_>>(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            out.push_str("(no logs yet)\n");
            return Ok(out);
        }
        Err(e) => return Err(e),
    };
    files.sort();
    let mut text = String::new();
    for (_, path) in &files {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        text.push_str(&format!("==> {name} <==\n"));
        text.push_str(&String::from_utf8_lossy(&fs::read(path)?));
        if !text.ends_with('\n') {
            text.push('\n');
        }
    }
    if text.len() > max_bytes {
        let mut cut = text.len() - max_bytes;
        while !text.is_char_boundary(cut) {
            cut += 1;
        }
        // Start at a whole line.
        let start = text[cut..].find('\n').map_or(cut, |i| cut + i + 1);
        out.push_str("(older lines left out)\n");
        text.replace_range(..start, "");
    }
    out.push_str(&mask_credentials(&text));
    Ok(out)
}

/// Masks the value after any `Bearer ` and after `access_token`, `refresh_token`, `code`,
/// `code_verifier` keys (query string, form or JSON).
pub fn mask_credentials(text: &str) -> String {
    const KEYS: [&str; 5] = [
        "Bearer ",
        "access_token",
        "refresh_token",
        "code_verifier",
        "code",
    ];
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    'outer: while !rest.is_empty() {
        for key in KEYS {
            if let Some(after) = rest.strip_prefix(key) {
                // A key must start a word: `postcode=` is not `code=`.
                let starts_word = out
                    .chars()
                    .next_back()
                    .is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
                let sep_len = if key == "Bearer " {
                    0
                } else {
                    after
                        .find(|c: char| !matches!(c, '=' | ':' | '"' | ' '))
                        .filter(|&n| n > 0 && after[..n].contains(['=', ':']))
                        .unwrap_or(usize::MAX)
                };
                if starts_word && sep_len != usize::MAX {
                    out.push_str(key);
                    out.push_str(&after[..sep_len]);
                    let value = &after[sep_len..];
                    let end = value
                        .find(|c: char| c.is_whitespace() || matches!(c, '&' | '"' | ',' | '}'))
                        .unwrap_or(value.len());
                    if end > 0 {
                        out.push_str("[masked]");
                    }
                    rest = &value[end..];
                    continue 'outer;
                }
            }
        }
        let ch = rest.chars().next().expect("rest is not empty");
        out.push(ch);
        rest = &rest[ch.len_utf8()..];
    }
    out
}
