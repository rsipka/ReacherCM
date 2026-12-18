//! Generate on the device through the installed Linux companion. The agent
//! provides the public keys, including the fingerprint used for verification.
use super::userauth::AgentKey;
use russh::keys::{HashAlg, PublicKey};

pub(crate) fn deployment_pin(line: &str) -> Result<AgentKey, String> {
    let key = PublicKey::from_openssh(line).map_err(|_| "Invalid Immurok public key")?;
    let canonical = PublicKey::new(key.key_data().clone(), "")
        .to_openssh()
        .map_err(|e| e.to_string())?;
    if canonical != line {
        return Err("Expected one public key without a comment".into());
    }
    Ok(AgentKey {
        immurok: true,
        fingerprint: key.fingerprint(HashAlg::Sha256).to_string(),
    })
}

fn valid_name(name: &str) -> bool {
    (1..=24).contains(&name.len())
        && name.trim() == name
        && !name.starts_with('-')
        && !name.chars().any(char::is_control)
}

#[tauri::command]
pub async fn immurok_generate_ssh(
    state: tauri::State<'_, crate::state::AppState>,
    name: String,
) -> Result<String, String> {
    if !cfg!(target_os = "linux") || !valid_name(&name) {
        return Err(
            "Use a key name of 1–24 bytes on Linux, without a leading dash or control characters."
                .into(),
        );
    }
    if state.vault_manager.lock().await.is_locked() {
        return Err("Vault is locked.".into());
    }
    generate(&name).await
}

#[cfg(not(target_os = "linux"))]
async fn generate(_: &str) -> Result<String, String> {
    Err("Immurok key generation requires Linux".into())
}

#[cfg(target_os = "linux")]
async fn generate(name: &str) -> Result<String, String> {
    use super::userauth::ssh_agent_keys;
    use std::process::Stdio;
    use tokio::time::{sleep, timeout, Duration};

    static BUSY: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _guard = BUSY
        .try_lock()
        .map_err(|_| "Immurok key generation is already running")?;
    let cli = ["/usr/bin/immurok-cli", "/usr/local/bin/immurok-cli"]
        .into_iter()
        .find(|path| std::path::Path::new(path).is_file())
        .ok_or("Install the Immurok Linux companion first.")?;
    let before = ssh_agent_keys(true).await?;
    if before.iter().any(|key| key.label == name) {
        return Err("An Immurok key already has this name.".into());
    }
    // Never use a shell, accept a client-supplied executable or log CLI output.
    let mut command = tokio::process::Command::new(cli);
    command
        .args(["key", "generate-ssh", name])
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let uncertain =
        "Could not confirm key generation. Refresh the Immurok key list before retrying.";
    let status = timeout(Duration::from_secs(60), command.status())
        .await
        .map_err(|_| uncertain)?
        .map_err(|_| "Could not run immurok-cli")?;
    if !status.success() {
        return Err(uncertain.into());
    }
    // Some companion versions exit zero on failure. Never retry generation.
    // Wait only for the public identity cache to catch up.
    timeout(Duration::from_secs(8), async {
        loop {
            if let Ok(after) = ssh_agent_keys(true).await {
                let mut new = after.iter().filter(|k| {
                    k.label == name && !before.iter().any(|old| old.fingerprint == k.fingerprint)
                });
                if let (Some(key), None) = (new.next(), new.next()) {
                    return key.fingerprint.clone();
                }
            }
            sleep(Duration::from_millis(500)).await;
        }
    })
    .await
    .map_err(|_| uncertain.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generation_accepts_a_single_bounded_name() {
        assert!(valid_name("Work laptop"));
        for bad in ["", "--help", "a\nb", "  ", "ááááááááááááá"] {
            assert!(!valid_name(bad));
        }
    }

    #[test]
    fn verification_uses_the_deployed_public_line_only() {
        let line =
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl";
        let pin = deployment_pin(line).unwrap();
        assert!(pin.immurok);
        assert_eq!(
            pin.fingerprint,
            PublicKey::from_openssh(line)
                .unwrap()
                .fingerprint(HashAlg::Sha256)
                .to_string()
        );
        assert!(deployment_pin(&format!("{line} label")).is_err());
        assert!(deployment_pin(&format!("{line}\n{line}")).is_err());
    }
}
