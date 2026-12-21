//! On-demand read-only diagnostics. SSH identities may be cached while offline.
use serde::Serialize;

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Connection {
    #[cfg(any(test, not(target_os = "macos")))]
    Connected,
    #[cfg(any(test, target_os = "macos"))]
    Bluetooth,
    #[cfg(any(test, not(any(target_os = "macos", windows))))]
    Connecting,
    Disconnected,
    #[cfg(any(test, not(target_os = "macos")))]
    Unpaired,
    #[cfg(any(test, not(target_os = "macos")))]
    Unknown,
}

#[derive(Debug, PartialEq, Serialize)]
pub(crate) struct Status {
    connection: Connection,
    battery: Option<u8>,
    firmware: Option<String>,
}

#[cfg(any(test, not(target_os = "macos")))]
fn flag(value: &str) -> Option<bool> {
    match value {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    }
}

#[cfg(any(test, not(any(target_os = "macos", windows))))]
fn parse(line: &str, pairing: Option<&str>) -> Option<Status> {
    // Older companions omit the trailing pairing and Bluetooth flags.
    let mut fields = line.split(':');
    if fields.next()? != "STATUS" {
        return None;
    }
    let connected = flag(fields.next()?)?;
    let name = fields.next()?;
    let battery = fields.next()?;
    let version = fields.next()?;
    let rejected = flag(fields.next().unwrap_or("0"))?;
    let link = flag(fields.next().unwrap_or("0"))?;
    // STATUS flags a device rejecting a stored pairing. Only PAIR:STATUS
    // distinguishes a fresh host from one with a local pairing record.
    let connection = if connected {
        match pairing {
            _ if rejected => Connection::Unpaired,
            Some("OK:UNPAIRED") => Connection::Unpaired,
            Some("OK:PAIRED") => Connection::Connected,
            _ => Connection::Unknown,
        }
    } else if link {
        Connection::Connecting
    } else {
        Connection::Disconnected
    };
    // handle_status can return old values while offline, or an empty name
    // and version with battery 0 before the first device report.
    let reported = connected && (!name.is_empty() || !version.is_empty());
    let battery = battery.parse::<u8>().ok().filter(|n| reported && *n <= 100);
    let firmware = firmware(version).filter(|_| reported);
    Some(Status {
        connection,
        battery,
        firmware,
    })
}

fn firmware(version: &str) -> Option<String> {
    (version.len() <= 48
        && version.bytes().any(|b| b.is_ascii_digit())
        && version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-+_".contains(&b)))
    .then(|| version.to_owned())
}

#[cfg(any(test, windows, target_os = "macos"))]
fn empty(connection: Connection) -> Status {
    Status {
        connection,
        battery: None,
        firmware: None,
    }
}

#[cfg(any(test, windows))]
async fn frame(
    stream: &mut (impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin),
    cmd: &'static str,
) -> Option<String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    // ImmurokCommon.IpcFraming uses a little-endian byte count, not CLI lines.
    stream.write_u32_le(cmd.len() as u32).await.ok()?;
    stream.write_all(cmd.as_bytes()).await.ok()?;
    let len = stream.read_u32_le().await.ok()?;
    if !(1..=512).contains(&len) {
        return None;
    }
    let mut bytes = vec![0; len as usize];
    stream.read_exact(&mut bytes).await.ok()?;
    String::from_utf8(bytes).ok()
}

#[cfg(any(test, windows))]
fn windows_info(pair: &str, info: &str) -> Status {
    if info == "ERROR:NOT_CONNECTED" {
        return empty(Connection::Disconnected);
    }
    let unpaired = matches!(
        pair,
        "OK:UNPAIRED" | "OK:PAIRED:MISMATCH" | "OK:PAIRED:NOKEY"
    );
    let mut status = empty(if unpaired {
        Connection::Unpaired
    } else {
        Connection::Unknown
    });
    // INFO includes a fingerprint count. Ignore it and never return device names.
    let fields: Vec<_> = info.split(':').collect();
    if let ["OK", device, percent, version, _] = fields.as_slice() {
        // Device-side pairing alone could belong to a different computer.
        status.connection = match flag(device) {
            _ if unpaired => Connection::Unpaired,
            Some(false) => Connection::Unpaired,
            Some(true) if pair == "OK:PAIRED" => Connection::Connected,
            _ => Connection::Unknown,
        };
        status.battery = percent.parse::<u8>().ok().filter(|n| *n <= 100);
        status.firmware = firmware(version);
    }
    status
}

