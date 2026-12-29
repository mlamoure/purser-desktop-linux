//! Notices: a result or an error said where the person is looking (DESIGN.md §17.4 "Feedback",
//! L81). One line in the web's words for the case, an optional action, and "Show details" for
//! the server's own text, which never stands in for the sentence.
//!
//! ```ignore
//! use crate::kit::notice::{self, Notice};
//! // A result after an action:
//! Notice::success("sync-result", "Synced SimpleFIN: 12 new transactions in 3 accounts.")
//!     .action("Show them", |window, cx| { /* open the rows */ })
//! // A read or a save that failed: the sentence, and the raw text behind Show details.
//! let (sentence, details) = notice::error_sentence(&net_error);
//! Notice::error("plaid-error", sentence).details(details).action("Try again", retry)
//! ```
//!
//! A notice is an element: put it where the result belongs (under the button that acted, at
//! the top of the list it changed). It is announced (`Role::Status`, or `Role::Alert` for an
//! error). Its "Show details" state is kept by the notice itself across frames.
//!
//! A refusal the person can fix says how and offers the action (L113): words that end with
//! [`SIGN_IN_AGAIN`], which [`error_sentence`] gives for that refusal, bring their own
//! "Sign in again…" button wherever a notice (or a sheet's error line) shows them. A failed read
//! goes through [`Notice::failed`], so the page's "Could not load …" gives way to them.

use crate::appearance::{hsla, tokens};
use crate::net::NetError;
use crate::ui::{self, PressExt as _};
use gpui::{App, IntoElement, RenderOnce, Role, SharedString, Window, div, prelude::*, rems};
use std::rc::Rc;

/// What kind of thing the notice says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A plain fact or a result that changed nothing worth celebrating.
    Info,
    /// An action did what was asked.
    Success,
    /// Something to know before going on (an inert copy, a partial result).
    Warning,
    /// Something did not work: say what to do.
    Error,
}

type Handler = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct Notice {
    id: SharedString,
    kind: Kind,
    words: SharedString,
    details: Option<SharedString>,
    action: Option<(SharedString, Handler)>,
    dismiss: Option<Handler>,
}

impl Notice {
    pub fn new(id: impl Into<SharedString>, kind: Kind, words: impl Into<SharedString>) -> Self {
        Notice {
            id: id.into(),
            kind,
            words: words.into(),
            details: None,
            action: None,
            dismiss: None,
        }
    }

    pub fn info(id: impl Into<SharedString>, words: impl Into<SharedString>) -> Self {
        Self::new(id, Kind::Info, words)
    }

    pub fn success(id: impl Into<SharedString>, words: impl Into<SharedString>) -> Self {
        Self::new(id, Kind::Success, words)
    }

    pub fn warning(id: impl Into<SharedString>, words: impl Into<SharedString>) -> Self {
        Self::new(id, Kind::Warning, words)
    }

    pub fn error(id: impl Into<SharedString>, words: impl Into<SharedString>) -> Self {
        Self::new(id, Kind::Error, words)
    }

    /// A read that failed: `sentence` ("Could not load the settings.") with the server's text
    /// under "Show details", or, for a refusal the person can fix, how to fix it.
    pub fn failed(
        id: impl Into<SharedString>,
        sentence: impl Into<SharedString>,
        e: &NetError,
    ) -> Self {
        if must_sign_in_again(e) {
            Self::error(id, SIGN_IN_AGAIN)
        } else {
            Self::error(id, sentence).details(e.to_string())
        }
    }

    /// The server's own text, shown under "Show details". Empty text adds nothing.
    pub fn details(mut self, text: impl Into<SharedString>) -> Self {
        let text = text.into();
        if !text.trim().is_empty() {
            self.details = Some(text);
        }
        self
    }

    /// One button after the words ("Show them", "Try again").
    pub fn action(
        mut self,
        label: impl Into<SharedString>,
        on_press: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.action = Some((label.into(), Rc::new(on_press)));
        self
    }

    /// A Close button at the end.
    pub fn dismissible(mut self, on_press: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.dismiss = Some(Rc::new(on_press));
        self
    }
}

/// Whether "Show details" is open, kept per notice.
#[derive(Default)]
struct Open(bool);

