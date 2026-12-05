//! Environment variables from saved credentials, for an OpenTofu or
//! Terraform run.
//!
//! Providers read their logins from the environment (`AWS_SECRET_ACCESS_KEY`,
//! `PROXMOX_VE_PASSWORD`, `HCLOUD_TOKEN`, `TF_VAR_…`). A project names
//! which saved credential fills which variable; the values are read from
//! the vault for each run and given only to that process, never written
//! into the project's files.

use crate::state::AuthMethod;
use crate::tofu::types::{SecretPart, TofuSecretEnv};

/// A variable name a shell and the program accept: letters, digits and
/// `_`, not starting with a digit.
pub fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Check and tidy the list a person saved.
pub fn clean(entries: Vec<TofuSecretEnv>) -> Result<Vec<TofuSecretEnv>, String> {
    let mut out: Vec<TofuSecretEnv> = Vec::new();
    for mut e in entries {
        e.name = e.name.trim().to_string();
        if !valid_name(&e.name) {
            return Err(format!("“{}” is not a variable name: use letters, digits and _.", e.name));
        }
        if e.credential_id.trim().is_empty() {
            return Err(format!("Pick a saved credential for {}.", e.name));
        }
        if out.iter().any(|o| o.name == e.name) {
            return Err(format!("{} is in the list twice.", e.name));
        }
        out.push(e);
    }
    Ok(out)
}

/// The value one part of a credential gives. `key` opens a key file or
/// embedded key into OpenSSH text.
fn part_value(name: &str, username: &str, method: &AuthMethod, part: SecretPart, key: impl FnOnce() -> Result<String, String>) -> Result<String, String> {
    match part {
        SecretPart::Username => {
            let u = username.trim();
            if u.is_empty() {
                return Err(format!("{}: the credential has no user name.", name));
            }
            Ok(u.to_string())
        }
        SecretPart::Password => match method {
            AuthMethod::Password { password: Some(p), .. } if !p.is_empty() => Ok(p.clone()),
            _ => Err(format!("{}: the credential has no saved password.", name)),
        },
        SecretPart::PrivateKey => match method {
            AuthMethod::Key { .. } => key(),
            _ => Err(format!("{}: the credential has no key.", name)),
        },
    }
}

/// Read the project's variables from the saved credentials.
pub async fn resolve(state: &crate::state::AppState, entries: &[TofuSecretEnv]) -> Result<Vec<(String, String)>, String> {
    if entries.is_empty() {
        return Ok(Vec::new());
    }
    let credentials = {
        let manager = state.vault_manager.lock().await;
        Box::pin(crate::ipc::saved_credential_commands::read_credentials(&manager)).await
    };
    let mut out = Vec::new();
    for e in entries {
        let cred = credentials
            .iter()
            .find(|c| c.id == e.credential_id)
            .ok_or_else(|| format!("The saved credential for {} is gone or in a vault that is not open.", e.name))?;
        let method = Box::pin(crate::pwmanager::fill_auth_method(state, &cred.auth_method))
            .await
            .map_err(|err| format!("{}: {}", cred.name, err))?;
        // Only a private key needs opening, and only when asked for.
        let opened_key = if e.part == SecretPart::PrivateKey {
            Some(open_key(state, &cred.name, &method).await)
        } else {
            None
        };
        let key = || opened_key.unwrap_or_else(|| Err(format!("{}: the credential has no key.", cred.name)));
        let value = part_value(&cred.name, &cred.username, &method, e.part, key)?;
        out.push((e.name.clone(), value));
    }
    Ok(out)
}

/// A credential's key as OpenSSH text with no passphrase: embedded, from
/// the vault's imported keys, or from its file.
async fn open_key(state: &crate::state::AppState, cred_name: &str, method: &AuthMethod) -> Result<String, String> {
    let AuthMethod::Key { path, passphrase, key_content, key_id, .. } = method else {
        return Err(format!("{}: the credential has no key.", cred_name));
    };
    let (source, stored) = match key_content.clone().filter(|k| !k.trim().is_empty()) {
        Some(k) => (Some(crate::ssh::client::KeySource::Material(k)), None),
        None => Box::pin(crate::ipc::ssh_commands::resolve_key_source(state, key_id.clone(), path.clone())).await?,
    };
    let pass = passphrase.clone().filter(|p| !p.is_empty()).or(stored);
    let material = match &source {
        Some(crate::ssh::client::KeySource::Material(m)) => m.clone(),
        Some(crate::ssh::client::KeySource::Path(p)) => {
            let p = crate::ssh::client::expand_tilde(p);
            std::fs::read_to_string(&p).map_err(|err| format!("{}: {}", p.display(), err))?
        }
        None => return Err(format!("{}: the credential has no key.", cred_name)),
    };
    crate::ansible::logins::unlocked_key(&material, pass.as_deref()).map_err(|err| format!("{}: {}", cred_name, err))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, cred: &str) -> TofuSecretEnv {
        TofuSecretEnv { name: name.into(), credential_id: cred.into(), part: SecretPart::Password }
    }

    #[test]
    fn names_must_be_variable_names() {
        assert!(valid_name("AWS_SECRET_ACCESS_KEY"));
        assert!(valid_name("TF_VAR_pm_password"));
        assert!(valid_name("_x1"));
        assert!(!valid_name("1X"));
        assert!(!valid_name("A-B"));
        assert!(!valid_name("A B"));
        assert!(!valid_name(""));
    }

    #[test]
    fn clean_trims_and_refuses_bad_or_twice() {
        let got = clean(vec![entry(" HCLOUD_TOKEN ", "c1")]).unwrap();
        assert_eq!(got[0].name, "HCLOUD_TOKEN");
        assert!(clean(vec![entry("A-B", "c1")]).is_err());
        assert!(clean(vec![entry("A", "")]).is_err());
        assert!(clean(vec![entry("A", "c1"), entry("A", "c2")]).is_err());
    }

    #[test]
    fn parts_come_from_the_right_place() {
        let pw = AuthMethod::Password { password: Some("s3cret".into()), password_ref: None };
        let no_key = || -> Result<String, String> { panic!("key not wanted") };
        assert_eq!(part_value("c", " deploy ", &pw, SecretPart::Username, no_key).unwrap(), "deploy");
        assert_eq!(part_value("c", "", &pw, SecretPart::Password, no_key).unwrap(), "s3cret");
        assert!(part_value("c", "", &pw, SecretPart::Username, no_key).is_err());
        assert!(part_value("c", "", &pw, SecretPart::PrivateKey, no_key).is_err());
        let empty = AuthMethod::Password { password: None, password_ref: None };
        assert!(part_value("c", "", &empty, SecretPart::Password, no_key).is_err());
    }
}
