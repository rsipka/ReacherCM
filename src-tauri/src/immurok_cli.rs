//! Native companion CLI transports. Only the SSH prompt can request a code.
use crate::immurok_socket::safe_label;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use unicode_normalization::UnicodeNormalization;
use zeroize::Zeroizing;

const ERROR: &str = "Immurok companion unavailable";

#[cfg(target_os = "macos")]
async fn connect() -> Option<tokio::net::UnixStream> {
    user_socket(".immurok/cli.sock").await
}

#[cfg(target_os = "macos")]
pub(crate) async fn user_socket(relative: &'static str) -> Option<tokio::net::UnixStream> {
    let path = dirs::home_dir()?.join(relative);
    let stream = tokio::net::UnixStream::connect(path).await.ok()?;
    // SAFETY: geteuid has no preconditions.
    let uid = unsafe { libc::geteuid() };
    (stream.peer_cred().ok()?.uid() == uid).then_some(stream)
}

#[cfg(windows)]
async fn connect() -> Option<tokio::net::windows::named_pipe::NamedPipeClient> {
    crate::immurok_agent::verified_pipe(r"\\.\pipe\immurok-cli").await
}

// Both servers close after one response. Windows omits the final newline.
async fn exchange(
    mut stream: impl AsyncRead + AsyncWrite + Unpin,
    command: &str,
    limit: u64,
) -> Result<Zeroizing<String>, String> {
    stream
        .write_all(format!("{command}\n").as_bytes())
        .await
        .map_err(|_| ERROR)?;
    let mut reply = Zeroizing::new(String::new());
    stream
        .take(limit + 1)
        .read_to_string(&mut reply)
        .await
        .map_err(|_| ERROR)?;
    if reply.len() as u64 > limit {
        return Err(ERROR.into());
    }
    Ok(reply)
}

#[cfg(any(target_os = "macos", windows))]
pub(crate) async fn request(
    command: &str,
    limit: u64,
    seconds: u64,
) -> Result<Zeroizing<String>, String> {
    tokio::time::timeout(std::time::Duration::from_secs(seconds), async {
        exchange(connect().await.ok_or(ERROR)?, command, limit).await
    })
    .await
    .map_err(|_| ERROR)?
}

pub(crate) fn names(reply: &str, mac: bool) -> Result<Vec<String>, String> {
    let (body, count) = if mac {
        let (header, rows) = reply
            .strip_suffix('\n')
            .and_then(|s| s.split_once('\n'))
            .ok_or(ERROR)?;
        let n = header
            .strip_prefix("OK:")
            .and_then(|v| v.parse::<u8>().ok())
            .ok_or(ERROR)?;
        if !rows.is_empty() && (n == 0 || !rows.ends_with('\n')) {
            return Err(ERROR.into());
        }
        (
            rows.strip_suffix('\n').unwrap_or(rows),
            Some(usize::from(n)),
        )
    } else if reply == "OK" {
        return Ok(Vec::new());
    } else {
        (
            reply
                .strip_prefix("OK\n")
                .filter(|s| !s.is_empty())
                .ok_or(ERROR)?,
            None,
        )
    };
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    if !body.is_empty() {
        for name in body.split('\n') {
            // Swift equates canonically equivalent names. Keep the original
            // bytes for GET, but refuse ambiguous lists and command separators.
            if name.is_empty()
                || !safe_label(name)
                || name.starts_with(':')
                || !seen.insert(name.nfc().collect::<String>())
                || out.len() >= 255
            {
                return Err(ERROR.into());
            }
            out.push(name.to_owned());
        }
    }
    if count.is_some_and(|n| n != out.len()) {
        return Err(ERROR.into());
    }
    Ok(out)
}

#[cfg(any(target_os = "macos", windows))]
pub(crate) async fn otp_names() -> Result<Vec<String>, String> {
    let reply = request("LIST:otp", 65536, 12).await?;
    names(&reply, cfg!(target_os = "macos"))
}

#[cfg(any(target_os = "macos", windows))]
pub(crate) async fn otp(name: &str) -> Result<Zeroizing<String>, String> {
    if name.is_empty() || !safe_label(name) || name.starts_with(':') {
        return Err(ERROR.into());
    }
    // macOS may refresh the name cache for 10s before its 35s approval wait.
    let reply = request(&format!("GET:otp:{name}"), 64, 50).await?;
    crate::immurok_socket::get_reply(reply, cfg!(target_os = "macos"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_list_formats_preserve_names_and_check_framing() {
        for (mac, reply) in [
            (true, "OK:2\nWork:SSH\nPraha\n\n"),
            (false, "OK\nWork:SSH\nPraha"),
        ] {
            assert_eq!(names(reply, mac).unwrap(), ["Work:SSH", "Praha"]);
        }
        assert!(names("OK:0\n\n", true).unwrap().is_empty());
        assert!(names("OK", false).unwrap().is_empty());
        for (mac, reply) in [
            (true, "OK:0\n\n\n"),
            (true, "OK:2\nWork\n\n"),
            (true, "OK:1\nWork\n"),
            (true, "OK:2\né\ne\u{301}\n\n"),
            (false, "OK\nWork\nWork"),
            (false, "OK\n:Work"),
            (false, "OK\nWork\rGET:api:test"),
            (false, "ERROR:DISABLED"),
        ] {
            assert_eq!(names(reply, mac).unwrap_err(), ERROR);
        }
    }

    #[tokio::test]
    async fn bounded_one_request_per_connection() {
        for response in ["OK:001234", "OK:001234\n", "OK:001234extra"] {
            let (client, mut server) = tokio::io::duplex(128);
            let peer = async move {
                let mut cmd = [0; 13];
                server.read_exact(&mut cmd).await.unwrap();
                assert_eq!(&cmd, b"GET:otp:Work\n");
                server.write_all(response.as_bytes()).await.unwrap();
            };
            let (reply, ()) = tokio::join!(exchange(client, "GET:otp:Work", 10), peer);
            if response.len() > 10 {
                assert_eq!(reply.unwrap_err(), ERROR);
            } else {
                assert_eq!(*reply.unwrap(), response);
            }
        }
    }
}
