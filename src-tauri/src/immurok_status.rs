//! Read only the companion's public STATUS snapshot, independently of its SSH key cache.
use serde::Serialize;

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Connection {
    Connected,
    Connecting,
    Disconnected,
    Unpaired,
}

#[derive(Debug, PartialEq, Serialize)]
pub(crate) struct Status {
    connection: Connection,
    battery: Option<u8>,
    firmware: Option<String>,
}

fn flag(value: &str) -> Option<bool> {
    match value {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    }
}

fn parse(line: &str) -> Option<Status> {
    // Older companions omit the trailing pairing and Bluetooth flags.
    let mut fields = line.split(':');
    if fields.next()? != "STATUS" {
        return None;
    }
    let connected = flag(fields.next()?)?;
    let name = fields.next()?;
    let battery = fields.next()?;
    let version = fields.next()?;
    let unpaired = flag(fields.next().unwrap_or("0"))?;
    let link = flag(fields.next().unwrap_or("0"))?;
    let connection = if unpaired {
        Connection::Unpaired
    } else if connected {
        Connection::Connected
    } else if link {
        Connection::Connecting
    } else {
        Connection::Disconnected
    };
    // handle_status can return old values while offline, or an empty name
    // and version with battery 0 before the first device report.
    let reported = connected && (!name.is_empty() || !version.is_empty());
    let battery = battery.parse::<u8>().ok().filter(|n| reported && *n <= 100);
    let firmware = (reported
        && version.len() <= 48
        && version.bytes().any(|b| b.is_ascii_digit())
        && version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-+_".contains(&b)))
    .then(|| version.to_owned());
    Some(Status {
        connection,
        battery,
        firmware,
    })
}

#[tauri::command]
pub(crate) async fn immurok_status() -> Result<Status, String> {
    let line = crate::immurok_socket::request("STATUS", 512, 3).await?;
    parse(&line).ok_or_else(|| "Invalid Immurok status".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_and_legacy_status_expose_only_device_readings() {
        for line in [
            "STATUS:1:immurok-AB12:85:v1.0.0:0:1",
            "STATUS:1:device:85:v1.0.0",
        ] {
            assert_eq!(
                serde_json::to_value(parse(line).unwrap()).unwrap(),
                serde_json::json!({"connection":"connected","battery":85,"firmware":"v1.0.0"})
            );
        }
        assert_eq!(
            parse("STATUS:1:device:0:1.2.3:1:1").unwrap().connection,
            Connection::Unpaired
        );
        assert_eq!(parse("STATUS:1:device:0:1.2.3").unwrap().battery, Some(0));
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
                parse(line),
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
            assert!(parse(line).is_none());
        }
    }
}