#[cfg(any(test, windows))]
async fn windows_status<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    connect: impl std::future::Future<Output = Option<S>>,
    info_timeout: std::time::Duration,
) -> Option<Status> {
    use std::time::Duration;
    use tokio::time::timeout;

    let (mut stream, line) = timeout(Duration::from_secs(5), async {
        let mut stream = connect.await?;
        let line = frame(&mut stream, "STATUS").await?;
        Some((stream, line))
    })
    .await
    .ok()??;
    match line.as_str() {
        "STATUS:0::NOT_CONSOLE_USER" | "STATUS:0::CLAIMED" => Some(empty(Connection::Unknown)),
        "STATUS:0:" => Some(empty(Connection::Disconnected)),
        s if s.starts_with("STATUS:1:") => {
            // STATUS proved the companion is available. Drop the pipe on a
            // missed reply so a late frame cannot answer the next query.
            let Ok(Some(pair)) =
                timeout(Duration::from_secs(3), frame(&mut stream, "PAIR:STATUS")).await
            else {
                return Some(empty(Connection::Unknown));
            };
            let Ok(Some(info)) = timeout(info_timeout, frame(&mut stream, "INFO")).await else {
                return Some(empty(Connection::Unknown));
            };
            Some(windows_info(&pair, &info))
        }
        _ => None,
    }
}

#[cfg(windows)]
async fn desktop_status() -> Option<Status> {
    // INFO may queue behind another command before its five-second BLE wait.
    windows_status(
        crate::immurok_agent::verified_pipe(r"\\.\pipe\immurok"),
        std::time::Duration::from_secs(10),
    )
    .await
}

#[cfg(any(test, target_os = "macos"))]
async fn mac_reply(
    mut stream: impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    command: &'static str,
) -> Option<String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    stream.write_all(command.as_bytes()).await.ok()?;
    // STATUS closes without a newline. OTA:VERSION keeps reading until EOF.
    stream.shutdown().await.ok()?;
    let mut reply = String::new();
    stream.take(513).read_to_string(&mut reply).await.ok()?;
    (reply.len() <= 512).then_some(reply)
}

#[cfg(any(test, target_os = "macos"))]
fn mac_status(line: &str) -> Option<Status> {
    match line {
        "STATUS:0:" => Some(empty(Connection::Disconnected)),
        s if s.starts_with("STATUS:1:") => Some(empty(Connection::Bluetooth)),
        _ => None,
    }
}

#[cfg(any(test, target_os = "macos"))]
async fn mac_version(
    stream: impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
) -> Option<String> {
    let reply = mac_reply(stream, "OTA:VERSION").await?;
    firmware(reply.strip_prefix("OK:")?.strip_suffix('\n')?)
}

#[cfg(target_os = "macos")]
async fn desktop_status() -> Option<Status> {
    use crate::immurok_cli::user_socket;
    const PAM: &str = ".immurok/pam.sock";
    let line = mac_reply(user_socket(PAM).await?, "STATUS").await?;
    let mut status = mac_status(&line)?;
    if status.connection == Connection::Bluetooth {
        let version = async { mac_version(user_socket(PAM).await?).await };
        status.firmware = tokio::time::timeout(std::time::Duration::from_secs(1), version)
            .await
            .ok()
            .flatten();
    }
    Some(status)
}

#[cfg(any(windows, target_os = "macos"))]
#[tauri::command]
pub(crate) async fn immurok_status() -> Result<Status, String> {
    #[cfg(target_os = "macos")]
    let status = tokio::time::timeout(std::time::Duration::from_secs(5), desktop_status())
        .await
        .ok()
        .flatten();
    #[cfg(windows)]
    let status = desktop_status().await;
    status.ok_or_else(|| "Immurok status unavailable".into())
}

