//! Logins from saved credentials, for an Ansible run.
//!
//! A project names which saved credential logs in to which hosts or groups
//! (or all hosts). Nothing of it is written into the project: at run time
//! the credentials are read from the vault and handed to Ansible as a
//! second inventory source, a small YAML file next to the run, together
//! with any key as a file only this user can read. Both are removed when
//! the run ends. Ansible merges inventory sources in order, so these
//! variables join the project's own inventory.
//!
//! Every value is written `!unsafe`, so a password with `{{` in it is
//! taken as it is and never as a Jinja template.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Which part of the inventory a login is for.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum LoginTarget {
    All,
    Group,
    Host,
}

/// One rule: this saved credential logs in to this host, group or all.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AnsibleLogin {
    pub target: LoginTarget,
    /// The host or group name; empty for all hosts.
    #[serde(default)]
    pub name: String,
    pub credential_id: String,
    /// Also give the password to `become` (sudo).
    #[serde(default)]
    pub become_password: bool,
}

/// A login with its secrets read: the variables to give, and the key to
/// stage as a file (its variable is filled in once the file has a path).
pub struct Resolved {
    pub target: LoginTarget,
    pub name: String,
    pub vars: BTreeMap<String, String>,
    /// An OpenSSH private key without a passphrase, to stage.
    pub key: Option<String>,
}

pub const KEY_VAR: &str = "ansible_ssh_private_key_file";

/// Uses password auth, which needs `sshpass` where Ansible runs.
pub fn needs_sshpass(logins: &[Resolved]) -> bool {
    logins.iter().any(|l| l.vars.contains_key("ansible_password"))
}

/// A YAML double-quoted scalar. JSON string escaping is valid there.
fn quoted(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
}

fn vars_block(out: &mut String, indent: usize, vars: &BTreeMap<String, String>) {
    let pad = " ".repeat(indent);
    for (k, v) in vars {
        out.push_str(&format!("{}{}: !unsafe {}\n", pad, quoted(k), quoted(v)));
    }
}

/// The inventory source carrying the logins. `key_paths[i]` is where the
/// i-th login's key was staged, when it has one.
pub fn overlay_yaml(logins: &[Resolved], key_paths: &[Option<String>]) -> String {
    let with_key = |i: usize, l: &Resolved| -> BTreeMap<String, String> {
        let mut vars = l.vars.clone();
        if let Some(Some(p)) = key_paths.get(i) {
            vars.insert(KEY_VAR.into(), p.clone());
        }
        vars
    };
    let mut all_vars = BTreeMap::new();
    let mut hosts: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut groups: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for (i, l) in logins.iter().enumerate() {
        let vars = with_key(i, l);
        match l.target {
            LoginTarget::All => all_vars.extend(vars),
            LoginTarget::Host => hosts.entry(l.name.clone()).or_default().extend(vars),
            LoginTarget::Group => groups.entry(l.name.clone()).or_default().extend(vars),
        }
    }
    let mut out = String::from("# Logins from Reacher CM saved credentials, for this run only.\nall:\n");
    if !all_vars.is_empty() {
        out.push_str("  vars:\n");
        vars_block(&mut out, 4, &all_vars);
    }
    if !hosts.is_empty() {
        out.push_str("  hosts:\n");
        for (h, vars) in &hosts {
            out.push_str(&format!("    {}:\n", quoted(h)));
            vars_block(&mut out, 6, vars);
        }
    }
    if !groups.is_empty() {
        out.push_str("  children:\n");
        for (g, vars) in &groups {
            out.push_str(&format!("    {}:\n      vars:\n", quoted(g)));
            vars_block(&mut out, 8, vars);
        }
    }
    out
}

/// A key as Ansible's ssh can read it with no one to type a passphrase:
/// decrypted, in OpenSSH format.
pub fn unlocked_key(material: &str, passphrase: Option<&str>) -> Result<String, String> {
    let key = crate::ssh::client::decode_key(material, passphrase)
        .map_err(|e| format!("The key could not be opened: {}", e))?;
    let text = key
        .to_openssh(russh::keys::ssh_key::LineEnding::LF)
        .map_err(|e| format!("The key could not be written: {}", e))?;
    Ok(text.to_string())
}

