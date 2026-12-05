use super::*;

const ED: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAILCwJnWkUOj7/RH6Jc30SbOL56aY3QYRsKggv2ETV5p+";

#[test]
fn a_plain_line_reads_with_its_comment() {
    let e = parse_line(3, &format!("{ED} reachercm:1234abcd laptop")).unwrap();
    assert_eq!(e.line, 3);
    assert_eq!(e.options, None);
    assert_eq!(e.algo.as_deref(), Some("ssh-ed25519"));
    assert_eq!(e.comment.as_deref(), Some("reachercm:1234abcd laptop"));
    assert!(e.fingerprint.unwrap().starts_with("SHA256:"));
    assert!(e.warnings.is_empty());
}

#[test]
fn options_with_quoted_spaces_stay_together() {
    let e = parse_line(1, &format!(r#"from="10.0.0.0/24",command="echo a b" {ED} c"#)).unwrap();
    assert_eq!(e.options.as_deref(), Some(r#"from="10.0.0.0/24",command="echo a b""#));
    assert_eq!(e.algo.as_deref(), Some("ssh-ed25519"));
    assert_eq!(e.comment.as_deref(), Some("c"));
}

#[test]
fn comments_and_blank_lines_are_skipped() {
    assert!(parse_line(1, "  ").is_none());
    assert!(parse_line(1, "# old laptop").is_none());
}

#[test]
fn a_damaged_line_is_kept_with_a_warning() {
    let e = parse_line(1, "ssh-ed25519 notbase64!!").unwrap();
    assert!(e.fingerprint.is_none());
    assert!(!e.warnings.is_empty());
    let e = parse_line(2, "garbage").unwrap();
    assert!(!e.warnings.is_empty());
}

#[test]
fn a_report_reads_files_modes_and_duplicates() {
    let out = format!(
        "motd noise\n@@REACHERCM-AK1\n@@USER deploy\n@@SOURCE default\n@@DIR 755 /home/deploy\n@@DIR 777 /home/deploy/.ssh\n@@FILE 664 /home/deploy/.ssh/authorized_keys\n{ED} one\n\n# note\n{ED} two\n\n@@END\n@@MISSING /home/deploy/.ssh/authorized_keys2\n"
    );
    let r = parse_report(&out);
    assert!(r.supported);
    assert_eq!(r.user.as_deref(), Some("deploy"));
    assert_eq!(r.source.as_deref(), Some("default"));
    assert_eq!(r.files.len(), 2);
    let f = &r.files[0];
    assert_eq!(f.path, "/home/deploy/.ssh/authorized_keys");
    assert_eq!(f.mode.as_deref(), Some("664"));
    assert_eq!(f.entries.len(), 2);
    assert_eq!(f.entries[1].line, 4);
    assert!(f.entries[1].warnings[0].contains("line 1"));
    assert!(!f.warnings.is_empty(), "group-writable file must warn");
    assert!(r.warnings.iter().any(|w| w.contains(".ssh")), "{:?}", r.warnings);
    assert!(!r.files[1].exists);
}

#[test]
fn a_host_without_sh_is_unsupported() {
    let r = parse_report("bad command name sh (line 1 column 1)\n");
    assert!(!r.supported);
    let r = parse_report("'sh' is not recognized as an internal or external command\r\n");
    assert!(!r.supported);
}

#[test]
fn a_keys_command_is_reported() {
    let r = parse_report("@@REACHERCM-AK1\n@@COMMAND /usr/bin/sss_ssh_authorizedkeys\n@@SOURCE config\n");
    assert_eq!(r.keys_command.as_deref(), Some("/usr/bin/sss_ssh_authorizedkeys"));
}

/// The probe runs under `sh` on this machine, so a real run checks the
/// script parses and finds a file in a fake home.
#[cfg(unix)]
#[test]
fn the_probe_runs_under_sh() {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir(home.path().join(".ssh")).unwrap();
    std::fs::write(home.path().join(".ssh/authorized_keys"), format!("{ED} probe\n")).unwrap();
    let out = std::process::Command::new("sh")
        .arg("-c")
        .arg(PROBE)
        .env("HOME", home.path())
        .output()
        .unwrap();
    let r = parse_report(&String::from_utf8_lossy(&out.stdout));
    assert!(r.supported);
    let f = r.files.iter().find(|f| f.path.ends_with("/.ssh/authorized_keys")).expect("found the file");
    assert_eq!(f.entries.len(), 1);
    assert_eq!(f.entries[0].comment.as_deref(), Some("probe"));
}

#[test]
fn every_user_is_read_in_its_own_block() {
    let out = format!(
        "motd\n@@REACHERCM-AKA1\n@@VIA sudo\n@@COMMAND /usr/bin/fetch-keys %u\n\
@@BEGINUSER root\n@@USER root\n@@SOURCE sshd-T\n@@DIR 700 /root\n@@DIR 700 /root/.ssh\n\
@@FILE 600 /root/.ssh/authorized_keys\n{ED} admin\n\n@@END\n@@MISSING /root/.ssh/authorized_keys2\n@@ENDUSER\n\
@@BEGINUSER deploy\n@@USER deploy\n@@SOURCE config\n@@DIR 777 /srv/deploy\n@@DIR 700 /srv/deploy/.ssh\n\
@@FILE 644 /srv/deploy/.ssh/authorized_keys\n# ci\n{ED} ci\n{ED} ci again\n@@END\n@@ENDUSER\n"
    );
    let all = parse_all_users(&out);
    assert!(all.supported);
    assert_eq!(all.via.as_deref(), Some("sudo"));
    assert_eq!(all.users.len(), 2);
    let root = &all.users[0];
    assert_eq!(root.user.as_deref(), Some("root"));
    assert_eq!(root.source.as_deref(), Some("sshd-T"));
    assert_eq!(root.files.len(), 2);
    assert_eq!(root.files[0].entries.len(), 1);
    assert!(!root.files[1].exists);
    assert_eq!(root.keys_command.as_deref(), Some("/usr/bin/fetch-keys %u"));
    let deploy = &all.users[1];
    assert_eq!(deploy.user.as_deref(), Some("deploy"));
    assert_eq!(deploy.files[0].entries.len(), 2);
    assert_eq!(deploy.files[0].entries[0].line, 2);
    assert!(deploy.files[0].entries[1].warnings.iter().any(|w| w.contains("Same key")));
    assert!(deploy.warnings.iter().any(|w| w.contains("/srv/deploy")));
}

#[test]
fn without_root_no_users_are_read() {
    let all = parse_all_users("@@REACHERCM-AKA1\n@@NOROOT\n");
    assert!(all.supported);
    assert!(all.via.is_none());
    assert!(all.users.is_empty());
}

#[test]
fn every_user_probe_needs_sh() {
    assert!(!parse_all_users("bad command or file name").supported);
    let cmd = all_users_command();
    assert!(cmd.starts_with("sh -c '"));
    assert!(cmd.contains(" reachercm '"));
}

#[test]
fn a_cut_off_every_user_answer_keeps_the_last_user() {
    let all = parse_all_users(&format!("@@REACHERCM-AKA1\n@@VIA root\n@@BEGINUSER a\n@@USER a\n@@FILE 600 /home/a/.ssh/authorized_keys\n{ED} x\n"));
    assert_eq!(all.users.len(), 1);
    assert_eq!(all.users[0].files[0].entries.len(), 1);
}
