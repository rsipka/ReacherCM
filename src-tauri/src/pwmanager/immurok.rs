//! Immurok API entries explicitly selected as password references.
//! Only metadata is queried when listing or testing. The device
//! can reuse a recent touch, so each read also requires an app confirmation.
use super::{unlock, EntrySummary, Failure, PasswordManager, ProviderId, ProviderStatus};
#[cfg(any(target_os = "macos", windows))]
use crate::immurok_cli::request;
#[cfg(not(any(target_os = "macos", windows)))]
use crate::immurok_socket::request;
#[cfg(any(test, not(any(target_os = "macos", windows))))]
use crate::immurok_socket::safe_label;
use sha2::{Digest, Sha256};
use std::hash::{Hash, Hasher};
use tokio::sync::watch;
use zeroize::Zeroizing;

const UNAVAILABLE: &str = "Immurok: could not read the companion's API entry list.";
const MISSING: &str = "Immurok: the selected API entry is unavailable or changed. Select it again.";
const CANCELLED: &str = "Immurok: password request cancelled.";
const DENIED: &str = "Immurok: password unavailable. Check the device and approve the request.";

fn cancellations() -> &'static watch::Sender<()> {
    static STOP: std::sync::OnceLock<watch::Sender<()>> = std::sync::OnceLock::new();
    STOP.get_or_init(|| watch::Sender::new(()))
}

pub(super) fn cancel_reads() {
    cancellations().send_replace(());
}

pub(crate) struct Immurok {
    enabled: bool,
    stop: watch::Receiver<()>,
}

impl Immurok {
    pub(super) fn new(enabled: bool) -> Self {
        Self {
            enabled: enabled && cfg!(any(target_os = "linux", target_os = "macos", windows)),
            stop: cancellations().subscribe(),
        }
    }

    fn require(&self) -> Result<(), String> {
        if !self.enabled {
            return Err(
                "Immurok: enable the provider in Password managers on this desktop.".into(),
            );
        }
        Ok(())
    }
}

#[cfg(any(test, not(any(target_os = "macos", windows))))]
fn entries(line: &str) -> Result<Vec<EntrySummary>, String> {
    let rows: Vec<serde_json::Value> =
        serde_json::from_str(line.strip_prefix("OK:").ok_or(UNAVAILABLE)?)
            .map_err(|_| UNAVAILABLE)?;
    let mut names = std::collections::HashSet::new();
    let mut indices = std::collections::HashSet::new();
    let mut entries = Vec::new();
    for row in rows.iter().filter(|row| row["category"] == "api") {
        let name = row["name"].as_str().ok_or(UNAVAILABLE)?;
        let index = row["index"]
            .as_u64()
            .and_then(|n| u8::try_from(n).ok())
            .ok_or(UNAVAILABLE)?;
        if name.is_empty()
            || name.len() > 32
            || !safe_label(name)
            || !names.insert(name)
            || !indices.insert(index)
        {
            return Err(UNAVAILABLE.into());
        }
        if name.starts_with(crate::vault::immurok::PREFIX) {
            continue;
        }
        // GET uses a name, but a reference must not follow a moved name
        // or a renamed slot. Never use a stored label as a wire command.
        entries.push(summary(name, Some(index)));
    }
    Ok(entries)
}

// A name-only reference must never match a Linux slot pin, even after sync.
const NAMED: &str = "name-v1-";

fn summary(name: &str, index: Option<u8>) -> EntrySummary {
    let mut hash = Sha256::new();
    if let Some(slot) = index {
        hash.update([slot]);
    }
    hash.update(name.as_bytes());
    let mut id = String::from(if index.is_none() { NAMED } else { "" });
    for byte in hash.finalize() {
        use std::fmt::Write;
        write!(id, "{byte:02x}").expect("writing to a string");
    }
    EntrySummary {
        id,
        name: name.into(),
        username: None,
        uri: None,
        folder_id: None,
    }
}

#[cfg(any(test, target_os = "macos", windows))]
fn named_entries(line: &str, mac: bool) -> Result<Vec<EntrySummary>, String> {
    let names = crate::immurok_cli::names(line, mac).map_err(|_| UNAVAILABLE)?;
    names
        .into_iter()
        .filter(|name| !name.starts_with(crate::vault::immurok::PREFIX))
        .map(|name| {
            if name.len() > 32 {
                return Err(UNAVAILABLE.into());
            }
            Ok(summary(&name, None))
        })
        .collect()
}

