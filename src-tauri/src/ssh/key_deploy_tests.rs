use super::*;

const LINE: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOv8vb5Bx3JcK8k4m1i3QJqgYyQvZ0n9n1kq3k4yC7mU reachercm:1a2b3c4d it's mine";
#[cfg(unix)]
const OTHER: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIB7rJdUwzmZ0Yc8f3fSg2xq7v2T0iK3m8m0pX1e4Yh1Q someone else";

#[cfg(unix)]
fn home() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

#[cfg(unix)]
fn run(home: &std::path::Path, command: &str) -> Outcome {
    let out = std::process::Command::new("sh").arg("-c").arg(command).env("HOME", home).output().unwrap();
    parse(&String::from_utf8_lossy(&out.stdout), &String::from_utf8_lossy(&out.stderr))
}

fn tilde() -> Target {
    Target::Path { path: "~/.ssh/authorized_keys".into() }
}

#[cfg(unix)]
#[test]
fn a_key_is_added_once_into_a_new_private_file() {
    let h = home();
    let add = add_command(Platform::Posix, &tilde(), LINE, "me").unwrap();
    let first = run(h.path(), &add);
    assert_eq!(first.status, Status::Added, "{first:?}");
    assert_eq!(first.backup, None);
    let file = h.path().join(".ssh/authorized_keys");
    assert_eq!(first.file.as_deref(), Some(file.to_str().unwrap()));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), format!("{LINE}\n"));
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(std::fs::metadata(h.path().join(".ssh")).unwrap().permissions().mode() & 0o777, 0o700);
    let again = run(h.path(), &add);
    assert_eq!(again.status, Status::Present);
    assert_eq!(std::fs::read_to_string(&file).unwrap().lines().count(), 1);
}

#[cfg(unix)]
#[test]
fn an_existing_file_is_backed_up_and_its_last_line_kept_whole() {
    let h = home();
    std::fs::create_dir(h.path().join(".ssh")).unwrap();
    let file = h.path().join(".ssh/authorized_keys");
    std::fs::write(&file, OTHER).unwrap(); // no newline at the end
    let out = run(h.path(), &add_command(Platform::Posix, &tilde(), LINE, "me").unwrap());
    assert_eq!(out.status, Status::Added, "{out:?}");
    let backup = out.backup.clone().unwrap();
    assert_eq!(std::fs::read_to_string(&backup).unwrap(), OTHER);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), format!("{OTHER}\n{LINE}\n"));

    // Undo removes the added entry and keeps the existing line delimiter.
    let undo = undo_command(Platform::Posix, &tilde(), LINE, "me", Some(&backup)).unwrap();
    assert_eq!(run(h.path(), &undo).status, Status::Undone);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), format!("{OTHER}\n"));
}

#[cfg(unix)]
#[test]
fn undo_without_a_backup_takes_out_only_that_key() {
    let h = home();
    std::fs::create_dir(h.path().join(".ssh")).unwrap();
    let file = h.path().join(".ssh/authorized_keys");
    std::fs::write(&file, format!("{OTHER}\n{LINE}\n")).unwrap();
    let undo = undo_command(Platform::Posix, &tilde(), LINE, "me", None).unwrap();
    assert_eq!(run(h.path(), &undo).status, Status::Undone);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), format!("{OTHER}\n"));
}

