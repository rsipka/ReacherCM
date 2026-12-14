//! Reading and writing whole files over SFTP with many requests in flight.
//!
//! One request at a time waits a round trip per chunk; on a link with 50 ms
//! of latency that caps a 32 KiB chunk at 640 KiB/s. Keeping enough requests
//! in flight to fill the channel's window takes the latency out.
//!
//! Based on `read_remote_pipelined` / `write_remote_pipelined` from ReachQ
//! (github.com/CPTProgrammer/ReachQ, MIT), commit f3d9424, with these
//! changes: chunks come back in file order, so a download writes straight
//! through and a drag can stream; a read that returns less than was asked
//! (which the protocol allows, and some servers do) fetches the rest instead
//! of leaving a hole of zeros in the file; and downloads can be cancelled.

use std::collections::VecDeque;

use russh_sftp::client::error::Error as SftpError;
use russh_sftp::protocol::{FileAttributes, OpenFlags, SftpHandle, StatusCode};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::backend::SftpProtocol;
use super::transfer::TransferError;

/// What an SFTP failure says, in the words the server used where it gave
/// any: "/root/x: Permission denied".
pub(crate) fn describe(path: &str, error: &SftpError) -> String {
    match error {
        SftpError::Status(status) => {
            let said = status.error_message.trim();
            if said.is_empty() {
                format!("{path}: {}", status.status_code)
            } else {
                format!("{path}: {said}")
            }
        }
        SftpError::Timeout => "The server did not answer in time".to_string(),
        other => other.to_string(),
    }
}

pub(crate) fn is_status(error: &SftpError, code: StatusCode) -> bool {
    matches!(error, SftpError::Status(s) if s.status_code == code)
}

fn failure(path: &str, error: SftpError) -> TransferError {
    TransferError::Remote(describe(path, &error))
}

fn task_failure(e: tokio::task::JoinError) -> TransferError {
    TransferError::IoError(format!("Transfer task ended: {e}"))
}

/// Read the remote file at `path`, `size` bytes of it, handing the data to
/// `sink` in file order. Returns how many bytes there were, which is fewer
/// than `size` if the file shrank while it was being read.
pub(crate) async fn read_file(
    proto: &SftpProtocol,
    path: &str,
    size: u64,
    cancel: &CancellationToken,
    mut sink: impl FnMut(&[u8]) -> Result<(), TransferError>,
    mut progress: impl FnMut(u64),
) -> Result<u64, TransferError> {
    let handle = proto
        .session
        .open(path, OpenFlags::READ, FileAttributes::empty())
        .await
        .map_err(|e| failure(path, e))?
        .handle;
    let result = read_open(proto, path, &handle, size, cancel, &mut sink, &mut progress).await;
    let _ = proto.session.close(handle).await;
    result
}

type ReadTask = JoinHandle<Result<Vec<u8>, SftpError>>;

fn spawn_read(proto: &SftpProtocol, handle: &SftpHandle, offset: u64, len: u32) -> ReadTask {
    let session = proto.session.clone();
    let handle = handle.clone();
    tokio::spawn(async move {
        match session.read(handle, offset, len).await {
            Ok(data) => Ok(data.data),
            // Past the end: the file is shorter than it was.
            Err(e) if is_status(&e, StatusCode::Eof) => Ok(Vec::new()),
            Err(e) => Err(e),
        }
    })
}