impl RenderOnce for Notice {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if offers_sign_in(&self.words) {
            // The server's text for this refusal sends the person to the web app, which cannot
            // approve a sign-in that already exists: it is not shown.
            self.details = None;
            self = self.action("Sign in again…", crate::shell::sign_in_again);
        }
        let t = tokens(cx);
        let open = window.use_keyed_state(
            SharedString::from(format!("{}-details-state", self.id)),
            cx,
            |_, _| Open::default(),
        );
        let shown = open.read(cx).0;
        let colour = match self.kind {
            Kind::Info => t.text_secondary,
            Kind::Success => t.positive,
            Kind::Warning => t.warning,
            Kind::Error => t.negative,
        };
        let id = self.id.clone();
        div()
            .id(self.id.clone())
            .debug_selector({
                let id = self.id.clone();
                move || id.to_string()
            })
            .role(if self.kind == Kind::Error {
                Role::Alert
            } else {
                Role::Status
            })
            .aria_label(self.words.clone())
            .flex()
            .flex_col()
            .gap_1()
            .px_3()
            .py_2()
            .rounded_md()
            .border_1()
            .border_l(rems(0.25))
            .border_color(hsla(colour).opacity(0.6))
            .bg(hsla(t.raised))
            .text_sm()
            .text_color(hsla(t.text))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w(rems(12.0)).child(self.words.clone()))
                    .when_some(self.action, |d, (label, f)| {
                        d.child(
                            ui::button(SharedString::from(format!("{id}-action")), label)
                                .on_press(move |w, cx| f(w, cx)),
                        )
                    })
                    .when(self.details.is_some(), |d| {
                        let open = open.clone();
                        d.child(
                            crate::kit::controls::button(
                                SharedString::from(format!("{id}-details")),
                                if shown {
                                    "Hide details"
                                } else {
                                    "Show details"
                                },
                                crate::kit::controls::Kind::Quiet,
                            )
                            .on_press(move |_, cx| {
                                open.update(cx, |o, cx| {
                                    o.0 = !o.0;
                                    cx.notify();
                                })
                            }),
                        )
                    })
                    .when_some(self.dismiss, |d, f| {
                        d.child(
                            crate::kit::controls::button(
                                SharedString::from(format!("{id}-close")),
                                "Close",
                                crate::kit::controls::Kind::Quiet,
                            )
                            .on_press(move |w, cx| f(w, cx)),
                        )
                    }),
            )
            .when_some(self.details.filter(|_| shown), |d, text| {
                d.child(
                    div()
                        .id(SharedString::from(format!("{id}-details-text")))
                        .text_xs()
                        .text_color(hsla(t.text_secondary))
                        .child(text),
                )
            })
    }
}

/// The server's code for a sign-in that may not use the person's role (its decision 420): the
/// device signed in before sign-in asked for that, and keeps its limits until it signs in again.
const SIGN_IN_AGAIN_CODE: &str = "browser_sign_in_required";

/// What [`SIGN_IN_AGAIN_CODE`] means to the person, and what to do.
pub const SIGN_IN_AGAIN: &str = "This device signed in before it was allowed to use your \
     account's permissions. Sign in again on this device and choose Allow.";

/// Whether the server refused because this device must sign in again to use the person's role.
pub fn must_sign_in_again(e: &NetError) -> bool {
    matches!(e, NetError::Status(_, body)
        if server_detail(body).is_some_and(|d| d.code.as_deref() == Some(SIGN_IN_AGAIN_CODE)))
}

/// Whether `words` say to sign in again, so whatever shows them offers it.
pub fn offers_sign_in(words: &str) -> bool {
    words.ends_with(SIGN_IN_AGAIN)
}

/// Why a page's read failed, beside what it was reading: every page says it the same way when the
/// server could not be reached.
pub fn read_failure(e: &NetError) -> String {
    match e {
        NetError::Unreachable(_) => error_sentence(e).0,
        _ => e.to_string(),
    }
}