#[derive(Clone, Copy)]
struct Protocol {
    prefix: &'static str,
    cache: &'static str,
    list_seconds: u64,
    list_hint: &'static str,
    get_seconds: u64,
    parse: fn(&str) -> Result<Vec<EntrySummary>, String>,
    mac: bool,
}

#[cfg(any(test, not(any(target_os = "macos", windows))))]
const CACHE: &str = "KEY:CACHE:names";

#[cfg(any(test, not(any(target_os = "macos", windows))))]
const INDEXED: Protocol = Protocol {
    prefix: "",
    cache: CACHE,
    list_seconds: 5,
    list_hint: UNAVAILABLE,
    get_seconds: 40,
    parse: entries,
    mac: false,
};

#[cfg(any(target_os = "macos", windows))]
const LOCAL: Protocol = Protocol::cli(cfg!(target_os = "macos"));
#[cfg(not(any(target_os = "macos", windows)))]
const LOCAL: Protocol = INDEXED;

impl Protocol {
    #[cfg(any(test, target_os = "macos", windows))]
    const fn cli(mac: bool) -> Self {
        Self {
            prefix: NAMED,
            cache: "LIST:api",
            list_seconds: 12,
            list_hint: if mac {
                "Immurok: could not list API entries. Open the Immurok app, enable imk CLI and retry."
            } else {
                "Immurok: could not list API entries. Check that ImmurokService is running and use the Windows account that owns the device."
            },
            // macOS may refresh twice, probe, wait for a touch and read the entry.
            get_seconds: if mac { 80 } else { 40 },
            parse: if mac {
                |s| named_entries(s, true)
            } else {
                |s| named_entries(s, false)
            },
            mac,
        }
    }

    fn accepts(self, id: &str) -> bool {
        id.strip_prefix(self.prefix)
            .is_some_and(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
    }

    // A socket or service only indicates installation. Both the picker and
    // Settings must handle refusal without exposing raw companion output.
    fn list_result(
        self,
        result: Result<Zeroizing<String>, String>,
    ) -> Result<Vec<EntrySummary>, String> {
        let line = result.map_err(|_| self.list_hint)?;
        if self.mac && line.trim_end_matches('\n') == "ERROR:CLI_DISABLED" {
            return Err("Immurok: enable imk CLI in the Immurok app, then retry.".into());
        }
        (self.parse)(&line).map_err(|_| self.list_hint.to_owned())
    }

    async fn list(self) -> Result<Vec<EntrySummary>, String> {
        self.list_result(request(self.cache, 65536, self.list_seconds).await)
    }

    async fn read_entry(
        self,
        id: &str,
        send: impl AsyncFn(&str, u64, u64) -> Result<Zeroizing<String>, String>,
    ) -> Result<Zeroizing<String>, String> {
        let lookup = async || {
            let result = send(self.cache, 65536, self.list_seconds).await;
            selected(self.list_result(result)?, id)
        };
        let name = lookup().await?;
        if !unlock::approve_immurok(&name).await {
            return Err(CANCELLED.into());
        }
        // Never use stale picker metadata after a prompt or a device touch.
        let name = lookup().await?;
        let command = format!("GET:api:{name}");
        let reply = send(&command, 256, self.get_seconds)
            .await
            .map_err(|_| DENIED)?;
        let line = crate::immurok_socket::get_reply(reply, self.mac).map_err(|_| DENIED)?;
        let secret = password(&line)?;
        lookup().await?;
        Ok(secret)
    }
}

fn selected(items: Vec<EntrySummary>, id: &str) -> Result<String, String> {
    items
        .into_iter()
        .find(|e| e.id == id)
        .map(|e| e.name)
        .ok_or_else(|| MISSING.into())
}

fn password(line: &str) -> Result<Zeroizing<String>, String> {
    let value = line.strip_prefix("OK:").ok_or(DENIED)?;
    if value.starts_with(crate::vault::immurok::MARKER)
        || value.is_empty()
        || value.len() > 128
        || value.chars().any(char::is_control)
    {
        return Err(DENIED.into());
    }
    Ok(Zeroizing::new(value.to_owned()))
}

impl PasswordManager for Immurok {
    async fn status(&self) -> ProviderStatus {
        #[cfg(target_os = "linux")]
        let available = {
            use std::os::unix::fs::FileTypeExt;
            crate::immurok_socket::socket()
                .metadata()
                .is_ok_and(|m| m.file_type().is_socket())
        };
        #[cfg(target_os = "macos")]
        let available = {
            use std::os::unix::fs::FileTypeExt;
            dirs::home_dir().is_some_and(|home| {
                home.join(".immurok/cli.sock")
                    .metadata()
                    .is_ok_and(|m| m.file_type().is_socket())
            })
        };
        #[cfg(windows)]
        let available = crate::immurok_agent::service_pid().is_some();
        #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
        let available = false;
        ProviderStatus {
            id: ProviderId::Immurok.as_str().into(),
            name: "Immurok".into(),
            enabled: self.enabled,
            available,
            configured: self.enabled,
            version: None,
            detail: None,
        }
    }