async fn read_open(
    proto: &SftpProtocol,
    path: &str,
    handle: &SftpHandle,
    size: u64,
    cancel: &CancellationToken,
    sink: &mut impl FnMut(&[u8]) -> Result<(), TransferError>,
    progress: &mut impl FnMut(u64),
) -> Result<u64, TransferError> {
    let chunk = u64::from(proto.read_len);
    let depth = SftpProtocol::depth(proto.read_len);
    let mut queue: VecDeque<(u64, u32, ReadTask)> = VecDeque::new();
    let mut next = 0u64;
    let mut done = 0u64;

    let outcome = 'reading: loop {
        while next < size && queue.len() < depth {
            let len = chunk.min(size - next) as u32;
            queue.push_back((next, len, spawn_read(proto, handle, next, len)));
            next += u64::from(len);
        }
        let Some((offset, len, mut task)) = queue.pop_front() else {
            break Ok(done);
        };
        let data = tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                task.abort();
                break Err(TransferError::Cancelled);
            }
            r = &mut task => r,
        };
        let data = match data {
            Ok(Ok(data)) => data,
            Ok(Err(e)) => break Err(failure(path, e)),
            Err(e) => break Err(task_failure(e)),
        };

        // A read may return less than was asked; the rest of this request's
        // range is fetched before going on, so nothing is skipped.
        let mut got = 0u64;
        let mut piece = data;
        loop {
            if piece.is_empty() {
                // The file ended early.
                break 'reading Ok(done);
            }
            if got + piece.len() as u64 > u64::from(len) {
                break 'reading Err(TransferError::IoError(
                    "The server sent more than was asked for".to_string(),
                ));
            }
            if let Err(e) = sink(&piece) {
                break 'reading Err(e);
            }
            got += piece.len() as u64;
            done += piece.len() as u64;
            if got == u64::from(len) {
                break;
            }
            let rest = (u64::from(len) - got) as u32;
            piece = match spawn_read(proto, handle, offset + got, rest).await {
                Ok(Ok(data)) => data,
                Ok(Err(e)) => break 'reading Err(failure(path, e)),
                Err(e) => break 'reading Err(task_failure(e)),
            };
        }
        progress(done);
    };

    for (_, _, task) in queue {
        task.abort();
    }
    outcome
}

/// Write a remote file at `path` from `next_chunk`, which hands out the
/// data in order, at most the given number of bytes at a time, and `None`
/// at the end. Returns how many bytes were written.
///
/// The data goes to a hidden file next to `path` first and takes its place
/// only once all of it is written and the file closed, so a dropped
/// connection, a full disk or a failed write leaves a file that was there
/// as it was. The swap is atomic where the server has
/// `posix-rename@openssh.com` (OpenSSH, also on Windows); elsewhere the old
/// file is moved aside, the new one put in its place and the old one
/// deleted, and put back if the new one cannot take its place. A link at
/// `path` is written through, as before, so the link stays.
pub(crate) async fn write_file(
    proto: &SftpProtocol,
    path: &str,
    mut next_chunk: impl FnMut(usize) -> Result<Option<Vec<u8>>, TransferError>,
    mut progress: impl FnMut(u64),
) -> Result<u64, TransferError> {
    let existing = match proto.session.lstat(path).await {
        Ok(attrs) => Some(attrs.attrs),
        Err(e) if is_status(&e, StatusCode::NoSuchFile) => None,
        Err(e) => return Err(failure(path, e)),
    };
    if let Some(attrs) = &existing {
        if file_kind(attrs) == Some(S_IFLNK) {
            // Written through, so the link stays; only onto a file.
            let target = proto.session.stat(path).await.map_err(|e| failure(path, e))?.attrs;
            if file_kind(&target).is_some_and(|k| k != S_IFREG) {
                return Err(not_a_file(path));
            }
            return write_in_place(proto, path, &mut next_chunk, &mut progress).await;
        }
        if file_kind(attrs).is_some_and(|k| k != S_IFREG) {
            // A folder (or a device...) of that name is never moved aside.
            return Err(not_a_file(path));
        }
    }

    let staged = staging_path(path, "part");
    // The new file takes the old one's permissions (not its owner: a file
    // put in place belongs to the account that wrote it).
    let mut attrs = FileAttributes::empty();
    attrs.permissions = existing.as_ref().and_then(|a| a.permissions).map(|p| p & 0o7777);
    let handle = proto
        .session
        .open(&staged, OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE, attrs)
        .await
        .map_err(|e| failure(path, e))?
        .handle;
    let result = write_open(proto, path, &handle, &mut next_chunk, &mut progress).await;
    // Some servers only report a failed write (a full disk) when the file
    // is closed, so a close that fails fails the write.
    let closed = proto.session.close(handle).await;
    let done = match (result, closed) {
        (Ok(done), Ok(_)) => done,
        (Ok(_), Err(e)) => {
            let _ = proto.session.remove(staged.as_str()).await;
            return Err(failure(path, e));
        }
        (Err(e), _) => {
            let _ = proto.session.remove(staged.as_str()).await;
            return Err(e);
        }
    };
    if let Err(e) = publish(proto, &staged, path, existing.is_some()).await {
        let _ = proto.session.remove(staged.as_str()).await;
        return Err(e);
    }
    Ok(done)
}

