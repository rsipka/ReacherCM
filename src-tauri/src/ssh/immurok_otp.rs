//! Linux Immurok TOTP for an explicitly selected SSH keyboard challenge.
//! No generic code-reading IPC. Only the pending SSH exchange gets the code.
use super::prompt::{self, Field, Kind};
use crate::state::AppState;
use zeroize::Zeroizing;

const UNAVAILABLE: &str = "Immurok unavailable";
const STALE: &str = "SSH prompt closed or account changed";

// The same saved session can connect through several hosts, or as another
// user. Scope the preference to this login, not the whole route or window.
tokio::task_local! {
    static LOGIN: Option<String>;
}

fn digest(value: serde_json::Value) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(value.to_string().as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub(super) async fn with_login<T>(
    session: Option<&str>,
    host: &str,
    port: u16,
    username: &str,
    login: impl std::future::Future<Output = T>,
) -> T {
    let scope = session
        .filter(|s| !s.is_empty())
        .map(|id| digest(serde_json::json!([id, host, port, username])));
    LOGIN.scope(scope, login).await
}

pub(super) fn current_scope() -> Option<String> {
    LOGIN.try_with(Clone::clone).ok().flatten()
}

#[derive(serde::Serialize)]
pub struct Choices {
    scope: Option<String>,
    accounts: Vec<Choice>,
}

#[derive(serde::Serialize)]
struct Choice {
    account: Account,
    id: String,
}

fn choices(scope: Option<String>, accounts: Vec<Account>) -> Choices {
    let accounts = accounts
        .into_iter()
        .map(|account| {
            // The local preference stores only fingerprints. A renamed entry or
            // reused slot must not be suggested on the strength of its index.
            let id = digest(serde_json::json!([
                scope,
                account.index,
                account.name,
                account.service
            ]));
            Choice { account, id }
        })
        .collect();
    Choices { scope, accounts }
}

pub(super) fn is_otp(text: &str) -> bool {
    static OTP: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    OTP.get_or_init(|| regex::Regex::new(
        r"(?i)\b(?:t?otp|one[ -]?time[ -]?(?:password|passcode|code|token)|(?:verification|authenticator|2fa|mfa|security)[ -]code)\b"
    ).unwrap()).is_match(text)
}

// Only one identifiable field per challenge. Other fields remain manual.
pub(super) fn field(kind: Kind, fields: &[Field]) -> Option<usize> {
    if kind != Kind::Keyboard {
        return None;
    }
    let mut candidates = fields.iter().enumerate().filter(|(_, f)| is_otp(&f.text));
    let (index, _) = candidates.next()?;
    candidates.next().is_none().then_some(index)
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize, PartialEq, Eq)]
pub struct Account {
    index: u8,
    name: String,
    #[serde(default)]
    service: String,
}

