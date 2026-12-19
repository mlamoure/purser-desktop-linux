//! What Purser for Linux knows about itself as a shipped package (DESIGN.md §12, §13):
//!
//! - [`APP_ID`]: the reverse-DNS id shared by the Flatpak, the desktop file, the AppStream
//!   metainfo, the icon and the Wayland `app_id` / X11 `WM_CLASS` of the app's windows.
//! - [`version`]: the server's CalVer (`YYYY.M.PATCH`) and the version window checked at connect.
//! - [`logs`]: where the app's logs live and the text the "Copy logs" action puts on the clipboard.
//!
//! The crate has no dependencies and no UI, so it is tested without a display.

pub mod logs;
pub mod version;

/// The app id. A window's Wayland `app_id` must equal it, or desktops cannot match the window to
/// the desktop file (icon, name, the `purser://` handler).
pub const APP_ID: &str = "io.github.mlamoure.Purser";

/// The executable's name, on `PATH` in every package, and the name the accessibility tree gives
/// the app (AccessKit reads the executable's file name). Not `purser`: that is the server's command.
pub const BINARY: &str = "purser-desktop";

/// The app's name as people see it.
pub const APP_NAME: &str = "Purser";
