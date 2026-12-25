//! Public calls on the paired HTTPS origin. The server sets a browser
//! cookie during setup and reset. Revoke that session immediately and use ordinary
//! desktop sign-in for every privileged operation, including the key.
use super::Server;
use crate::auth::ConnectLink;
use reqwest::header::{COOKIE, HeaderMap, HeaderValue, SET_COOKIE};
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
struct Status {
    setup_needed: bool,
}

#[derive(Serialize)]
pub(crate) struct Admin {
    pub email: String,
    pub password: String,
    pub setup_code: String,
}

pub(crate) async fn needed(link: ConnectLink) -> Result<bool, ()> {
    let s = Server::new(&link).map_err(|_| ())?;
    let url = s.base.join("/auth/setup/status").map_err(|_| ())?;
    let status = s.client.get(url).send().await.map_err(|_| ())?;
    if status.status() != 200 {
        return Err(());
    }
    Ok(status.json::<Status>().await.map_err(|_| ())?.setup_needed)
}

fn session(headers: &HeaderMap) -> Option<HeaderValue> {
    for header in headers.get_all(SET_COOKIE) {
        let Some(pair) = header.to_str().ok().and_then(|s| s.split(';').next()) else {
            continue;
        };
        if pair
            .strip_prefix("purser_session=")
            .is_some_and(|v| !v.is_empty())
        {
            let mut secret = HeaderValue::from_str(pair).ok()?;
            secret.set_sensitive(true);
            return Some(secret);
        }
    }
    None
}

pub(crate) enum Created {
    New { revoked: bool },
    AlreadyConfigured,
}

pub(crate) async fn create(link: ConnectLink, admin: Admin) -> Result<Created, &'static str> {
    const FAILED: &str =
        "Could not confirm setup. Check your connection and the setup status before trying again.";
    let s = Server::new(&link).map_err(|_| FAILED)?;
    let url = s.base.join("/auth/setup").map_err(|_| FAILED)?;
    let request = s.client.post(url).json(&admin);
    drop(admin);
    let response = request.send().await.map_err(|_| FAILED)?;
    // Never display or log the body. Validation errors can echo the password or code.
    match response.status().as_u16() {
        201 => {}
        409 => return Ok(Created::AlreadyConfigured),
        403 => {
            return Err(
                "The server refused the setup code. Check the current code in the server log.",
            );
        }
        422 => return Err("Check the setup code, email address and password."),
        429 => return Err("Too many attempts. Wait before trying again."),
        _ => return Err(FAILED),
    }
    Ok(Created::New {
        revoked: revoke(&s, response).await,
    })
}

async fn revoke(s: &Server, response: reqwest::Response) -> bool {
    let Some(cookie) = session(response.headers()) else {
        return false;
    };
    drop(response);
    let Ok(target) = s.base.join("/auth/logout") else {
        return false;
    };
    s.client
        .post(target)
        .header(COOKIE, cookie)
        .send()
        .await
        .is_ok_and(|r| r.status().is_success() || r.status() == 401)
}

/// No Debug or Clone. Neither the reset code nor the new credential may
/// reach reports, the command line, URL, keyring or logged server errors.
#[derive(Serialize)]
pub(crate) struct ResetPassword {
    pub email: String,
    pub code: String,
    pub new_password: String,
}

impl ResetPassword {
    pub fn validate(&self, again: &str) -> Result<(), &'static str> {
        if self.email.is_empty() {
            return Err("Enter your email address.");
        }
        if self.code.is_empty() || self.code.chars().count() > 64 {
            return Err("Enter a valid one-time reset code.");
        }
        if !(8..=1024).contains(&self.new_password.chars().count()) {
            return Err("Use a password of 8 to 1,024 characters.");
        }
        if self.new_password != again {
            return Err("The two new passwords must match.");
        }
        Ok(())
    }
}

const RESET_UNCERTAIN: &str = "Could not confirm whether the password changed. Try signing in with your new password before using another code.";

fn reset_status(status: u16, headers: &HeaderMap) -> Result<(), String> {
    match status {
        200 => Ok(()),
        403 => {
            let refused = "The email and reset code did not match an active reset. Check both or request a new code.";
            Err(refused.into())
        }
        422 => Err("Check your email address, reset code and password length.".into()),
        429 => {
            let seconds = headers
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|h| h.to_str().ok())
                .and_then(|v| v.parse::<u64>().ok());
            Err(seconds
                .map(|s| format!("Too many attempts. Try again in {s} seconds."))
                .unwrap_or_else(|| "Too many attempts. Wait before trying again.".into()))
        }
        _ => Err(RESET_UNCERTAIN.into()),
    }
}

/// Success returns whether the temporary browser session was revoked.
pub(crate) async fn reset(link: ConnectLink, body: ResetPassword) -> Result<bool, String> {
    let server = Server::new(&link).map_err(|_| "Could not open the paired server securely.")?;
    let url = server
        .base
        .join("/auth/password/reset")
        .map_err(|_| "Invalid server address.")?;
    let request = server.client.post(url).json(&body);
    drop(body);
    let response = request.send().await.map_err(|_| RESET_UNCERTAIN)?;
    reset_status(response.status().as_u16(), response.headers())?;
    Ok(revoke(&server, response).await)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reset_request_preserves_password_spaces_and_requires_matching_confirmation() {
        let request = ResetPassword {
            email: "user@example.test".into(),
            code: "EXAMPLE".into(),
            new_password: " example ".into(),
        };
        assert!(request.validate("example").is_err());
        assert!(request.validate(" example ").is_ok());
        let body = serde_json::to_value(&request).unwrap();
        assert_eq!(body["new_password"], " example ");
        assert_eq!(body["code"], "EXAMPLE");
        assert_eq!(body.as_object().unwrap().len(), 3);
    }
    #[test]
    fn reset_throttle_only_displays_a_numeric_retry_delay() {
        let mut headers = HeaderMap::new();
        headers.insert(reqwest::header::RETRY_AFTER, HeaderValue::from_static("45"));
        assert!(
            reset_status(429, &headers)
                .unwrap_err()
                .contains("45 seconds")
        );
        headers.insert(
            reqwest::header::RETRY_AFTER,
            HeaderValue::from_static("echoed"),
        );
        assert!(!reset_status(429, &headers).unwrap_err().contains("echoed"));
        assert!(reset_status(403, &headers).is_err());
        assert!(reset_status(200, &headers).is_ok());
    }
    #[test]
    fn logout_discards_other_cookies_and_redacts_the_session() {
        let mut h = HeaderMap::new();
        h.append(SET_COOKIE, HeaderValue::from_static("unused=1; Path=/"));
        h.append(
            SET_COOKIE,
            HeaderValue::from_static("purser_session=; Max-Age=0"),
        );
        assert!(session(&h).is_none());
        h.append(
            SET_COOKIE,
            HeaderValue::from_static("purser_session=fixture; HttpOnly; Secure"),
        );
        let cookie = session(&h).unwrap();
        assert_eq!(cookie, "purser_session=fixture");
        assert!(cookie.is_sensitive());
        assert!(!format!("{cookie:?}").contains("fixture"));
    }
}
