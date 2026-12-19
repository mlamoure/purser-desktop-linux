//! One running app per person, so a `purser://connect` link reaches the window that is open.
//!
//! The desktop opens a link by starting the app with it (`Exec=… %u`, the
//! `x-scheme-handler/purser` MIME type). The first instance listens on a Unix socket in
//! `$XDG_RUNTIME_DIR/purser-desktop/` (private to the person); a later instance hands its link to
//! that socket and exits. Inside the Flatpak each `flatpak run` gets a private
//! `$XDG_RUNTIME_DIR`; only `$XDG_RUNTIME_DIR/app/$FLATPAK_ID/` is shared between the app's
//! instances, so the socket lives there.

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};

pub enum Instance {
    /// This is the running app; links from later instances arrive here.
    First(async_channel::Receiver<String>),
    /// The link went to the running app; this process should exit.
    Forwarded,
}

pub fn socket_path() -> Option<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty())?;
    let flatpak_id = std::env::var("FLATPAK_ID").ok().filter(|v| !v.is_empty());
    Some(socket_path_in(Path::new(&dir), flatpak_id.as_deref()))
}

/// The socket under `runtime_dir` (`$XDG_RUNTIME_DIR`): the app's shared per-app directory when
/// it runs in the Flatpak (`flatpak_id`), else `purser-desktop/`.
pub fn socket_path_in(runtime_dir: &Path, flatpak_id: Option<&str>) -> PathBuf {
    match flatpak_id {
        Some(id) => runtime_dir.join("app").join(id).join("instance.sock"),
        None => runtime_dir.join("purser-desktop").join("instance.sock"),
    }
}

/// Claim the instance at the default path (see [`claim_at`]).
pub fn claim(link: Option<&str>) -> Instance {
    match socket_path() {
        Some(p) => claim_at(&p, link),
        None => Instance::First(async_channel::unbounded().1),
    }
}

/// Hand `link` to a running instance listening at `path`, or become that instance.
pub fn claim_at(path: &Path, link: Option<&str>) -> Instance {
    if let Ok(mut s) = UnixStream::connect(path) {
        // An empty line just raises the running app.
        let line = link.unwrap_or("").replace(['\n', '\r'], "");
        if writeln!(s, "{line}").is_ok() {
            return Instance::Forwarded;
        }
    }
    let (tx, rx) = async_channel::unbounded();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    // Nobody answered: a socket left by a crash.
    let _ = std::fs::remove_file(path);
    match UnixListener::bind(path) {
        Ok(listener) => {
            std::thread::Builder::new()
                .name("purser-instance".into())
                .spawn(move || {
                    for stream in listener.incoming().flatten() {
                        let mut line = String::new();
                        let mut r = BufReader::new(stream.take_limited());
                        if r.read_line(&mut line).is_ok()
                            && tx.send_blocking(line.trim().to_string()).is_err()
                        {
                            break;
                        }
                    }
                })
                .ok();
        }
        Err(e) => log::warn!("links opened later will start another window: {e}"),
    }
    Instance::First(rx)
}

trait TakeLimited {
    fn take_limited(self) -> std::io::Take<UnixStream>;
}

impl TakeLimited for UnixStream {
    /// A link is short; never read more than 8 KiB from a peer.
    fn take_limited(self) -> std::io::Take<UnixStream> {
        let _ = self.set_read_timeout(Some(std::time::Duration::from_secs(2)));
        std::io::Read::take(self, 8 * 1024)
    }
}
