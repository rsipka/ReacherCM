//! An SFTP file browser on a logged-in SSH connection (russh-sftp).

use std::rc::Rc;

use js_sys::{Array, Function, Object, Promise, Reflect, Uint8Array};
use russh::ChannelMsg;
use russh_sftp::client::error::Error as SftpError;
use russh_sftp::client::fs::File;
use russh_sftp::client::SftpSession;
use russh_sftp::protocol::{FileAttributes, OpenFlags, StatusCode};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::future_to_promise;

use crate::ws::OneThread;
use crate::{js_err, shared_handle, Shared};

/// Chunk size for downloads and uploads, and how often progress is reported.
const CHUNK: usize = 256 << 10;

/// SFTP on one SSH connection.
#[wasm_bindgen]
pub struct WebSftp {
    session: Rc<OneThread<SftpSession>>,
    _ssh: Shared,
}

pub(crate) async fn open(state: Shared) -> Result<WebSftp, JsValue> {
    let handle = shared_handle(&state)?;
    let channel = handle.0.channel_open_session().await.map_err(|e| js_err(format!("ssh: {e}")))?;
    drop(handle);
    let mut channel = channel;
    channel
        .request_subsystem(true, "sftp")
        .await
        .map_err(|e| js_err(format!("sftp: {e}")))?;
    // A server without SFTP says no here; without waiting, the first SFTP
    // request would only time out.
    loop {
        match channel.wait().await {
            Some(ChannelMsg::Success) => break,
            Some(ChannelMsg::Failure) | Some(ChannelMsg::Close) | Some(ChannelMsg::Eof) | None => {
                return Err(js_err("sftp_unavailable"));
            }
            Some(_) => {}
        }
    }
    let session = SftpSession::new(OneThread(channel.into_stream()))
        .await
        .map_err(|e| js_err(format!("sftp: {e}")))?;
    Ok(WebSftp { session: Rc::new(OneThread(session)), _ssh: state })
}

fn is_status(e: &SftpError, code: StatusCode) -> bool {
    matches!(e, SftpError::Status(s) if s.status_code == code)
}

/// A short hidden name in `path`'s folder for a file on its way in (or
/// out): `/dir/.reachercm-1a2b3c4d5e6f7a8b.part`. Independent of the file's
/// own name, so a name already at the server's length limit still works.
fn staging_path(path: &str, ending: &str) -> String {
    let dir = path.rfind('/').map_or("", |at| &path[..=at]);
    let tag: u64 = rand::random();
    format!("{dir}.reachercm-{tag:016x}.{ending}")
}

const S_IFMT: u32 = 0o170000;
const S_IFREG: u32 = 0o100000;
const S_IFLNK: u32 = 0o120000;

/// The type bits of an entry's mode, when the server sent them.
fn file_kind(meta: &FileAttributes) -> Option<u32> {
    meta.permissions.map(|p| p & S_IFMT).filter(|&k| k != 0)
}

fn not_a_file(path: &str) -> JsValue {
    js_err(format!("sftp: {path}: what is there is not a plain file (or the server does not say), so it was left alone and nothing was changed"))
}

async fn write_all(file: &mut File, data: &[u8], on_progress: &Option<Function>) -> Result<(), JsValue> {
    let total = Some(data.len() as u64);
    let mut done = 0usize;
    for chunk in data.chunks(CHUNK) {
        file.write_all(chunk).await.map_err(sftp_err)?;
        done += chunk.len();
        progress(on_progress, done as u64, total);
    }
    Ok(())
}

