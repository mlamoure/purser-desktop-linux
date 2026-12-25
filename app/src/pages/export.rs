//! Save server-produced reports without exposing their contents in errors or logs.
use crate::{
    grant::Grant,
    net::{NetError, NetResult},
};
use gpui::Context;
use std::sync::Arc;

pub(super) enum Outcome {
    Saved,
    Cancelled,
    WriteFailed(String),
    RequestFailed(NetError),
}
pub(super) fn start<T: 'static>(
    api: Arc<Grant>,
    url: String,
    name: &str,
    cx: &mut Context<T>,
    current: impl Fn(&T) -> bool + 'static,
    finish: impl FnOnce(&mut T, Outcome, &mut Context<T>) + 'static,
) {
    let dir = std::env::home_dir().unwrap_or_default();
    let picked = cx.prompt_for_new_path(&dir, Some(name));
    cx.spawn(async move |this, cx| {
        let result = match picked.await {
            Ok(Ok(Some(dest))) => {
                let rx = crate::net::spawn(async move { download(&api, &url).await });
                match rx.recv().await {
                    Ok(Ok(bytes)) => {
                        if !this.read_with(cx, |p, _| current(p)).unwrap_or(false) {
                            return;
                        }
                        let saved = cx
                            .background_executor()
                            .spawn(async move { save(&dest, &bytes) })
                            .await;
                        Ok(Some(saved))
                    }
                    Ok(Err(e)) => Err(e),
                    Err(e) => Err(NetError::Other(e.to_string())),
                }
            }
            Ok(Ok(None)) => Ok(None),
            _ => Ok(Some(Err("Unable to choose a file.".into()))),
        };

        this.update(cx, |page, cx| {
            if !current(page) {
                return;
            }
            let outcome = match result {
                Ok(Some(Ok(()))) => Outcome::Saved,
                Ok(Some(Err(msg))) => Outcome::WriteFailed(msg),
                Err(e) => Outcome::RequestFailed(e),
                Ok(None) => Outcome::Cancelled,
            };
            finish(page, outcome, cx);
            cx.notify()
        })
        .ok();
    })
    .detach();
}
async fn download(api: &Grant, url: &str) -> NetResult<Vec<u8>> {
    let (token, generation) = api.access().await?;
    let mut response = api.server.get_raw(&token, url, &[]).await?;
    if response.0 == 401 {
        let (token, _) = api.unauthorized(generation).await?;
        response = api.server.get_raw(&token, url, &[]).await?;
    }
    match response {
        (200, bytes) => Ok(bytes),
        (401, _) => Err(NetError::Unauthorized),
        (status, _) => Err(NetError::Status(status, String::new())),
    }
}
fn save(dest: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    use std::{fs::OpenOptions, io::Write, os::unix::fs::OpenOptionsExt};
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(dest)
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                "Choose a new filename to avoid overwriting an existing file."
            } else {
                "Unable to create the export file."
            }
            .to_string()
        })?;
    if file.write_all(bytes).and_then(|_| file.sync_all()).is_err() {
        let _ = std::fs::remove_file(dest);
        return Err("Unable to finish writing the export.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::save;
    use std::{fs, os::unix::fs::PermissionsExt};
    #[test]
    fn exports_are_private_and_do_not_replace_files() {
        let name = format!(
            "purser-export-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let path = std::env::temp_dir().join(name);
        save(&path, b"original").unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert!(save(&path, b"replacement").is_err());
        let bytes = fs::read(&path).unwrap();
        fs::remove_file(path).unwrap();
        assert_eq!(bytes, b"original");
        assert_eq!(mode & 0o077, 0);
    }
}
