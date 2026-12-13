//! An SFTP file browser on a logged-in SSH connection (russh-sftp).

use std::rc::Rc;

use js_sys::{Array, Function, Object, Promise, Reflect, Uint8Array};
use russh::ChannelMsg;
use russh_sftp::client::SftpSession;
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

    /// Write `data` to `path` (replacing a file that is there).
    pub fn upload(&self, path: String, data: Vec<u8>, on_progress: Option<Function>) -> Promise {
        let s = self.session.clone();
        future_to_promise(async move {
            let mut file = s.0.create(path).await.map_err(sftp_err)?;
            let total = Some(data.len() as u64);
            let mut done = 0usize;
            for chunk in data.chunks(CHUNK) {
                file.write_all(chunk).await.map_err(sftp_err)?;
                done += chunk.len();
                progress(&on_progress, done as u64, total);
            }
            file.shutdown().await.map_err(sftp_err)?;
            Ok(JsValue::UNDEFINED)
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

    /// End the SFTP channel (the SSH connection stays).
    pub fn close(&self) -> Promise {
        let s = self.session.clone();
        future_to_promise(async move {
            let _ = s.0.close().await;
            Ok(JsValue::UNDEFINED)
        })
    }
}