/// Put the written file `staged` in the place of `path`: atomically where
/// the server has posix-rename; elsewhere the old file steps aside first
/// and comes back if the new one cannot take its place.
async fn publish(s: &SftpSession, staged: &str, path: &str, replaces: bool) -> Result<(), JsValue> {
    if !replaces {
        return s.rename(staged, path).await.map_err(sftp_err);
    }
    match s.posix_rename(staged, path).await {
        Ok(true) => return Ok(()),
        Ok(false) => {}
        Err(e) if is_status(&e, StatusCode::OpUnsupported) => {}
        Err(e) => return Err(sftp_err(e)),
    }
    // Only a confirmed regular file steps aside, checked again now
    // (something else may have taken the name during the upload, or the
    // server may not say what it is).
    let now = s.symlink_metadata(path).await.map_err(sftp_err)?;
    if file_kind(&now) != Some(S_IFREG) {
        return Err(not_a_file(path));
    }
    let aside = staging_path(path, "old");
    s.rename(path, aside.as_str()).await.map_err(sftp_err)?;
    if let Err(e) = s.rename(staged, path).await {
        if let Err(back) = s.rename(aside.as_str(), path).await {
            return Err(js_err(format!(
                "sftp: {e}; the original file is now at {aside} and could not be moved back ({back}): rename it to {path} to restore it"
            )));
        }
        return Err(sftp_err(e));
    }
    let _ = s.remove_file(aside).await;
    Ok(())
}

fn sftp_err(e: impl std::fmt::Display) -> JsValue {
    js_err(format!("sftp: {e}"))
}

fn set(obj: &Object, key: &str, value: JsValue) {
    let _ = Reflect::set(obj, &key.into(), &value);
}

fn progress(on_progress: &Option<Function>, done: u64, total: Option<u64>) {
    if let Some(f) = on_progress {
        let total = total.map(|t| JsValue::from(t as f64)).unwrap_or(JsValue::NULL);
        let _ = f.call2(&JsValue::NULL, &JsValue::from(done as f64), &total);
    }
}

#[wasm_bindgen]
impl WebSftp {
    /// The absolute form of `path` (`.` gives the home folder).
    pub fn realpath(&self, path: String) -> Promise {
        let s = self.session.clone();
        future_to_promise(async move { Ok(s.0.canonicalize(path).await.map_err(sftp_err)?.into()) })
    }

    /// A folder's entries: `{ name, dir, link, size, mtime, permissions }`
    /// (`mtime` in seconds), without `.` and `..`.
    pub fn list(&self, path: String) -> Promise {
        let s = self.session.clone();
        future_to_promise(async move {
            let entries = s.0.read_dir(path).await.map_err(sftp_err)?;
            let out = Array::new();
            for entry in entries {
                let name = entry.file_name();
                if name == "." || name == ".." {
                    continue;
                }
                let meta = entry.metadata();
                let obj = Object::new();
                set(&obj, "name", name.into());
                set(&obj, "dir", meta.is_dir().into());
                set(&obj, "link", meta.is_symlink().into());
                set(&obj, "size", (meta.size.unwrap_or(0) as f64).into());
                set(&obj, "mtime", meta.mtime.map(JsValue::from).unwrap_or(JsValue::NULL));
                set(&obj, "permissions", meta.permissions.map(JsValue::from).unwrap_or(JsValue::NULL));
                out.push(&obj);
            }
            Ok(out.into())
        })
    }

    /// Whether `path` is a folder (following links).
    #[wasm_bindgen(js_name = isDir)]
    pub fn is_dir(&self, path: String) -> Promise {
        let s = self.session.clone();
        future_to_promise(async move { Ok(s.0.metadata(path).await.map_err(sftp_err)?.is_dir().into()) })
    }

    /// A file's contents. `onProgress(done, total)` is called as it arrives.
    pub fn download(&self, path: String, on_progress: Option<Function>) -> Promise {
        let s = self.session.clone();
        future_to_promise(async move {
            let mut file = s.0.open(path).await.map_err(sftp_err)?;
            let total = file.metadata().await.ok().and_then(|m| m.size);
            let mut data = Vec::with_capacity(total.unwrap_or(0).min(64 << 20) as usize);
            let mut buf = vec![0u8; CHUNK];
            loop {
                let n = file.read(&mut buf).await.map_err(sftp_err)?;
                if n == 0 {
                    break;
                }
                data.extend_from_slice(&buf[..n]);
                progress(&on_progress, data.len() as u64, total);
            }
            let _ = file.close().await;
            Ok(Uint8Array::from(&data[..]).into())
        })
    }

