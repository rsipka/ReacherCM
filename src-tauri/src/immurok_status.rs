//! Combine the companion's read-only STATUS and PAIR:STATUS replies, independently of its SSH key cache.
use serde::Serialize;

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Connection {
    Connected,
    Connecting,
    Disconnected,
    Unpaired,
    Unknown,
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
    use crate::immurok_socket::request;
    let (line, pairing) = tokio::join!(request("STATUS", 512, 3), request("PAIR:STATUS", 64, 3));
    parse(&line?, pairing.as_ref().ok().map(|s| s.as_str()))
        .ok_or_else(|| "Invalid Immurok status".into())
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