/// Read the project's logins from the saved credentials.
pub async fn resolve(state: &crate::state::AppState, logins: &[AnsibleLogin]) -> Result<Vec<Resolved>, String> {
    use crate::state::AuthMethod;
    if logins.is_empty() {
        return Ok(Vec::new());
    }
    let credentials = {
        let manager = state.vault_manager.lock().await;
        Box::pin(crate::ipc::saved_credential_commands::read_credentials(&manager)).await
    };
    let mut out = Vec::new();
    for login in logins {
        let cred = credentials
            .iter()
            .find(|c| c.id == login.credential_id)
            .ok_or_else(|| format!("The saved credential for {} is gone or in a vault that is not open.", describe(login)))?;
        let method = Box::pin(crate::pwmanager::fill_auth_method(state, &cred.auth_method))
            .await
            .map_err(|e| format!("{}: {}", cred.name, e))?;
        let mut vars = BTreeMap::new();
        if !cred.username.trim().is_empty() {
            vars.insert("ansible_user".to_string(), cred.username.trim().to_string());
        }
        let mut key = None;
        match &method {
            AuthMethod::Password { password, .. } => {
                let pw = password.clone().filter(|p| !p.is_empty()).ok_or_else(|| format!("{}: the credential has no saved password.", cred.name))?;
                if login.become_password {
                    vars.insert("ansible_become_password".to_string(), pw.clone());
                }
                vars.insert("ansible_password".to_string(), pw);
            }
            AuthMethod::Key { path, passphrase, key_content, key_id, .. } => {
                let (source, stored) = match key_content.clone().filter(|k| !k.trim().is_empty()) {
                    Some(k) => (Some(crate::ssh::client::KeySource::Material(k)), None),
                    None => Box::pin(crate::ipc::ssh_commands::resolve_key_source(state, key_id.clone(), path.clone())).await?,
                };
                let pass = passphrase.clone().filter(|p| !p.is_empty()).or(stored);
                match &source {
                    Some(crate::ssh::client::KeySource::Material(m)) => key = Some(unlocked_key(m, pass.as_deref())?),
                    Some(crate::ssh::client::KeySource::Path(p)) => {
                        if pass.is_some() {
                            // A key file with a passphrase: open it here, so
                            // the run does not stop to ask.
                            let m = std::fs::read_to_string(p).map_err(|e| format!("{}: {}", p, e))?;
                            key = Some(unlocked_key(&m, pass.as_deref())?);
                        } else {
                            vars.insert(KEY_VAR.to_string(), p.clone());
                        }
                    }
                    None => return Err(format!("{}: the credential has no key.", cred.name)),
                }
            }
            AuthMethod::Agent { agent_key: Some(_) } => return Err("Ansible cannot enforce an SSH agent key pin".into()),
            AuthMethod::Agent { agent_key: None } => {}
        }
        out.push(Resolved { target: login.target, name: login.name.clone(), vars, key });
    }
    Ok(out)
}

/// The files of a run's logins: the inventory source `logins.yml` and one
/// `key-N` per staged key, with the keys' paths written as `{key_dir}/key-N`
/// (where the files will be when Ansible reads them).
pub fn stage_files(logins: &[Resolved], key_dir: &str) -> Vec<(String, String)> {
    let mut files = Vec::new();
    let mut paths = Vec::new();
    for (i, l) in logins.iter().enumerate() {
        match &l.key {
            Some(k) => {
                let name = format!("key-{}", i);
                paths.push(Some(format!("{}/{}", key_dir.trim_end_matches('/'), name)));
                files.push((name, k.clone()));
            }
            None => paths.push(None),
        }
    }
    files.insert(0, (OVERLAY_FILE.to_string(), overlay_yaml(logins, &paths)));
    files
}

pub const OVERLAY_FILE: &str = "logins.yml";