    /// Write `data` to `path` (replacing a file that is there). The data
    /// goes to a hidden file beside it first, which takes its place only
    /// once complete, so a failed upload leaves the old file as it was
    /// (as the app's own uploads do).
    pub fn upload(&self, path: String, data: Vec<u8>, on_progress: Option<Function>) -> Promise {
        let s = self.session.clone();
        future_to_promise(async move {
            let existing = match s.0.symlink_metadata(path.clone()).await {
                Ok(meta) => Some(meta),
                Err(e) if is_status(&e, StatusCode::NoSuchFile) => None,
                Err(e) => return Err(sftp_err(e)),
            };
            if existing.as_ref().and_then(file_kind).is_some_and(|k| k != S_IFREG && k != S_IFLNK) {
                // A folder (or a device...) of that name is never moved aside.
                return Err(not_a_file(&path));
            }
            if existing.as_ref().and_then(file_kind) == Some(S_IFLNK) {
                // A link is written through, so it stays a link; only onto a file.
                let target = s.0.metadata(path.clone()).await.map_err(sftp_err)?;
                if file_kind(&target).is_some_and(|k| k != S_IFREG) {
                    return Err(not_a_file(&path));
                }
                let mut file = s.0.create(path).await.map_err(sftp_err)?;
                write_all(&mut file, &data, &on_progress).await?;
                file.shutdown().await.map_err(sftp_err)?;
                return Ok(JsValue::UNDEFINED);
            }
            let staged = staging_path(&path, "part");
            let mut attrs = FileAttributes::empty();
            attrs.permissions = existing.as_ref().and_then(|m| m.permissions).map(|p| p & 0o7777);
            let mut file = s
                .0
                .open_with_flags_and_attributes(
                    staged.clone(),
                    OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE,
                    attrs,
                )
                .await
                .map_err(sftp_err)?;
            let written = match write_all(&mut file, &data, &on_progress).await {
                Ok(()) => file.shutdown().await.map_err(sftp_err),
                Err(e) => {
                    let _ = file.shutdown().await;
                    Err(e)
                }
            };
            let result = match written {
                Ok(()) => publish(&s.0, &staged, &path, existing.is_some()).await,
                Err(e) => Err(e),
            };
            if result.is_err() {
                let _ = s.0.remove_file(staged).await;
            }
            result.map(|()| JsValue::UNDEFINED)
        })
    }

    /// Write `data` to `path` only if nothing is there, also at the moment
    /// it is put in place: the data goes to a hidden file beside it, which
    /// is then renamed with SFTP's plain rename, which never replaces an
    /// existing name. Fails with `exists` when something took the name.
    pub fn create(&self, path: String, data: Vec<u8>, on_progress: Option<Function>) -> Promise {
        let s = self.session.clone();
        future_to_promise(async move {
            match s.0.symlink_metadata(path.clone()).await {
                Ok(_) => return Err(js_err("exists")),
                Err(e) if is_status(&e, StatusCode::NoSuchFile) => {}
                Err(e) => return Err(sftp_err(e)),
            }
            let staged = staging_path(&path, "part");
            let mut file = s
                .0
                .open_with_flags_and_attributes(
                    staged.clone(),
                    OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE,
                    FileAttributes::empty(),
                )
                .await
                .map_err(sftp_err)?;
            let written = match write_all(&mut file, &data, &on_progress).await {
                Ok(()) => file.shutdown().await.map_err(sftp_err),
                Err(e) => {
                    let _ = file.shutdown().await;
                    Err(e)
                }
            };
            let result = match written {
                Ok(()) => match s.0.rename(staged.clone(), path.clone()).await {
                    Ok(()) => Ok(()),
                    // Something took the name meanwhile: say so, untouched.
                    Err(e) => match s.0.symlink_metadata(path).await {
                        Ok(_) => Err(js_err("exists")),
                        Err(_) => Err(sftp_err(e)),
                    },
                },
                Err(e) => Err(e),
            };
            if result.is_err() {
                let _ = s.0.remove_file(staged).await;
            }
            result.map(|()| JsValue::UNDEFINED)
        })
    }