fn safe_label(label: &str) -> bool {
    label.len() <= 256
        && label.trim() == label
        && !label.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

fn accounts(line: &str) -> Result<Vec<Account>, String> {
    let entries: Vec<serde_json::Value> =
        serde_json::from_str(line.strip_prefix("OK:").ok_or(UNAVAILABLE)?)
            .map_err(|_| UNAVAILABLE)?;
    let mut out = Vec::new();
    for entry in entries.into_iter().filter(|e| e["category"] == "otp") {
        let item: Account = serde_json::from_value(entry).map_err(|_| UNAVAILABLE)?;
        // GET:otp addresses entries by name. Duplicates are ambiguous.
        if item.name.is_empty()
            || !safe_label(&item.name)
            || !safe_label(&item.service)
            || out
                .iter()
                .any(|a: &Account| a.name == item.name || a.index == item.index)
        {
            return Err(UNAVAILABLE.into());
        }
        out.push(item);
    }
    Ok(out)
}

fn code(line: &str) -> Result<&str, String> {
    line.strip_prefix("OK:")
        .filter(|s| s.len() == 6 && s.bytes().all(|c| c.is_ascii_digit()))
        .ok_or_else(|| UNAVAILABLE.into())
}

#[cfg(target_os = "linux")]
fn socket() -> std::path::PathBuf {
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
async fn exchange(
    mut stream: impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    command: &str,
    limit: u64,
) -> Result<Zeroizing<String>, String> {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    stream
        .write_all(format!("{command}\n").as_bytes())
        .await
        .map_err(|_| UNAVAILABLE)?;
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
async fn request(command: &str, limit: u64, seconds: u64) -> Result<Zeroizing<String>, String> {
    tokio::time::timeout(std::time::Duration::from_secs(seconds), async {
        let stream = tokio::net::UnixStream::connect(socket())
            .await
            .map_err(|_| UNAVAILABLE)?;
        exchange(stream, command, limit).await
    })
    .await
    .map_err(|_| UNAVAILABLE)?
}

#[cfg(not(target_os = "linux"))]
async fn request(_: &str, _: u64, _: u64) -> Result<Zeroizing<String>, String> {
    Err(UNAVAILABLE.into())
}

async fn list() -> Result<Vec<Account>, String> {
    let line = request("KEY:CACHE:names", 65536, 5).await?;
    accounts(&line)
}

#[tauri::command]
pub async fn immurok_otp_accounts(
    state: tauri::State<'_, AppState>,
    prompt_id: String,
) -> Result<Choices, String> {
    if prompt::otp_slot(&prompt_id).is_none() || state.vault_manager.lock().await.is_locked() {
        return Err(STALE.into());
    }
    let accounts = list().await?;
    if prompt::otp_slot(&prompt_id).is_none() || state.vault_manager.lock().await.is_locked() {
        return Err(STALE.into());
    }
    Ok(choices(prompt::otp_scope(&prompt_id), accounts))
}

#[tauri::command]
pub async fn ssh_answer_immurok_otp(
    state: tauri::State<'_, AppState>,
    prompt_id: String,
    account: Account,
    mut answers: Vec<String>,
) -> Result<(), String> {
    with_device(&prompt_id, async {
        let (slot, count) = prompt::otp_slot(&prompt_id).ok_or(STALE)?;
        if answers.len() != count
            || !answers[slot].is_empty()
            || state.vault_manager.lock().await.is_locked()
        {
            return Err(STALE.into());
        }
        // Recheck the device's cache before requesting a touch. A name from
        // the webview is never interpolated into a command without validation.
        if !list().await?.contains(&account) || prompt::otp_slot(&prompt_id).is_none() {
            return Err(STALE.into());
        }
        let reply = request(&format!("GET:otp:{}", account.name), 64, 40).await?;
        let otp = code(&reply)?;
        let vault = state.vault_manager.lock().await;
        if vault.is_locked() || prompt::otp_slot(&prompt_id).is_none() {
            return Err(STALE.into());
        }
        answers[slot] = otp.to_owned();
        prompt::resolve(&prompt_id, Some(answers));
        Ok(())
    })
    .await
}

/// Dropping the operation closes its socket and releases the device. Allow
/// a retry to queue briefly while a just-cancelled task is waking up.
pub(super) async fn with_device(
    id: &str,
    operation: impl std::future::Future<Output = Result<(), String>>,
) -> Result<(), String> {
    static BUSY: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let mut lifetime = prompt::lifetime(id).ok_or(STALE)?;
    tokio::select! {
        biased;
        _ = lifetime.changed() => Err(STALE.into()),
        result = async {
            let _guard = tokio::time::timeout(std::time::Duration::from_secs(1), BUSY.lock())
                .await.map_err(|_| UNAVAILABLE)?;
            operation.await
        } => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn preference_is_local_to_a_saved_login_and_exact_account() {
        async fn scope(s: Option<&str>, host: &str, port: u16, user: &str) -> Option<String> {
            with_login(s, host, port, user, async { current_scope() }).await
        }
        let first = scope(Some("a"), "server", 22, "user").await;
        assert!(first.is_some());
        assert_eq!(first, scope(Some("a"), "server", 22, "user").await);
        assert_ne!(first, scope(Some("b"), "server", 22, "user").await);
        assert_ne!(first, scope(Some("a"), "jump", 22, "user").await);
        assert_ne!(first, scope(Some("a"), "server", 2222, "user").await);
        assert_ne!(first, scope(Some("a"), "server", 22, "other").await);
        assert_eq!(scope(None, "server", 22, "user").await, None);
        assert_eq!(current_scope(), None);
        let id = |index, name: &str, service: &str| {
            choices(
                first.clone(),
                vec![Account {
                    index,
                    name: name.into(),
                    service: service.into(),
                }],
            )
            .accounts
            .remove(0)
            .id
        };
        let saved = id(1, "Work", "SSH");
        assert_ne!(saved, id(2, "Work", "SSH"));
        assert_ne!(saved, id(1, "Other", "SSH"));
        assert_ne!(saved, id(1, "Work", "VPN"));
    }

    #[test]
    fn only_a_single_otp_field_in_a_keyboard_challenge_is_eligible() {
        let f = |text: &str| Field {
            text: text.into(),
            echo: false,
        };
        for text in [
            "OTP:",
            "TOTP code",
            "Verification code:",
            "One-time password:",
            "Enter MFA code",
        ] {
            assert_eq!(field(Kind::Keyboard, &[f("Password:"), f(text)]), Some(1));
            assert_eq!(field(Kind::Password, &[f(text)]), None);
        }
        assert_eq!(field(Kind::Keyboard, &[f("OTP"), f("OTP")]), None);
        assert_eq!(field(Kind::Keyboard, &[f("Password"), f("hotpot")]), None);
    }
    #[test]
    fn excludes_other_categories_and_rejects_ambiguous_or_unsafe_names() {
        let item = r#"{"category":"otp","name":"Work","index":1,"service":"VPN"}"#;
        let entries = accounts(&format!(r#"OK:[{item},{{"category":"api","index":1}}]"#)).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].service, "VPN");
        assert!(accounts(&format!("OK:[{item},{item}]")).is_err());
        assert!(accounts(r#"OK:[{"category":"otp","index":1,"name":"work\nSTATUS"}]"#).is_err());
        assert!(accounts("ERROR:BUSY").is_err());
    }
    #[test]
    fn only_six_digits_and_no_daemon_output_in_errors() {
        assert_eq!(code("OK:001234").unwrap(), "001234");
        for bad in [
            "ERROR:123456",
            "OK:12345",
            "OK:1234567",
            "OK:12345a",
            "OK:123456\n",
        ] {
            assert_eq!(code(bad).unwrap_err(), UNAVAILABLE);
        }
    }
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn fake_companion_receives_only_the_selected_name() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let (stream, mut client) = tokio::io::duplex(128);
        let server = tokio::spawn(async move {
            let mut line = String::new();
            BufReader::new(&mut client)
                .read_line(&mut line)
                .await
                .unwrap();
            assert_eq!(line, "GET:otp:Work\n");
            client.write_all(b"OK:001234\n").await.unwrap();
        });
        let result = exchange(stream, "GET:otp:Work", 64).await.unwrap();
        assert_eq!(code(&result).unwrap(), "001234");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn ssh_partial_password_success_asks_for_a_second_factor() {
        check_login("One-time password:", true, Some(0)).await;
    }

    #[tokio::test]
    async fn unknown_hidden_challenges_ask_even_with_a_saved_password() {
        check_login("Passcode:", false, None).await;
        check_login("Ověřovací kód:", false, None).await;
    }

    async fn check_login(label: &'static str, partial: bool, slot: Option<usize>) {
        use super::super::client::{login, AuthParams, HopOptions};
        use russh::server::{Auth, Response};
        use std::{borrow::Cow, sync::Arc, time::Duration};

        struct Server(&'static str, bool);
        impl russh::server::Handler for Server {
            type Error = russh::Error;

            async fn auth_password(
                &mut self,
                _: &str,
                password: &str,
            ) -> Result<Auth, Self::Error> {
                assert_eq!(password, "first factor");
                let mut next = russh::MethodSet::empty();
                next.push(russh::MethodKind::KeyboardInteractive);
                Ok(Auth::Reject {
                    partial_success: self.1,
                    proceed_with_methods: Some(next),
                })
            }

            async fn auth_keyboard_interactive<'a>(
                &'a mut self,
                _: &str,
                _: &str,
                response: Option<Response<'a>>,
            ) -> Result<Auth, Self::Error> {
                if let Some(mut response) = response {
                    assert_eq!(response.next().unwrap().as_ref(), b"001234");
                    return Ok(Auth::Accept);
                }
                Ok(Auth::Partial {
                    name: "Second factor".into(),
                    instructions: "".into(),
                    prompts: Cow::Owned(vec![(self.0.into(), false)]),
                })
            }
        }

        struct Client(Option<usize>);
        impl russh::client::Handler for Client {
            type Error = russh::Error;
            async fn check_server_key(
                &mut self,
                _: &russh::keys::PublicKeyOrCertificate,
            ) -> Result<bool, Self::Error> {
                Ok(true)
            }
        }
        impl prompt::Asker for Client {
            fn ask<'a>(
                &'a self,
                host: &'a str,
                _: u16,
                kind: Kind,
                _: &'a str,
                _: &'a str,
                fields: Vec<Field>,
            ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<Vec<String>>> + Send + 'a>>
            {
                assert_eq!(host, "ssh.example.com");
                assert_eq!(field(kind, &fields), self.0);
                assert!(current_scope().is_some());
                Box::pin(async { Some(vec!["001234".into()]) })
            }
        }

        let (client, server) = tokio::io::duplex(16 * 1024);
        let config = russh::server::Config {
            auth_rejection_time: Duration::ZERO,
            keys: vec![russh::keys::PrivateKey::random(
                &mut rand::rng(),
                russh::keys::Algorithm::Ed25519,
            )
            .unwrap()],
            ..Default::default()
        };
        let task = tokio::spawn(async move {
            russh::server::run_stream(Arc::new(config), server, Server(label, partial))
                .await
                .unwrap()
                .await
        });
        let mut handle = russh::client::connect_stream(
            Arc::new(russh::client::Config::default()),
            client,
            Client(slot),
        )
        .await
        .unwrap();
        let auth = AuthParams {
            password: Some("first factor".into()),
            key: None,
            allow_agent: false,
        };
        let opts = HopOptions {
            trust: Some(crate::ssh::session_hostkeys::SessionTrust::new(
                "saved",
                vec![],
            )),
            ..Default::default()
        };
        let result = tokio::time::timeout(
            Duration::from_secs(5),
            login(
                &mut handle,
                "user",
                &auth,
                &opts,
                Some(&Client(slot)),
                "ssh.example.com",
                22,
            ),
        )
        .await
        .unwrap();
        assert!(result.unwrap().into_result().is_ok());
        task.abort();
    }
}