/// Write staged files into a fresh folder only this user can open. The
/// caller removes the folder when the run ends.
pub fn write_local_stage(files: &[(String, String)]) -> Result<std::path::PathBuf, String> {
    use std::io::Write;
    let dir = crate::app_data_dir().join("tmp").join(format!("run-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    }
    for (name, body) in files {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(dir.join(name)).map_err(|e| e.to_string())?;
        f.write_all(body.as_bytes()).map_err(|e| e.to_string())?;
    }
    Ok(dir)
}

/// `args` with `-i overlay` right after the user's own inventory, so the
/// logins are merged over it.
pub fn with_overlay(mut args: Vec<String>, inventory: &str, overlay: &str) -> Vec<String> {
    let at = args
        .windows(2)
        .position(|w| w[0] == "-i" && w[1] == inventory)
        .map(|i| i + 2)
        .unwrap_or(args.len());
    args.insert(at, overlay.to_string());
    args.insert(at, "-i".to_string());
    args
}

fn describe(login: &AnsibleLogin) -> String {
    match login.target {
        LoginTarget::All => "all hosts".to_string(),
        _ => login.name.clone(),
    }
}

/// The project's Ansible Vault password from a saved credential.
pub async fn vault_password_from(state: &crate::state::AppState, credential_id: &str) -> Result<String, String> {
    use crate::state::AuthMethod;
    let credentials = {
        let manager = state.vault_manager.lock().await;
        Box::pin(crate::ipc::saved_credential_commands::read_credentials(&manager)).await
    };
    let cred = credentials
        .iter()
        .find(|c| c.id == credential_id)
        .ok_or("The saved credential with the Ansible Vault password is gone or in a vault that is not open.")?;
    match &mut Box::pin(crate::pwmanager::fill_auth_method(state, &cred.auth_method)).await? {
        AuthMethod::Password { password: Some(p), .. } if !p.is_empty() => Ok(std::mem::take(p)),
        _ => Err(format!("{}: the credential has no saved password.", cred.name)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staged_files_point_at_their_keys() {
        let logins = vec![
            r(LoginTarget::All, "", &[("ansible_user", "deploy")], false),
            r(LoginTarget::Group, "web", &[("ansible_user", "web")], true),
        ];
        let files = stage_files(&logins, "/tmp/run/");
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].0, "logins.yml");
        assert!(files[0].1.contains("\"ansible_ssh_private_key_file\": !unsafe \"/tmp/run/key-1\""));
        assert_eq!(files[1].0, "key-1");
    }

    #[test]
    fn the_overlay_follows_the_inventory() {
        let args: Vec<String> = ["site.yml", "-i", "hosts.ini", "--check"].iter().map(|s| s.to_string()).collect();
        assert_eq!(with_overlay(args, "hosts.ini", "/s/logins.yml"), ["site.yml", "-i", "hosts.ini", "-i", "/s/logins.yml", "--check"]);
    }

    fn r(target: LoginTarget, name: &str, vars: &[(&str, &str)], key: bool) -> Resolved {
        Resolved {
            target,
            name: name.into(),
            vars: vars.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            key: key.then(|| "KEY".to_string()),
        }
    }

    #[test]
    fn overlay_puts_each_login_where_it_belongs() {
        let logins = vec![
            r(LoginTarget::All, "", &[("ansible_user", "deploy")], false),
            r(LoginTarget::Group, "web", &[("ansible_password", "p{{w}}\"x")], false),
            r(LoginTarget::Host, "db1", &[("ansible_user", "postgres")], true),
        ];
        let yaml = overlay_yaml(&logins, &[None, None, Some("/tmp/k0".into())]);
        assert_eq!(
            yaml,
            "# Logins from Reacher CM saved credentials, for this run only.\nall:\n  vars:\n    \"ansible_user\": !unsafe \"deploy\"\n  hosts:\n    \"db1\":\n      \"ansible_ssh_private_key_file\": !unsafe \"/tmp/k0\"\n      \"ansible_user\": !unsafe \"postgres\"\n  children:\n    \"web\":\n      vars:\n        \"ansible_password\": !unsafe \"p{{w}}\\\"x\"\n"
        );
        assert!(needs_sshpass(&logins));
    }

    #[test]
    fn a_passphrase_key_is_opened_for_the_run() {
        use russh::keys::ssh_key::PrivateKey;
        let made = crate::ssh::keygen::generate(crate::ssh::keygen::KeyKind::Ed25519, "test", Some("secret")).unwrap();
        let locked = made.private_openssh.to_string();
        assert!(PrivateKey::from_openssh(&locked).unwrap().is_encrypted());
        let open = unlocked_key(&locked, Some("secret")).unwrap();
        assert!(open.starts_with("-----BEGIN OPENSSH PRIVATE KEY-----"));
        let back = PrivateKey::from_openssh(&open).unwrap();
        assert!(!back.is_encrypted());
        assert_eq!(back.public_key().to_openssh().unwrap(), made.public_openssh.to_string());
        assert!(unlocked_key(&locked, Some("wrong")).is_err());
    }
}