#[cfg(unix)]
#[test]
fn undo_keeps_concurrent_grants_revocations_and_similar_lines() {
    let h = home();
    std::fs::create_dir(h.path().join(".ssh")).unwrap();
    let file = h.path().join(".ssh/authorized_keys");
    std::fs::write(&file, format!("{OTHER}\n")).unwrap();
    let bare = key_body(LINE).unwrap();
    let added = run(h.path(), &add_command(Platform::Posix, &tilde(), &bare, "me").unwrap());
    assert_eq!(added.status, Status::Added);
    let undo = undo_command(Platform::Posix, &tilde(), &bare, "me", added.backup.as_deref()).unwrap();
    let prefix = format!("# {bare}\r\nrestrict {LINE}\n# příliš\n");
    let grant = "ssh-ed25519 AAAA new grant";
    std::fs::write(&file, format!("{prefix}{bare}\n{grant}")).unwrap();
    let result = run(h.path(), &undo);
    assert_eq!(result.status, Status::Undone, "{result:?}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), format!("{prefix}{grant}"));
}

#[cfg(unix)]
#[test]
fn undo_refuses_missing_edited_or_ambiguous_entries_without_writing() {
    let h = home();
    let file = h.path().join(".ssh/authorized_keys");
    let added = run(h.path(), &add_command(Platform::Posix, &tilde(), LINE, "me").unwrap());
    assert_eq!(added.status, Status::Added);
    let undo = undo_command(Platform::Posix, &tilde(), LINE, "me", None).unwrap();
    for content in [format!("{OTHER}\n"), format!("{LINE} edited\n"), format!("restrict {LINE}\n"),
                    format!("{LINE}\n{LINE}\n"), LINE.to_string()] {
        std::fs::write(&file, &content).unwrap();
        assert_eq!(run(h.path(), &undo).code.as_deref(), Some("conflict"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), content);
    }
    std::fs::remove_file(&file).unwrap();
    assert_eq!(run(h.path(), &undo).code.as_deref(), Some("conflict"));
    assert!(!file.exists());
}

#[test]
fn routeros_refuses_comment_free_keys_before_add() {
    assert!(add_command(Platform::Mikrotik, &Target::Login, &key_body(LINE).unwrap(), "me").is_err());
}

#[test]
fn a_host_without_sh_is_said_to_be_one() {
    let out = parse("bad command name sh (line 1 column 1)\n", "");
    assert_eq!(out.status, Status::Failed);
    assert_eq!(out.code.as_deref(), Some("not_posix"));
    assert!(out.detail.contains("bad command"));
}

#[test]
fn failures_carry_their_code() {
    let out = parse("@@REACHERCM-KD1\n@@FAIL sudo_password\n", "");
    assert_eq!(out.code.as_deref(), Some("sudo_password"));
    let out = parse("@@REACHERCM-KD1\r\n@@FILE C:\\x\r\n@@FAIL write Access denied\r\n", "");
    assert_eq!(out.code.as_deref(), Some("write"));
    assert_eq!(out.detail, "Access denied");
    assert_eq!(out.file.as_deref(), Some("C:\\x"));
}

#[test]
fn another_user_goes_through_sudo_after_a_check() {
    let cmd = add_command(Platform::Posix, &Target::User { name: "deploy".into() }, LINE, "me").unwrap();
    assert!(cmd.contains("&& sudo -n -H -u deploy sh -c "));
    assert!(add_command(Platform::Posix, &Target::User { name: "x; rm -rf /".into() }, LINE, "me").is_err());
    assert!(add_command(Platform::Posix, &Target::User { name: "-u".into() }, LINE, "me").is_err());
}

#[test]
fn targets_must_fit_the_platform() {
    assert!(add_command(Platform::Posix, &Target::WindowsAdmin, LINE, "me").is_err());
    assert!(add_command(Platform::Windows, &tilde(), LINE, "me").is_err());
    assert!(add_command(Platform::Mikrotik, &Target::WindowsAdmin, LINE, "me").is_err());
    assert!(add_command(Platform::Posix, &Target::Path { path: " ".into() }, LINE, "me").is_err());
}

#[test]
fn only_an_openssh_public_key_is_taken() {
    assert!(add_command(Platform::Posix, &Target::Login, "-----BEGIN OPENSSH PRIVATE KEY-----", "me").is_err());
    assert!(add_command(Platform::Posix, &Target::Login, "ssh-ed25519 AAA$(reboot)", "me").is_err());
    assert_eq!(key_body(LINE).unwrap(), "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOv8vb5Bx3JcK8k4m1i3QJqgYyQvZ0n9n1kq3k4yC7mU");
}

#[test]
fn windows_gets_an_encoded_powershell_script() {
    let cmd = add_command(Platform::Windows, &Target::WindowsAdmin, LINE, "me").unwrap();
    let b64 = cmd.strip_prefix("powershell -NoProfile -NonInteractive -EncodedCommand ").unwrap();
    let bytes = B64.decode(b64).unwrap();
    let units: Vec<u16> = bytes.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    let script = String::from_utf16(&units).unwrap();
    assert!(script.contains("$mode = 'admin'"));
    // The apostrophe in the comment is doubled inside the single quotes.
    assert!(script.contains("it''s mine"));
    assert!(script.contains("*S-1-5-32-544:F"));
}

#[test]
fn mikrotik_quotes_the_key_and_reads_its_answers() {
    let cmd = add_command(Platform::Mikrotik, &Target::Login, LINE, "admin").unwrap();
    assert!(cmd.starts_with("/user ssh-keys add user=\"admin\" key=\"ssh-ed25519 "));
    let tricky = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOv8vb5Bx3JcK8k4m1i3QJqgYyQvZ0n9n1kq3k4yC7mU a\"b$c";
    assert!(add_command(Platform::Mikrotik, &Target::Login, tricky, "admin").unwrap().ends_with("a\\\"b\\$c\""));
    let undo = undo_command(Platform::Mikrotik, &Target::Login, LINE, "admin", None).unwrap();
    assert!(undo.contains("key-owner=\"reachercm:1a2b3c4d it's mine\""));
    assert_eq!(parse_mikrotik("", "", false).status, Status::Added);
    assert_eq!(parse_mikrotik("failure: key already exists", "", false).status, Status::Present);
    assert_eq!(parse_mikrotik("expected end of command (line 1 column 30)", "", false).code.as_deref(), Some("routeros"));
}

/// Needs root, sudo and a user `kdtest`: `cargo test -- --ignored sudo_`.
#[cfg(unix)]
#[test]
#[ignore]
fn sudo_writes_as_the_other_user() {
    let cmd = add_command(Platform::Posix, &Target::User { name: "kdtest".into() }, LINE, "me").unwrap();
    let out = std::process::Command::new("sh").arg("-c").arg(&cmd).output().unwrap();
    let o = parse(&String::from_utf8_lossy(&out.stdout), &String::from_utf8_lossy(&out.stderr));
    assert_eq!(o.status, Status::Added, "{o:?}");
    let file = o.file.unwrap();
    let meta = std::fs::metadata(&file).unwrap();
    use std::os::unix::fs::MetadataExt;
    assert_ne!(meta.uid(), 0, "written as the other user, not root");
    let undo = undo_command(Platform::Posix, &Target::User { name: "kdtest".into() }, LINE, "me", None).unwrap();
    let out = std::process::Command::new("sh").arg("-c").arg(&undo).output().unwrap();
    assert_eq!(parse(&String::from_utf8_lossy(&out.stdout), "").status, Status::Undone);
    let missing = add_command(Platform::Posix, &Target::User { name: "nosuchuser9".into() }, LINE, "me").unwrap();
    let out = std::process::Command::new("sh").arg("-c").arg(&missing).output().unwrap();
    assert_eq!(parse(&String::from_utf8_lossy(&out.stdout), "").code.as_deref(), Some("no_user"));
}

/// The real thing over SSH: `REACH_DEPLOY_TEST=host:port`, `REACH_DEPLOY_USER`,
/// `REACH_DEPLOY_BOOT` (a key that logs in) and `REACH_DEPLOY_NEW` (the key
/// to deploy, `.pub` beside it). Uses the system `ssh`, as the command goes
/// through the login shell exactly as the app's exec channel sends it.
#[test]
#[ignore = "needs an SSH server"]
fn live_deploy_then_login_with_the_new_key() {
    let Ok(addr) = std::env::var("REACH_DEPLOY_TEST") else { return };
    let (host, port) = addr.rsplit_once(':').unwrap();
    let user = std::env::var("REACH_DEPLOY_USER").unwrap();
    let boot = std::env::var("REACH_DEPLOY_BOOT").unwrap();
    let new = std::env::var("REACH_DEPLOY_NEW").unwrap();
    let public = std::fs::read_to_string(format!("{new}.pub")).unwrap();
    let ssh = |key: &str, command: &str| {
        let out = std::process::Command::new("ssh")
            .args(["-i", key, "-o", "IdentitiesOnly=yes", "-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=no"])
            .args(["-o", "UserKnownHostsFile=/dev/null", "-o", "LogLevel=ERROR", "-p", port])
            .arg(format!("{user}@{host}"))
            .arg(command)
            .output()
            .unwrap();
        (out.status.success(), String::from_utf8_lossy(&out.stdout).to_string(), String::from_utf8_lossy(&out.stderr).to_string())
    };
    assert!(!ssh(&new, "true").0, "the new key must not work before the deploy");
    let (_, out, err) = ssh(&boot, &add_command(Platform::Posix, &Target::Login, &public, &user).unwrap());
    let added = parse(&out, &err);
    assert_eq!(added.status, Status::Added, "{added:?}");
    assert!(added.backup.is_some(), "the existing file was backed up");
    assert!(ssh(&new, "true").0, "the new key logs in");
    let (_, out, err) = ssh(&boot, &add_command(Platform::Posix, &Target::Login, &public, &user).unwrap());
    assert_eq!(parse(&out, &err).status, Status::Present);
    let (_, out, err) = ssh(&boot, &undo_command(Platform::Posix, &Target::Login, &public, &user, added.backup.as_deref()).unwrap());
    assert_eq!(parse(&out, &err).status, Status::Undone);
    assert!(!ssh(&new, "true").0, "undo took the key back");
    assert!(ssh(&boot, "true").0, "the old key still works");

    // Rotate by hand, as the dialog does: add the new key, prove it, then
    // remove the old one through a login with the new key.
    let (_, out, err) = ssh(&boot, &add_command(Platform::Posix, &Target::Login, &public, &user).unwrap());
    assert_eq!(parse(&out, &err).status, Status::Added);
    let old = std::fs::read_to_string(format!("{boot}.pub")).unwrap();
    let (_, out, err) = ssh(&new, &remove_command(Platform::Posix, &Target::Login, &old, &user, true).unwrap());
    let removed = parse(&out, &err);
    assert_eq!(removed.status, Status::Removed, "{removed:?}");
    assert!(!ssh(&boot, "true").0, "the old key no longer logs in");
    assert!(ssh(&new, "true").0, "the new key still does");
    // Put the old key back from the backup, then remove the new one for good.
    let (_, out, err) = ssh(&new, &restore_command(Platform::Posix, &Target::Login, &old, &user, removed.backup.as_deref()).unwrap());
    assert_eq!(parse(&out, &err).status, Status::Undone);
    assert!(ssh(&boot, "true").0);
    let (_, out, err) = ssh(&boot, &remove_command(Platform::Posix, &Target::Login, &public, &user, false).unwrap());
    let gone = parse(&out, &err);
    assert_eq!(gone.status, Status::Removed);
    assert!(!ssh(&new, "true").0);
    let (_, out, err) = ssh(&boot, &drop_backup_command(Platform::Posix, &Target::Login, gone.backup.as_deref().unwrap()).unwrap());
    assert_eq!(parse(&out, &err).status, Status::Undone);
}

#[cfg(unix)]
#[test]
fn a_key_is_removed_after_a_backup_and_others_are_kept() {
    let h = home();
    std::fs::create_dir(h.path().join(".ssh")).unwrap();
    let file = h.path().join(".ssh/authorized_keys");
    std::fs::write(&file, format!("{OTHER}\n{LINE}\nfrom=\"10.0.0.1\" {LINE}\n")).unwrap();
    // A bare `type base64`, as for a key seen on a server but not in the vault.
    let body = key_body(LINE).unwrap();
    let out = run(h.path(), &remove_command(Platform::Posix, &tilde(), &body, "me", false).unwrap());
    assert_eq!(out.status, Status::Removed, "{out:?}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), format!("{OTHER}\n"));
    let backup = out.backup.unwrap();
    assert!(std::fs::read_to_string(&backup).unwrap().contains(LINE));
    // Gone already: nothing to do, no new backup.
    let again = run(h.path(), &remove_command(Platform::Posix, &tilde(), &body, "me", false).unwrap());
    assert_eq!(again.status, Status::Absent);
    assert_eq!(again.backup, None);
    // The backup goes when asked, and only ours.
    assert_eq!(run(h.path(), &drop_backup_command(Platform::Posix, &tilde(), &backup).unwrap()).status, Status::Undone);
    assert!(!std::path::Path::new(&backup).exists());
    assert!(drop_backup_command(Platform::Posix, &tilde(), "/etc/passwd").is_err());
}

#[cfg(unix)]
#[test]
fn a_key_can_be_commented_out_instead() {
    let h = home();
    std::fs::create_dir(h.path().join(".ssh")).unwrap();
    let file = h.path().join(".ssh/authorized_keys");
    std::fs::write(&file, format!("{LINE}\n{OTHER}\n")).unwrap();
    let out = run(h.path(), &remove_command(Platform::Posix, &tilde(), LINE, "me", true).unwrap());
    assert_eq!(out.status, Status::Removed, "{out:?}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), format!("# removed by Reacher CM: {LINE}\n{OTHER}\n"));
    // A commented-out key counts as gone.
    assert_eq!(run(h.path(), &remove_command(Platform::Posix, &tilde(), LINE, "me", true).unwrap()).status, Status::Absent);
    // Undo with the backup brings it back.
    let undo = restore_command(Platform::Posix, &tilde(), LINE, "me", out.backup.as_deref()).unwrap();
    assert_eq!(run(h.path(), &undo).status, Status::Undone);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), format!("{LINE}\n{OTHER}\n"));
}

#[test]
fn mikrotik_removes_by_comment_and_cannot_comment_out() {
    let cmd = remove_command(Platform::Mikrotik, &Target::Login, LINE, "admin", false).unwrap();
    assert!(cmd.starts_with(":if ([:len [/user ssh-keys find where user=\"admin\" and key-owner="));
    assert!(cmd.contains("else={/user ssh-keys remove [find where user=\"admin\" and key-owner="));
    assert_eq!(parse_mikrotik("@@ABSENT\n", "", true).status, Status::Absent);
    assert!(remove_command(Platform::Mikrotik, &Target::Login, LINE, "admin", true).is_err());
    assert!(remove_command(Platform::Mikrotik, &Target::Login, &key_body(LINE).unwrap(), "admin", false).is_err());
}

#[test]
fn undoing_a_removal_puts_the_key_back() {
    // RouterOS has no backup: the key is added again, never removed again.
    let mt = restore_command(Platform::Mikrotik, &Target::Login, LINE, "admin", None).unwrap();
    assert_eq!(mt, add_command(Platform::Mikrotik, &Target::Login, LINE, "admin").unwrap());
    // Without a backup a server gets the key added; with one, the backup comes back.
    let posix = restore_command(Platform::Posix, &tilde(), LINE, "me", None).unwrap();
    assert_eq!(posix, add_command(Platform::Posix, &tilde(), LINE, "me").unwrap());
    let back = restore_command(Platform::Posix, &tilde(), LINE, "me", Some("/x/.reachercm-1")).unwrap();
    assert_ne!(back, undo_command(Platform::Posix, &tilde(), LINE, "me", Some("/x/.reachercm-1")).unwrap());
}

#[test]
fn windows_keeps_working_when_no_line_is_left() {
    let cmd = windows_script("remove", &Target::Login, LINE, &key_body(LINE).unwrap(), "");
    assert!(cmd.contains("$out = @(Get-Content"));
    let undo = windows_script("undo", &Target::Login, LINE, &key_body(LINE).unwrap(), "");
    assert!(undo.contains("[regex]::Escape($entry)"));
    assert!(undo.contains("$hits.Count -ne 1"));
    assert!(undo.contains("$stream.SetLength($keep.Length)"));
    assert!(!undo.contains("Copy-Item"));
}

#[cfg(windows)]
#[test]
fn windows_undo_preserves_live_changes_and_refuses_ambiguous_entries() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("authorized_keys");
    let script = windows_script("undo", &Target::WindowsAdmin, LINE, &key_body(LINE).unwrap(), "");
    // Substitute the entire path selection so this test never opens a system file.
    let (_, body) = script.split_once("  $d = Split-Path $f").unwrap();
    let cmd = windows_command(&format!(
        "$ErrorActionPreference = 'Stop'\nWrite-Output '{HELLO}'\n$line = {}\n$f = {}\ntry {{\n{body}",
        ps(LINE), ps(file.to_str().unwrap())
    ));
    let run = |content: &str| {
        std::fs::write(&file, content).unwrap();
        let out = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-EncodedCommand", cmd.split_whitespace().last().unwrap()])
            .output().unwrap();
        parse(&String::from_utf8_lossy(&out.stdout), &String::from_utf8_lossy(&out.stderr))
    };
    let other = "# mixed endings\nssh-ed25519 AAAA nový\r\n";
    assert_eq!(run(&format!("{other}{LINE}\r\n# tail")).status, Status::Undone);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), format!("{other}# tail"));
    for text in [format!("{LINE} edited\r\n"), format!("{LINE}\r\n{LINE}\n"), other.to_string()] {
        assert_eq!(run(&text).code.as_deref(), Some("conflict"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
    }
    assert_eq!(run(&format!("{LINE}\r\n")).status, Status::Undone);
    assert!(std::fs::read(&file).unwrap().is_empty());
}