const S_IFMT: u32 = 0o170000;
const S_IFREG: u32 = 0o100000;
const S_IFLNK: u32 = 0o120000;

/// The type bits of an entry's mode, when the server sent them.
fn file_kind(attrs: &FileAttributes) -> Option<u32> {
    attrs.permissions.map(|p| p & S_IFMT).filter(|&k| k != 0)
}

fn not_a_file(path: &str) -> TransferError {
    TransferError::Remote(format!("{path}: what is there is not a plain file (or the server does not say), so it was left alone and nothing was changed"))
}

/// Put the written file `staged` in the place of `path`.
async fn publish(proto: &SftpProtocol, staged: &str, path: &str, replaces: bool) -> Result<(), TransferError> {
    if !replaces {
        return proto.session.rename(staged, path).await.map(|_| ()).map_err(|e| failure(path, e));
    }
    if proto.posix_rename {
        match proto.session.posix_rename(staged, path).await {
            Ok(_) => return Ok(()),
            Err(e) if is_status(&e, StatusCode::OpUnsupported) => {}
            Err(e) => return Err(failure(path, e)),
        }
    }
    // Plain SFTP renames refuse to replace a file: the old one steps aside
    // first and comes back if the new one cannot take its place. Only a
    // confirmed regular file, checked again now (something else may have
    // taken the name during the upload, or the server may not say what it is).
    let now = proto.session.lstat(path).await.map_err(|e| failure(path, e))?.attrs;
    if file_kind(&now) != Some(S_IFREG) {
        return Err(not_a_file(path));
    }
    let aside = staging_path(path, "old");
    proto.session.rename(path, aside.as_str()).await.map_err(|e| failure(path, e))?;
    if let Err(e) = proto.session.rename(staged, path).await {
        if let Err(back) = proto.session.rename(aside.as_str(), path).await {
            return Err(TransferError::Remote(format!(
                "{}; the original file is now at {aside} and could not be moved back ({}): rename it to {path} to restore it",
                describe(path, &e),
                describe(&aside, &back)
            )));
        }
        return Err(failure(path, e));
    }
    let _ = proto.session.remove(aside.as_str()).await;
    Ok(())
}

/// A short hidden name in `path`'s folder for a file on its way in (or
/// out): `/dir/.reachercm-1a2b3c4d5e6f7a8b.part`. Independent of the file's
/// own name, so a name already at the server's length limit still works.
pub(crate) fn staging_path(path: &str, ending: &str) -> String {
    let dir = path.rfind('/').map_or("", |at| &path[..=at]);
    let tag = &uuid::Uuid::new_v4().simple().to_string()[..16];
    format!("{dir}.reachercm-{tag}.{ending}")
}

/// Write through `path` itself (a link to a file elsewhere).
async fn write_in_place(
    proto: &SftpProtocol,
    path: &str,
    next_chunk: &mut impl FnMut(usize) -> Result<Option<Vec<u8>>, TransferError>,
    progress: &mut impl FnMut(u64),
) -> Result<u64, TransferError> {
    let handle = proto
        .session
        .open(path, OpenFlags::CREATE | OpenFlags::TRUNCATE | OpenFlags::WRITE, FileAttributes::empty())
        .await
        .map_err(|e| failure(path, e))?
        .handle;
    let result = write_open(proto, path, &handle, next_chunk, progress).await;
    let closed = proto.session.close(handle).await;
    match (result, closed) {
        (Ok(done), Ok(_)) => Ok(done),
        (Ok(_), Err(e)) => Err(failure(path, e)),
        (Err(e), _) => Err(e),
    }
}