/// A failed request as a sentence a person can act on, and the raw text for "Show details"
/// (§17.4 "Values": an error says what went wrong and what to do). Where the server explained
/// itself (a `detail` in its answer), its words lead, as the web shows them.
pub fn error_sentence(e: &NetError) -> (String, String) {
    let raw = e.to_string();
    let sentence = match e {
        NetError::Unreachable(_) => {
            "Purser could not reach your server. Check the network connection and try again."
                .to_string()
        }
        NetError::Untrusted(_) => "This computer does not trust the server's certificate. \
             Pair the server again from its purser://connect link."
            .into(),
        NetError::IdentityChanged { .. } => {
            "This server's identity changed since it was paired. Re-pair this server.".into()
        }
        NetError::Unauthorized | NetError::InvalidGrant(_) => {
            "The server ended this sign-in. Sign in again.".into()
        }
        NetError::Status(..) if must_sign_in_again(e) => SIGN_IN_AGAIN.into(),
        NetError::Status(status, body) => match server_detail(body) {
            Some(d) if says_more(*status, &d) => sentence_case(&d.message),
            _ => status_sentence(*status),
        },
        NetError::Other(_) => "Purser could not read the server's answer. Try again; if it \
             keeps happening, copy the logs for a bug report."
            .into(),
    };
    (sentence, raw)
}

/// Whether the server's words tell the person more than [`status_sentence`]: not the words its
/// framework gives an unknown route, nor a permission named by its scope ("requires scope: …").
fn says_more(status: u16, d: &Detail) -> bool {
    match (status, d.message.as_str()) {
        (_, "") | (404, "Not Found") | (405, "Method Not Allowed") => false,
        (403, _) => d.code.is_some(),
        _ => true,
    }
}

/// What a status means when the server gave no words of its own.
fn status_sentence(status: u16) -> String {
    match status {
        403 => "Your account does not have permission for this. Ask an administrator.".into(),
        404 => "This server does not offer this. It may run an older Purser release.".into(),
        409 => "Something changed in the meantime. Reload and try again.".into(),
        429 => "The server asks to wait before trying again.".into(),
        500..=599 => "The server could not answer just now. Try again in a moment.".into(),
        _ => "The server refused this request.".into(),
    }
}

/// What the server said with a refusal.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Detail {
    /// The refusal's stable code, if it has one (`browser_sign_in_required`, `in_use`).
    pub code: Option<String>,
    /// The server's words for it; may be empty.
    pub message: String,
}

/// The one reader of an error answer's `detail`: a refusal with a code
/// (`{"code": "…", "message": "…"}`), FastAPI's list of field problems (their messages) or a
/// string. `body` is a [`NetError::Status`]'s text, which is the `detail` itself
/// ([`crate::net::error_detail`]: a string detail is its bare words, not JSON), or a whole
/// answer. `None` when the server said nothing.
pub fn server_detail(body: &str) -> Option<Detail> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        let words = body.trim();
        // A proxy's page is not the server's words either.
        let none =
            words.is_empty() || words.starts_with('<') || crate::net::names_the_request(words);
        return (!none).then(|| Detail {
            code: None,
            message: words.into(),
        });
    };
    let words = |v: &serde_json::Value| v.as_str().unwrap_or_default().trim().to_string();
    match v.get("detail").unwrap_or(&v) {
        d @ serde_json::Value::String(_) => Some(Detail {
            code: None,
            message: words(d),
        }),
        d @ serde_json::Value::Object(_) => Some(Detail {
            code: d["code"].as_str().map(String::from),
            message: words(&d["message"]),
        }),
        serde_json::Value::Array(items) => Some(Detail {
            code: None,
            message: items
                .iter()
                .filter_map(|i| i["msg"].as_str())
                .collect::<Vec<_>>()
                .join("; "),
        }),
        _ => None,
    }
}