    pub fn mkdir(&self, path: String) -> Promise {
        let s = self.session.clone();
        future_to_promise(async move {
            s.0.create_dir(path).await.map_err(sftp_err)?;
            Ok(JsValue::UNDEFINED)
        })
    }

    /// Delete a file, or an empty folder when `dir` is true.
    pub fn remove(&self, path: String, dir: bool) -> Promise {
        let s = self.session.clone();
        future_to_promise(async move {
            if dir {
                s.0.remove_dir(path).await.map_err(sftp_err)?;
            } else {
                s.0.remove_file(path).await.map_err(sftp_err)?;
            }
            Ok(JsValue::UNDEFINED)
        })
    }

    pub fn rename(&self, from: String, to: String) -> Promise {
        let s = self.session.clone();
        future_to_promise(async move {
            s.0.rename(from, to).await.map_err(sftp_err)?;
            Ok(JsValue::UNDEFINED)
        })
    }

    /// Move `from` onto `to`, replacing the plain file there (a move or
    /// rename the person confirmed would overwrite): atomically where the
    /// server has posix-rename, else the old file steps aside first and
    /// comes back if `from` cannot take its place. Never a folder.
    pub fn replace(&self, from: String, to: String) -> Promise {
        let s = self.session.clone();
        future_to_promise(async move {
            let there = match s.0.symlink_metadata(to.clone()).await {
                Ok(meta) => Some(meta),
                Err(e) if is_status(&e, StatusCode::NoSuchFile) => None,
                Err(e) => return Err(sftp_err(e)),
            };
            if there.as_ref().and_then(file_kind).is_some_and(|k| k != S_IFREG && k != S_IFLNK) {
                return Err(not_a_file(&to));
            }
            publish(&s.0, &from, &to, there.is_some()).await?;
            Ok(JsValue::UNDEFINED)
        })
    }

    /// `{ dir, link, size, mtime }` of `path` (the link itself, not where
    /// it points), or null when nothing is there.
    pub fn stat(&self, path: String) -> Promise {
        let s = self.session.clone();
        future_to_promise(async move {
            let meta = match s.0.symlink_metadata(path).await {
                Ok(meta) => meta,
                Err(e) if is_status(&e, StatusCode::NoSuchFile) => return Ok(JsValue::NULL),
                Err(e) => return Err(sftp_err(e)),
            };
            let obj = Object::new();
            set(&obj, "dir", meta.is_dir().into());
            set(&obj, "link", meta.is_symlink().into());
            set(&obj, "size", (meta.size.unwrap_or(0) as f64).into());
            set(&obj, "mtime", meta.mtime.map(JsValue::from).unwrap_or(JsValue::NULL));
            Ok(obj.into())
        })
    }

    /// End the SFTP channel (the SSH connection stays).
    pub fn close(&self) -> Promise {
        let s = self.session.clone();
        future_to_promise(async move {
            let _ = s.0.close().await;
            Ok(JsValue::UNDEFINED)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staged_names_are_short_and_beside_the_target() {
        let long = format!("/srv/{}", "x".repeat(255));
        let p = staging_path(&long, "part");
        assert!(p.starts_with("/srv/.reachercm-") && p.ends_with(".part"), "{p}");
        assert_eq!(p.len(), "/srv/.reachercm-0123456789abcdef.part".len());
    }

    #[test]
    fn only_files_and_links_are_replaced() {
        let kind = |mode: Option<u32>| {
            let mut a = FileAttributes::empty();
            a.permissions = mode;
            file_kind(&a)
        };
        assert_eq!(kind(Some(0o100644)), Some(S_IFREG));
        assert_eq!(kind(Some(0o120777)), Some(S_IFLNK));
        assert!(kind(Some(0o040755)).is_some_and(|k| k != S_IFREG && k != S_IFLNK));
        assert_eq!(kind(Some(0o644)), None, "no type bits: treated as a file");
        assert_eq!(kind(None), None);
    }
}
