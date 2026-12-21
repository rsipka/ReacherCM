//! Companion response validation and bounded Linux requests shared by SSH TOTP and password references.
use zeroize::Zeroizing;
const UNAVAILABLE: &str = "Immurok unavailable";

// Remove exactly the macOS transport delimiter. Spaces belong to the value.
pub(crate) fn get_reply(
    mut reply: Zeroizing<String>,
    mac: bool,
) -> Result<Zeroizing<String>, String> {
    if mac && reply.pop() != Some('\n') {
        return Err(UNAVAILABLE.into());
    }
    Ok(reply)
}

pub(crate) fn safe_label(label: &str) -> bool {
    label.len() <= 256
        && label.trim() == label
        && !label.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

#[cfg(target_os = "linux")]
pub(crate) fn socket() -> std::path::PathBuf {
    let first = |var| {
        std::env::var(var).ok().and_then(|v| {
            v.split(':')
                .map(str::trim)
                .find(|s| !s.is_empty())
                .map(std::path::PathBuf::from)
        })
    };
    first("IMMUROK_SOCKET").unwrap_or_else(|| {
        first("IMMUROK_RUNTIME_DIR")
            .or_else(|| first("RUNTIME_DIRECTORY"))
            .unwrap_or_else(|| "/run/immurok".into())
            .join("pam.sock")
    })
}

#[cfg(target_os = "linux")]
pub(crate) async fn exchange(
    mut stream: impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    command: &str,
    limit: u64,
) -> Result<Zeroizing<String>, String> {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    let mut frame = Zeroizing::new(Vec::with_capacity(command.len() + 1));
    frame.extend_from_slice(command.as_bytes());
    frame.push(b'\n');
    stream.write_all(&frame).await.map_err(|_| UNAVAILABLE)?;
    let mut line = Zeroizing::new(String::new());
    BufReader::new(stream.take(limit))
        .read_line(&mut line)
        .await
        .map_err(|_| UNAVAILABLE)?;
    if line.pop() != Some('\n') {
        return Err(UNAVAILABLE.into());
    }
    Ok(line)
}

#[cfg(target_os = "linux")]
pub(crate) async fn request(
    command: &str,
    limit: u64,
    seconds: u64,
) -> Result<Zeroizing<String>, String> {
    tokio::time::timeout(std::time::Duration::from_secs(seconds), async {
        let stream = tokio::net::UnixStream::connect(socket())
            .await
            .map_err(|_| UNAVAILABLE)?;
        exchange(stream, command, limit).await
    })
    .await
    .map_err(|_| UNAVAILABLE)?
}

#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
pub(crate) async fn request(_: &str, _: u64, _: u64) -> Result<Zeroizing<String>, String> {
    Err(UNAVAILABLE.into())
}