async fn write_open(
    proto: &SftpProtocol,
    path: &str,
    handle: &SftpHandle,
    next_chunk: &mut impl FnMut(usize) -> Result<Option<Vec<u8>>, TransferError>,
    progress: &mut impl FnMut(u64),
) -> Result<u64, TransferError> {
    let max_len = proto.write_len as usize;
    let depth = SftpProtocol::depth(proto.write_len);
    let mut queue: VecDeque<(u64, JoinHandle<Result<(), SftpError>>)> = VecDeque::new();
    let mut offset = 0u64;
    let mut done = 0u64;
    let mut at_end = false;

    let outcome = loop {
        while !at_end && queue.len() < depth {
            match next_chunk(max_len) {
                Ok(Some(data)) => {
                    let len = data.len() as u64;
                    let session = proto.session.clone();
                    let handle = handle.clone();
                    let at = offset;
                    queue.push_back((
                        len,
                        tokio::spawn(async move { session.write(handle, at, data).await.map(|_| ()) }),
                    ));
                    offset += len;
                }
                Ok(None) => at_end = true,
                Err(e) => {
                    // What is in flight is abandoned below.
                    for (_, task) in queue.drain(..) {
                        task.abort();
                    }
                    return Err(e);
                }
            }
        }
        let Some((len, task)) = queue.pop_front() else {
            break Ok(done);
        };
        match task.await {
            Ok(Ok(())) => {
                done += len;
                progress(done);
            }
            Ok(Err(e)) => break Err(failure(path, e)),
            Err(e) => break Err(task_failure(e)),
        }
    };

    for (_, task) in queue {
        task.abort();
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    use russh_sftp::client::rawsession::RawSftpSession;
    use russh_sftp::protocol::{Attrs, Data, Handle, Packet, Status, Version};
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    type Files = Arc<Mutex<HashMap<String, Vec<u8>>>>;

    /// An SFTP server keeping its files in memory, that answers a read with
    /// at most `max_read` bytes, as the protocol allows. `fail_write_after`
    /// makes writes fail once a file holds that many bytes (a full disk or a
    /// dropped link); `fail_rename_onto` refuses to put a staged file there.
    #[derive(Default)]
    struct Server {
        files: Files,
        handles: HashMap<Vec<u8>, String>,
        max_read: usize,
        posix_rename: bool,
        fail_write_after: Option<usize>,
        fail_rename_onto: Option<String>,
        /// Moving the old file back fails too.
        fail_restore: bool,
        dirs: Vec<String>,
        /// lstat gives no file type (permissions without type bits).
        untyped: bool,
    }

    fn ok(id: u32) -> Status {
        Status {
            id,
            status_code: StatusCode::Ok,
            error_message: "Ok".to_string(),
            language_tag: "en-US".to_string(),
        }
    }

    impl Server {
        fn path(&self, handle: &SftpHandle) -> Result<String, StatusCode> {
            self.handles.get(handle.as_bytes()).cloned().ok_or(StatusCode::Failure)
        }

        fn rename(&mut self, from: &str, to: &str, replace: bool) -> Result<(), StatusCode> {
            if self.fail_rename_onto.as_deref() == Some(to) && (from.ends_with(".part") || self.fail_restore) {
                return Err(StatusCode::PermissionDenied);
            }
            let mut files = self.files.lock().unwrap();
            if !replace && files.contains_key(to) {
                return Err(StatusCode::Failure);
            }
            let data = files.remove(from).ok_or(StatusCode::NoSuchFile)?;
            files.insert(to.to_string(), data);
            Ok(())
        }
    }

    impl russh_sftp::server::Handler for Server {
        type Error = StatusCode;

        fn unimplemented(&self) -> Self::Error {
            StatusCode::OpUnsupported
        }

        async fn init(&mut self, _: u32, _: HashMap<String, String>) -> Result<Version, Self::Error> {
            let mut version = Version::new();
            if self.posix_rename {
                version.extensions.insert("posix-rename@openssh.com".into(), "1".into());
            }
            Ok(version)
        }

        async fn open(&mut self, id: u32, path: String, flags: OpenFlags, _: FileAttributes) -> Result<Handle, Self::Error> {
            let mut files = self.files.lock().unwrap();
            let exists = files.contains_key(&path);
            if flags.contains(OpenFlags::EXCLUDE) && exists {
                return Err(StatusCode::Failure);
            }
            if !exists && !flags.contains(OpenFlags::CREATE) {
                return Err(StatusCode::NoSuchFile);
            }
            let file = files.entry(path.clone()).or_default();
            if flags.contains(OpenFlags::TRUNCATE) {
                file.clear();
            }
            drop(files);
            let handle = format!("h{}", self.handles.len());
            self.handles.insert(handle.clone().into_bytes(), path);
            Ok(Handle { id, handle: handle.into() })
        }

        async fn close(&mut self, id: u32, handle: SftpHandle) -> Result<Status, Self::Error> {
            self.handles.remove(handle.as_bytes());
            Ok(ok(id))
        }

        async fn lstat(&mut self, id: u32, path: String) -> Result<Attrs, Self::Error> {
            if self.dirs.contains(&path) {
                let mut attrs = FileAttributes::empty();
                attrs.permissions = Some(0o040755);
                return Ok(Attrs { id, attrs });
            }
            let files = self.files.lock().unwrap();
            let file = files.get(&path).ok_or(StatusCode::NoSuchFile)?;
            let mut attrs = FileAttributes::empty();
            attrs.size = Some(file.len() as u64);
            attrs.permissions = Some(if self.untyped { 0o644 } else { 0o100644 });
            Ok(Attrs { id, attrs })
        }

        async fn read(&mut self, id: u32, handle: SftpHandle, offset: u64, len: u32) -> Result<Data, Self::Error> {
            let path = self.path(&handle)?;
            let files = self.files.lock().unwrap();
            let data = files.get(&path).ok_or(StatusCode::NoSuchFile)?;
            let start = offset as usize;
            if start >= data.len() {
                return Err(StatusCode::Eof);
            }
            let end = data.len().min(start + (len as usize).min(self.max_read));
            Ok(Data { id, data: data[start..end].to_vec() })
        }

        async fn write(&mut self, id: u32, handle: SftpHandle, offset: u64, chunk: Vec<u8>) -> Result<Status, Self::Error> {
            let path = self.path(&handle)?;
            let mut files = self.files.lock().unwrap();
            let data = files.get_mut(&path).ok_or(StatusCode::NoSuchFile)?;
            let end = offset as usize + chunk.len();
            if self.fail_write_after.is_some_and(|limit| end > limit) {
                return Err(StatusCode::Failure);
            }
            if data.len() < end {
                data.resize(end, 0);
            }
            data[offset as usize..end].copy_from_slice(&chunk);
            Ok(ok(id))
        }

        async fn remove(&mut self, id: u32, path: String) -> Result<Status, Self::Error> {
            self.files.lock().unwrap().remove(&path).ok_or(StatusCode::NoSuchFile)?;
            Ok(ok(id))
        }

        async fn rename(&mut self, id: u32, from: String, to: String) -> Result<Status, Self::Error> {
            self.rename(&from, &to, false)?;
            Ok(ok(id))
        }

        async fn extended(&mut self, id: u32, request: String, data: Vec<u8>) -> Result<Packet, Self::Error> {
            if request != "posix-rename@openssh.com" || !self.posix_rename {
                return Err(StatusCode::OpUnsupported);
            }
            let mut at = 0;
            let mut field = || {
                let len = u32::from_be_bytes(data[at..at + 4].try_into().unwrap()) as usize;
                let out = String::from_utf8(data[at + 4..at + 4 + len].to_vec()).unwrap();
                at += 4 + len;
                out
            };
            let (from, to) = (field(), field());
            self.rename(&from, &to, true)?;
            Ok(Packet::Status(ok(id)))
        }
    }

    async fn start(server: Server) -> (SftpProtocol, Files) {
        let (client, end) = tokio::io::duplex(1 << 20);
        let files = server.files.clone();
        let posix_rename = server.posix_rename;
        russh_sftp::server::run(end, server).await;
        let session = RawSftpSession::new(client);
        session.init().await.unwrap();
        (SftpProtocol { session: Arc::new(session), read_len: 32 * 1024, write_len: 32 * 1024, posix_rename }, files)
    }

    async fn serve(content: Vec<u8>, max_read: usize) -> (SftpProtocol, Files) {
        let files: Files = Arc::new(Mutex::new(HashMap::from([("/f".to_string(), content)])));
        start(Server { files, max_read, ..Default::default() }).await
    }

    fn chunks(content: &[u8]) -> impl FnMut(usize) -> Result<Option<Vec<u8>>, TransferError> + '_ {
        let mut rest = content;
        move |max: usize| {
            let (now, later) = rest.split_at(max.min(rest.len()));
            rest = later;
            Ok((!now.is_empty()).then(|| now.to_vec()))
        }
    }

    /// Every file the server holds, by path.
    fn listing(files: &Files) -> Vec<String> {
        let mut out: Vec<String> = files.lock().unwrap().keys().cloned().collect();
        out.sort();
        out
    }

    fn pattern(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i * 7 + i / 251) as u8).collect()
    }

    async fn read_all(proto: &SftpProtocol, size: u64) -> Vec<u8> {
        let mut out = Vec::new();
        let n = read_file(proto, "/f", size, &CancellationToken::new(), |d| { out.extend_from_slice(d); Ok(()) }, |_| {})
            .await
            .unwrap();
        assert_eq!(n as usize, out.len());
        out
    }

    #[tokio::test]
    async fn replacement_download_preserves_original_until_success() {
        use crate::sftp::transfer::download_sftp_contents;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("report");
        std::fs::write(&path, b"original").unwrap();
        let data = pattern(800_000);
        let (proto, _) = serve(data.clone(), usize::MAX).await;
        let cancel = CancellationToken::new();
        let result = download_sftp_contents(&proto, "/f", &crate::sftp::local_download::DownloadTarget::Chosen(path.clone()), Some(data.len() as u64), &cancel, |_| {
            assert_eq!(std::fs::read(&path).unwrap(), b"original");
            cancel.cancel();
        }).await;
        assert!(matches!(result, Err(TransferError::Cancelled)));
        assert_eq!(std::fs::read(&path).unwrap(), b"original");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);

        download_sftp_contents(&proto, "/f", &crate::sftp::local_download::DownloadTarget::Chosen(path.clone()), None, &CancellationToken::new(), |_| {}).await.unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), data);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[tokio::test]
    async fn a_file_reads_whole_and_in_order() {
        let content = pattern(1_000_003);
        let (proto, _) = serve(content.clone(), usize::MAX).await;
        assert_eq!(read_all(&proto, content.len() as u64).await, content);
    }

    /// ReachQ's version moved on to the next offset after a short read and
    /// left the rest of the chunk as zeros in the file.
    #[tokio::test]
    async fn a_short_read_leaves_no_hole() {
        let content = pattern(300_000);
        let (proto, _) = serve(content.clone(), 10_000).await;
        assert_eq!(read_all(&proto, content.len() as u64).await, content);
    }

    #[tokio::test]
    async fn a_file_that_shrank_reads_as_it_is_now() {
        let content = pattern(50_000);
        let (proto, _) = serve(content.clone(), usize::MAX).await;
        assert_eq!(read_all(&proto, 200_000).await, content);
    }

    #[tokio::test]
    async fn a_file_writes_whole() {
        let content = pattern(777_777);
        for posix_rename in [true, false] {
            let files: Files = Arc::new(Mutex::new(HashMap::from([("/d/f".to_string(), b"old content that must go".to_vec())])));
            let (proto, stored) = start(Server { files, posix_rename, ..Default::default() }).await;
            let mut reported = 0;
            let n = write_file(&proto, "/d/f", chunks(&content), |d| reported = d).await.unwrap();
            assert_eq!(n, content.len() as u64);
            assert_eq!(reported, n);
            assert_eq!(stored.lock().unwrap()["/d/f"], content);
            assert_eq!(listing(&stored), ["/d/f"], "nothing staged is left behind");
        }
    }

    #[tokio::test]
    async fn a_new_file_appears_only_when_complete() {
        let (proto, stored) = start(Server { fail_write_after: Some(100_000), ..Default::default() }).await;
        let content = pattern(300_000);
        assert!(write_file(&proto, "/new", chunks(&content), |_| {}).await.is_err());
        assert!(listing(&stored).is_empty());
    }

    /// A write that fails part way (a full disk, a dropped link) leaves
    /// the file that was there as it was.
    #[tokio::test]
    async fn a_failed_write_keeps_the_old_file() {
        for posix_rename in [true, false] {
            let files: Files = Arc::new(Mutex::new(HashMap::from([("/f".to_string(), b"original".to_vec())])));
            let (proto, stored) = start(Server { files, posix_rename, fail_write_after: Some(100_000), ..Default::default() }).await;
            let content = pattern(300_000);
            assert!(write_file(&proto, "/f", chunks(&content), |_| {}).await.is_err());
            assert_eq!(stored.lock().unwrap()["/f"], b"original");
            assert_eq!(listing(&stored), ["/f"]);
        }
    }

    /// When the new file cannot take the old one's place, the old one stays.
    #[tokio::test]
    async fn a_failed_swap_keeps_the_old_file() {
        for posix_rename in [true, false] {
            let files: Files = Arc::new(Mutex::new(HashMap::from([("/f".to_string(), b"original".to_vec())])));
            let server = Server { files, posix_rename, fail_rename_onto: Some("/f".into()), ..Default::default() };
            let (proto, stored) = start(server).await;
            assert!(write_file(&proto, "/f", chunks(&pattern(50_000)), |_| {}).await.is_err());
            assert_eq!(stored.lock().unwrap()["/f"], b"original");
            assert_eq!(listing(&stored), ["/f"]);
        }
    }

    /// A folder with the upload's name is left alone, also where the old
    /// file would be moved aside.
    #[tokio::test]
    async fn a_folder_of_that_name_stays() {
        for posix_rename in [true, false] {
            let (proto, stored) = start(Server { posix_rename, dirs: vec!["/d".into()], ..Default::default() }).await;
            let err = write_file(&proto, "/d", chunks(&pattern(1000)), |_| {}).await.unwrap_err();
            assert!(err.to_string().contains("nothing was changed"), "{err}");
            assert!(listing(&stored).is_empty(), "nothing staged or moved");
        }
    }

    /// Without posix-rename, only a confirmed file is moved aside: a target
    /// the server gives no type for is left alone.
    #[tokio::test]
    async fn an_untyped_target_is_not_moved_aside() {
        let files: Files = Arc::new(Mutex::new(HashMap::from([("/f".to_string(), b"original".to_vec())])));
        let (proto, stored) = start(Server { files, untyped: true, ..Default::default() }).await;
        let err = write_file(&proto, "/f", chunks(&pattern(5000)), |_| {}).await.unwrap_err();
        assert!(err.to_string().contains("nothing was changed"), "{err}");
        assert_eq!(listing(&stored), ["/f"], "staged file removed, original in place");
        assert_eq!(stored.lock().unwrap()["/f"], b"original");
    }

    /// When the old file cannot be put back either, the error says where it is.
    #[tokio::test]
    async fn a_failed_restore_says_where_the_original_is() {
        let files: Files = Arc::new(Mutex::new(HashMap::from([("/f".to_string(), b"original".to_vec())])));
        let server = Server { files, fail_rename_onto: Some("/f".into()), fail_restore: true, ..Default::default() };
        let (proto, stored) = start(server).await;
        let err = write_file(&proto, "/f", chunks(&pattern(5000)), |_| {}).await.unwrap_err().to_string();
        let names = listing(&stored);
        assert_eq!(names.len(), 1, "{names:?}");
        assert!(names[0].starts_with("/.reachercm-") && names[0].ends_with(".old"));
        assert_eq!(stored.lock().unwrap()[&names[0]], b"original");
        assert!(err.contains(&names[0]) && err.contains("rename it to /f"), "{err}");
    }

    #[test]
    fn staged_files_sit_hidden_beside_the_target() {
        let p = staging_path("/srv/www/index.html", "part");
        assert!(p.starts_with("/srv/www/.reachercm-") && p.ends_with(".part"), "{p}");
        assert_eq!(p.len(), "/srv/www/.reachercm-0123456789abcdef.part".len());
        let long = format!("/d/{}", "x".repeat(255));
        assert_eq!(staging_path(&long, "part").len(), "/d/.reachercm-0123456789abcdef.part".len());
        assert!(staging_path("f", "old").starts_with(".reachercm-"));
    }

    #[tokio::test]
    async fn a_cancelled_transfer_stops() {
        let (proto, _) = serve(pattern(1_000_000), usize::MAX).await;
        let cancel = CancellationToken::new();
        cancel.cancel();
        let r = read_file(&proto, "/f", 1_000_000, &cancel, |_| Ok(()), |_| {}).await;
        assert!(matches!(r, Err(TransferError::Cancelled)));
    }
}