    fn passphrase_prompt(&self) -> Option<u32> {
        None
    }
    fn server_host(&self) -> Option<String> {
        None
    }
    fn hash_account(&self, mut h: &mut dyn Hasher) {
        self.enabled.hash(&mut h);
        #[cfg(target_os = "linux")]
        crate::immurok_socket::socket().hash(&mut h);
    }

    fn check_entry(&self, entry_id: &str, field: Option<&str>) -> Result<String, String> {
        self.require()?;
        if let Some(field) = field {
            return Err(super::unsupported_field(ProviderId::Immurok, field));
        }
        if !LOCAL.accepts(entry_id) {
            return Err(MISSING.into());
        }
        Ok(entry_id.into())
    }

    async fn list(&self, _: Option<&unlock::Passphrase>) -> Result<Vec<EntrySummary>, Failure> {
        self.require()?;
        Ok(LOCAL.list().await?)
    }

    async fn resolve(
        &self,
        id: &str,
        _: Option<&unlock::Passphrase>,
    ) -> Result<Zeroizing<String>, Failure> {
        self.check_entry(id, None)?;
        let mut stop = self.stop.clone();
        tokio::select! {
            biased;
            _ = stop.changed() => Err(Failure::Other(CANCELLED.into())),
            result = LOCAL.read_entry(id, request) => result.map_err(Failure::Other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const ROW: &str = r#"{"category":"api","index":1,"name":"Login"}"#;

    #[test]
    fn vault_material_is_never_a_password_even_after_renaming() {
        assert!(
            entries(&format!("OK:[{}]", ROW.replace("Login", "RCM-Vault-001")))
                .unwrap()
                .is_empty()
        );
        assert!(password("OK:RCM-vault-key-v1:example").is_err());
    }

    #[test]
    fn only_api_metadata_and_exact_references() {
        let mut list = entries(&format!(
            r#"OK:[{ROW},{{"category":"otp"}},{{"category":"ssh"}}]"#
        ))
        .unwrap();
        assert_eq!(list.len(), 1);
        let item = list.remove(0);
        assert_eq!(item.name, "Login");
        assert_eq!(item.id.len(), 64);
        assert!(!item.id.contains("Login"));
        for changed in [ROW.replace("Login", "Other"), ROW.replace('1', "2")] {
            assert!(selected(entries(&format!("OK:[{changed}]")).unwrap(), &item.id).is_err());
        }
        assert!(entries(&format!("OK:[{ROW},{ROW}]")).is_err());
        assert!(entries(&format!("OK:[{ROW},{}]", ROW.replace('1', "2"))).is_err());
        assert!(entries(&format!("OK:[{}]", ROW.replace("Login", "x\\nSTATUS"))).is_err());
        assert!(Immurok::new(false).check_entry(&item.id, None).is_err());
        assert!(Immurok::new(true)
            .check_entry(&item.id, Some("otp"))
            .is_err());
    }

    #[test]
    fn listing_failures_give_setup_instructions_without_echoing_companion_data() {
        let mac = Protocol::cli(true);
        let win = Protocol::cli(false);
        let reply = |s: &str| Ok(Zeroizing::new(s.to_owned()));
        let disabled = mac.list_result(reply("ERROR:CLI_DISABLED\n")).unwrap_err();
        assert!(disabled.contains("enable imk CLI"));
        for (protocol, hint) in [(mac, "imk CLI"), (win, "ImmurokService")] {
            for failure in [Err("private".into()), reply("ERROR:private")] {
                let message = protocol.list_result(failure).unwrap_err();
                assert!(message.contains(hint));
                assert!(!message.contains("private"));
            }
        }
        assert!(mac.list_result(reply("OK:0\n\n")).unwrap().is_empty());
        assert!(win.list_result(reply("OK")).unwrap().is_empty());
    }

    #[test]
    fn cli_references_are_exact_and_never_substitute_for_linux_slots() {
        let indexed = entries(&format!("OK:[{ROW}]")).unwrap().remove(0).id;
        let id = named_entries("OK\nLogin", false).unwrap().remove(0).id;
        assert!(Protocol::cli(false).accepts(&id));
        assert!(!Protocol::cli(true).accepts(&indexed));
        assert!(!INDEXED.accepts(&id));
        let list = named_entries("OK:3\nOther\nRCM-Vault-001\nLogin\n\n", true).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(selected(list, &id).unwrap(), "Login");
        assert!(selected(named_entries("OK\nlogin", false).unwrap(), &id).is_err());
        assert!(named_entries("OK\nLogin\nLogin", false).is_err());
        assert!(named_entries("OK\nLogin\rGET:api:Other", false).is_err());
    }

    #[test]
    fn secrets_are_not_trimmed_or_reflected_in_errors() {
        assert_eq!(&**password("OK: a:b ").unwrap(), " a:b ");
        for bad in ["ERROR:private", "OK:", "OK:secret\r", "OK:secret\n"] {
            assert_eq!(password(bad).unwrap_err(), DENIED);
        }
    }

    #[tokio::test]
    async fn each_route_entry_prompts_for_its_own_destination() {
        use std::{
            future::Future,
            pin::Pin,
            sync::{Arc, Mutex},
        };
        use unlock::{Answer, Destination, PromptRequest, Reason, Role};
        #[derive(Default)]
        struct Ask(Mutex<Vec<serde_json::Value>>);
        impl unlock::PassphraseAsker for Ask {
            fn ask(&self, r: PromptRequest) -> Pin<Box<dyn Future<Output = Answer> + Send + '_>> {
                assert_eq!(r.reason.target(), Some("Production"));
                self.0
                    .lock()
                    .unwrap()
                    .push(serde_json::json!([r.server, r.destination]));
                Box::pin(async { Answer::Approved })
            }
        }
        let list = format!(r#"OK:[{ROW},{{"category":"api","index":2,"name":"Bastion"}}]"#);
        let refs = entries(&list).unwrap();
        let send = async |cmd: &str, _: u64, _: u64| {
            Ok(Zeroizing::new(match cmd {
                CACHE => list.clone(),
                "GET:api:Login" | "GET:api:Bastion" => "OK:example".into(),
                _ => panic!("unexpected command"),
            }))
        };
        use crate::ipc::ssh_commands::{resolve_route_entries, JumpHostConnectParams};
        use serde_json::json;
        let reference = |i: usize| json!({"provider":"immurok","entry_id":refs[i].id});
        let stored: crate::state::SessionConfig = serde_json::from_value(json!({
            "id":"s","name":"Production","host":"db","port":2222,"username":"alice","tags":[],
            "auth_method":{"type":"Password","password_ref":reference(0)},
            "jump_chain":[{"host":"gateway","port":22,"username":"bob",
                "auth_method":{"type":"Password","password_ref":reference(1)}}],
            "proxy":{"proxy_type":"http","host":"::1","port":8080,"password_ref":reference(1)}
        }))
        .unwrap();
        let mut jumps: Vec<JumpHostConnectParams> = serde_json::from_value(json!([
            {"host":"gateway","port":22,"username":"bob","authMethod":"password","passwordRef":reference(1)}
        ])).unwrap();
        let mock = &send;
        let ask = Arc::new(Ask::default());
        unlock::operation(
            Some(ask.clone()),
            Reason::Connect(stored.name.clone()),
            async {
                let dest =
                    Destination::ssh(Role::Target, &stored.host, stored.port, &stored.username);
                resolve_route_entries(
                    &stored,
                    Some(("password", dest)),
                    &mut jumps,
                    None,
                    |r| async move { Ok(INDEXED.read_entry(&r.entry_id, mock).await?.to_string()) },
                )
                .await
                .unwrap();
                // The proxy replaces the jump chain on a direct connection.
                let mut proxy = stored.proxy.clone();
                resolve_route_entries(&stored, None, &mut [], proxy.as_mut(), |r| async move {
                    Ok(INDEXED.read_entry(&r.entry_id, mock).await?.to_string())
                })
                .await
                .unwrap();
                INDEXED.read_entry(&refs[0].id, &send).await.unwrap();
            },
        )
        .await;
        assert_eq!(
            *ask.0.lock().unwrap(),
            vec![
                serde_json::json!(["Login", {"role":"target","host":"db","port":2222,"username":"alice"}]),
                serde_json::json!(["Bastion", {"role":"jump","host":"gateway","port":22,"username":"bob"}]),
                json!(["Bastion", {"role":"proxy","host":"::1","port":8080,"username":null}]),
                json!(["Login", null]),
            ]
        );
    }

    #[tokio::test]
    async fn approval_is_per_read_and_stale_or_cancelled_reads_fail_closed() {
        use std::{cell::RefCell, future::Future, pin::Pin, sync::Arc};
        use unlock::{Answer, PromptRequest, Reason};
        struct Ask(bool);
        impl unlock::PassphraseAsker for Ask {
            fn ask(&self, r: PromptRequest) -> Pin<Box<dyn Future<Output = Answer> + Send + '_>> {
                assert_eq!(r.provider, ProviderId::Immurok);
                assert_eq!(r.reason.target(), Some("example.com"));
                assert_eq!(r.server.as_deref(), Some("Login"));
                Box::pin(async move {
                    if self.0 {
                        Answer::Approved
                    } else {
                        Answer::Cancelled
                    }
                })
            }
        }
        for (protocol, cache, list, reply) in [
            (INDEXED, CACHE, format!("OK:[{ROW}]"), "OK: example "),
            (
                Protocol::cli(false),
                "LIST:api",
                "OK\nLogin".into(),
                "OK: example ",
            ),
            (
                Protocol::cli(true),
                "LIST:api",
                "OK:1\nLogin\n\n".into(),
                "OK: example \n",
            ),
        ] {
            assert_eq!(protocol.cache, cache);
            let id = (protocol.parse)(&list).unwrap().remove(0).id;
            for (approved, change_at, reads) in
                [(false, 0, 0), (true, 2, 0), (true, 4, 1), (true, 0, 1)]
            {
                let calls = RefCell::new(Vec::new());
                let send = async |cmd: &str, _: u64, _: u64| {
                    let mut log = calls.borrow_mut();
                    log.push(cmd.to_owned());
                    let line = match cmd {
                        c if c == cache && log.len() == change_at => list.replace("Login", "Other"),
                        c if c == cache => list.clone(),
                        "GET:api:Login" => reply.into(),
                        _ => panic!("unexpected command"),
                    };
                    Ok(Zeroizing::new(line))
                };
                let result = unlock::operation(
                    Some(Arc::new(Ask(approved))),
                    Reason::Connect("example.com".into()),
                    protocol.read_entry(&id, send),
                )
                .await;
                assert_eq!(
                    calls
                        .borrow()
                        .iter()
                        .filter(|s| s.starts_with("GET:"))
                        .count(),
                    reads
                );
                if approved && change_at == 0 {
                    assert_eq!(&**result.unwrap(), " example ");
                } else {
                    assert!(result.is_err());
                }
            }
        }
    }

    #[tokio::test]
    async fn locking_invalidates_an_outstanding_read_before_it_can_reach_the_socket() {
        let (stop, receiver) = watch::channel(());
        let provider = Immurok {
            enabled: true,
            stop: receiver,
        };
        stop.send_replace(());
        let mut id = "a".repeat(64);
        if !LOCAL.accepts(&id) {
            id.insert_str(0, NAMED);
        }
        let result = provider.resolve(&id, None).await;
        assert!(matches!(result, Err(Failure::Other(message)) if message == CANCELLED));
    }

    #[tokio::test]
    async fn no_window_cannot_approve_a_read() {
        assert!(!unlock::approve_immurok("Login").await);
    }
}