/// Capital first letter, a full stop at the end.
fn sentence_case(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => super::values::full_stop(&c.to_uppercase().chain(chars).collect::<String>()),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_detail_is_the_sentence_and_the_raw_text_the_details() {
        let e = NetError::Status(422, r#"{"detail":"amount must not be zero"}"#.into());
        let (sentence, details) = error_sentence(&e);
        assert_eq!(sentence, "Amount must not be zero.");
        assert!(details.contains("422"));
    }

    #[test]
    fn field_problems_are_joined() {
        let e = NetError::Status(
            422,
            r#"{"detail":[{"msg":"Field required"},{"msg":"Not a date"}]}"#.into(),
        );
        assert_eq!(error_sentence(&e).0, "Field required; Not a date.");
    }

    #[test]
    fn a_coded_refusal_says_its_message() {
        let e = NetError::Status(
            422,
            r#"{"detail":{"code":"more_than_held","message":"the lots named hold 10 shares, not 147"}}"#.into(),
        );
        assert_eq!(
            error_sentence(&e).0,
            "The lots named hold 10 shares, not 147."
        );
    }

    /// As `net.rs` hands it over: the `detail` itself, without the answer around it.
    #[test]
    fn a_detail_without_its_answer_reads_the_same() {
        for body in [
            r#"{"code":"more_than_held","message":"the lots hold 10 shares"}"#,
            r#"{"detail":{"code":"more_than_held","message":"the lots hold 10 shares"}}"#,
        ] {
            let d = server_detail(body).unwrap();
            assert_eq!(d.code.as_deref(), Some("more_than_held"));
            assert_eq!(
                error_sentence(&NetError::Status(422, body.into())).0,
                "The lots hold 10 shares."
            );
        }
        // A code without words, and an answer without any.
        let bare = NetError::Status(409, r#"{"code":"busy"}"#.into());
        assert!(error_sentence(&bare).0.starts_with("Something changed"));
        assert_eq!(server_detail("GET /config"), None);
        assert_eq!(server_detail(""), None);
        assert_eq!(server_detail("<html>502 Bad Gateway</html>"), None);
    }

    /// Most refusals are a sentence: `{"detail": "…"}`, which `net.rs` hands over as its words.
    #[test]
    fn a_refusal_in_words_is_shown_in_those_words() {
        let fed = "one of this entry's accounts has a bank feed; find and link its payment instead";
        for body in [
            fed.to_string(),
            serde_json::json!({ "detail": fed }).to_string(),
        ] {
            let (sentence, details) = error_sentence(&NetError::Status(422, body));
            assert_eq!(
                sentence,
                "One of this entry's accounts has a bank feed; find and link its payment instead."
            );
            assert!(details.contains("422"));
        }
        // The framework's words for a route this server lacks are not an explanation.
        for (status, words) in [(404, "Not Found"), (405, "Method Not Allowed")] {
            assert_eq!(
                error_sentence(&NetError::Status(status, words.into())).0,
                status_sentence(status)
            );
        }
        assert_eq!(
            error_sentence(&NetError::Status(404, "schedule not found".into())).0,
            "Schedule not found."
        );
    }

    #[test]
    fn a_device_without_the_role_is_told_to_sign_in_again() {
        let refused = NetError::Status(
            403,
            r#"{"code":"browser_sign_in_required","message":"Use Purser's web app in a browser to approve this action."}"#.into(),
        );
        assert!(must_sign_in_again(&refused));
        let (sentence, _) = error_sentence(&refused);
        assert_eq!(sentence, SIGN_IN_AGAIN);
        assert!(sentence.contains("choose Allow") && !sentence.contains("web app"));
        assert!(offers_sign_in(&format!("It could not be read. {sentence}")));
        let notice = Notice::failed("x", "Could not load the settings.", &refused);
        assert_eq!(notice.words, SIGN_IN_AGAIN);

        // A member's refusal has no code and keeps its words.
        let member = NetError::Status(403, "requires scope: admin".into());
        assert!(!must_sign_in_again(&member));
        assert_eq!(
            error_sentence(&member).0,
            "Your account does not have permission for this. Ask an administrator."
        );
        let notice = Notice::failed("x", "Could not load the settings.", &member);
        assert_eq!(notice.words, "Could not load the settings.");
        assert!(notice.details.is_some());
    }

    #[test]
    fn a_bare_status_says_what_to_do() {
        let (s, d) = error_sentence(&NetError::Status(404, "GET /plaid".into()));
        assert_eq!(
            s,
            "This server does not offer this. It may run an older Purser release."
        );
        assert_eq!(d, "the server answered 404: GET /plaid");
        assert!(
            error_sentence(&NetError::Status(503, String::new()))
                .0
                .contains("Try again")
        );
    }

    #[test]
    fn no_answer_names_the_network() {
        let (s, _) = error_sentence(&NetError::Unreachable("connection refused".into()));
        assert!(s.starts_with("Purser could not reach your server."));
    }
}