#[cfg(not(any(windows, target_os = "macos")))]
#[tauri::command]
pub(crate) async fn immurok_status() -> Result<Status, String> {
    use crate::immurok_socket::request;
    let (line, pairing) = tokio::join!(request("STATUS", 512, 3), request("PAIR:STATUS", 64, 3));
    parse(&line?, pairing.as_ref().ok().map(|s| s.as_str()))
        .ok_or_else(|| "Invalid Immurok status".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_checks_both_pairings_and_hides_stale_data() {
        let info = "OK:1:84:1.2.3.af:2";
        for pair in ["OK:UNPAIRED", "OK:PAIRED:MISMATCH", "OK:PAIRED:NOKEY"] {
            assert_eq!(windows_info(pair, info).connection, Connection::Unpaired);
        }
        assert_eq!(
            windows_info("OK:PAIRED", "OK:0:-1:-:0"),
            empty(Connection::Unpaired)
        );
        assert_eq!(
            windows_info("OK:PAIRED", "ERROR:NOT_CONNECTED"),
            empty(Connection::Disconnected)
        );
        assert_eq!(windows_info("ERROR", info).connection, Connection::Unknown);
        assert_eq!(
            windows_info("OK:PAIRED", "ERROR"),
            empty(Connection::Unknown)
        );
    }

    #[tokio::test]
    async fn windows_framing_and_read_only_queries() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (client, mut server) = tokio::io::duplex(16);
        let peer = async {
            for (cmd, reply) in [
                ("STATUS", "STATUS:1:private"),
                ("PAIR:STATUS", "OK:PAIRED"),
                ("INFO", "OK:1:84:1.2.3.af:2"),
            ] {
                assert_eq!(server.read_u32_le().await.unwrap() as usize, cmd.len());
                let mut bytes = vec![0; cmd.len()];
                server.read_exact(&mut bytes).await.unwrap();
                assert_eq!(bytes, cmd.as_bytes());
                server.write_u32_le(reply.len() as u32).await.unwrap();
                server.write_all(reply.as_bytes()).await.unwrap();
            }
        };
        let (result, ()) = tokio::join!(
            windows_status(
                std::future::ready(Some(client)),
                std::time::Duration::from_secs(1)
            ),
            peer
        );
        assert_eq!(
            result,
            Some(Status {
                connection: Connection::Connected,
                battery: Some(84),
                firmware: Some("1.2.3.af".into())
            })
        );
        let (client, mut server) = tokio::io::duplex(16);
        server.write_u32_le(u32::MAX).await.unwrap();
        assert!(windows_status(
            std::future::ready(Some(client)),
            std::time::Duration::from_secs(1)
        )
        .await
        .is_none());
    }

    #[tokio::test]
    async fn silent_info_keeps_the_windows_companion_available() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (client, mut server) = tokio::io::duplex(128);
        let peer = async {
            for (cmd, reply) in [
                ("STATUS", Some("STATUS:1:private")),
                ("PAIR:STATUS", Some("OK:PAIRED")),
                ("INFO", None),
            ] {
                assert_eq!(server.read_u32_le().await.unwrap() as usize, cmd.len());
                let mut bytes = vec![0; cmd.len()];
                server.read_exact(&mut bytes).await.unwrap();
                assert_eq!(bytes, cmd.as_bytes());
                if let Some(reply) = reply {
                    server.write_u32_le(reply.len() as u32).await.unwrap();
                    server.write_all(reply.as_bytes()).await.unwrap();
                }
            }
            // Keep the service open without answering INFO until the client times out.
            assert_eq!(server.read(&mut [0]).await.unwrap(), 0);
        };
        let check = windows_status(
            std::future::ready(Some(client)),
            std::time::Duration::from_millis(20),
        );
        let result = tokio::time::timeout(std::time::Duration::from_secs(2), async {
            tokio::join!(check, peer).0
        })
        .await
        .unwrap();
        assert_eq!(result, Some(empty(Connection::Unknown)));
    }

    #[tokio::test]
    async fn mac_link_does_not_imply_pairing() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (client, mut server) = tokio::io::duplex(16);
        let peer = async move {
            let mut cmd = String::new();
            server.read_to_string(&mut cmd).await.unwrap();
            assert_eq!(cmd, "STATUS");
            server.write_all(b"STATUS:1:private").await.unwrap();
        };
        let (line, ()) = tokio::join!(mac_reply(client, "STATUS"), peer);
        assert_eq!(
            mac_status(&line.unwrap()),
            Some(empty(Connection::Bluetooth))
        );
        assert_eq!(
            mac_status("STATUS:0:"),
            Some(empty(Connection::Disconnected))
        );
        assert!(mac_status("ERROR").is_none());
        for (reply, expected) in [
            ("OK:1.2.3.af\n", Some("1.2.3.af")),
            ("OK:unknown\n", None),
            ("OK:1.2.3", None),
        ] {
            let (client, mut server) = tokio::io::duplex(16);
            let peer = async move {
                let mut cmd = String::new();
                server.read_to_string(&mut cmd).await.unwrap();
                assert_eq!(cmd, "OTA:VERSION");
                server.write_all(reply.as_bytes()).await.unwrap();
            };
            let (version, ()) = tokio::join!(mac_version(client), peer);
            assert_eq!(version.as_deref(), expected);
        }
    }

    #[test]
    fn current_and_legacy_status_expose_only_device_readings() {
        for line in [
            "STATUS:1:immurok-AB12:85:v1.0.0:0:1",
            "STATUS:1:device:85:v1.0.0",
        ] {
            assert_eq!(
                serde_json::to_value(parse(line, Some("OK:PAIRED")).unwrap()).unwrap(),
                serde_json::json!({"connection":"connected","battery":85,"firmware":"v1.0.0"})
            );
        }
        assert_eq!(
            parse("STATUS:1:device:0:1.2.3:1:1", Some("OK:PAIRED"))
                .unwrap()
                .connection,
            Connection::Unpaired
        );
        assert_eq!(
            parse("STATUS:1:device:0:1.2.3", Some("OK:PAIRED"))
                .unwrap()
                .battery,
            Some(0)
        );
    }

    #[test]
    fn connected_device_on_a_fresh_host_is_unpaired() {
        let line = "STATUS:1:immurok:85:v1.0.0:0:1";
        let fresh = parse(line, Some("OK:UNPAIRED")).unwrap();
        assert_eq!(fresh.connection, Connection::Unpaired);
        assert_eq!(fresh.battery, Some(85));
        assert_eq!(fresh.firmware.as_deref(), Some("v1.0.0"));
        for reply in [None, Some("ERROR:UNSUPPORTED"), Some("OK:PAIRED_EXTRA")] {
            assert_eq!(parse(line, reply).unwrap().connection, Connection::Unknown);
        }
        assert_eq!(
            parse("STATUS:0::0::0:0", Some("OK:UNPAIRED"))
                .unwrap()
                .connection,
            Connection::Disconnected
        );
    }

    #[test]
    fn stale_and_missing_readings_are_hidden() {
        for (line, connection) in [
            ("STATUS:0:immurok:82:v1.2.3:0:0", Connection::Disconnected),
            ("STATUS:0::0::0:1", Connection::Connecting),
            ("STATUS:1::0::0:1", Connection::Connected),
            ("STATUS:1:device:255:bad\\n1", Connection::Connected),
        ] {
            assert_eq!(
                parse(line, Some("OK:PAIRED")),
                Some(Status {
                    connection,
                    battery: None,
                    firmware: None
                })
            );
        }
        for line in [
            "DENY:NOT_AUTHORIZED",
            "STATUS:1",
            "STATUS:x:device:85:v1",
            "STATUS:0::0::x:1",
        ] {
            assert!(parse(line, Some("OK:PAIRED")).is_none());
        }
    }
}
