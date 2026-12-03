use super::*;

const UBUNTU_2404: &str = "Welcome banner\n@@REACHERCM-PQ1\n@@OS ubuntu\n@@OSVERSION 24.04\n@@OSLIKE debian\n@@UID 1000\n@@SUDO yes\n@@SSHD /usr/sbin/sshd\n@@VERSION OpenSSH_9.6p1 Ubuntu-3ubuntu13.20, OpenSSL 3.0.13 30 Jan 2024\n@@SUPPORTED diffie-hellman-group14-sha256 curve25519-sha256 sntrup761x25519-sha512@openssh.com \n@@EFFECTIVE sntrup761x25519-sha512@openssh.com,curve25519-sha256,curve25519-sha256@libssh.org\n@@DIR yes\n@@INCLUDE yes\n@@CONN 10.0.0.2 51000 10.0.0.1 22\n";

#[test]
fn ubuntu_with_sntrup_only() {
    let r = parse_check(UBUNTU_2404);
    assert!(r.debian_like);
    assert!(!r.root && r.sudo);
    assert_eq!(r.pq_supported, vec!["sntrup761x25519-sha512@openssh.com"]);
    assert_eq!(r.state, PqState::PqOffered);
    assert_eq!(r.proposed_kex.as_deref(), Some("sntrup761x25519-sha512@openssh.com"));
    assert!(r.proposed.as_deref().unwrap().ends_with("KexAlgorithms sntrup761x25519-sha512@openssh.com\n"));
    assert!(r.blockers.is_empty(), "{:?}", r.blockers);
    assert_eq!(r.conn, Some(("10.0.0.1".to_string(), 22)));
}

#[test]
fn openssh_10_gets_every_hybrid_in_order() {
    let out = UBUNTU_2404.replace(
        "@@SUPPORTED diffie-hellman-group14-sha256 curve25519-sha256 sntrup761x25519-sha512@openssh.com ",
        "@@SUPPORTED sntrup761x25519-sha512@openssh.com sntrup761x25519-sha512 mlkem768x25519-sha256 curve25519-sha256",
    );
    let r = parse_check(&out);
    assert_eq!(r.proposed_kex.as_deref(), Some("mlkem768x25519-sha256,sntrup761x25519-sha512,sntrup761x25519-sha512@openssh.com"));
}

#[test]
fn already_pq_only_and_ours() {
    let out = UBUNTU_2404
        .replace("@@EFFECTIVE sntrup761x25519-sha512@openssh.com,curve25519-sha256,curve25519-sha256@libssh.org", "@@EFFECTIVE sntrup761x25519-sha512@openssh.com")
        + "@@OURS\n# Written by Reacher CM\nKexAlgorithms sntrup761x25519-sha512@openssh.com\n\n@@END\n@@SETS /etc/ssh/sshd_config.d/00-reachercm-pq.conf\n";
    let r = parse_check(&out);
    assert_eq!(r.state, PqState::PqOnly);
    assert_eq!(r.ours.as_deref(), Some("# Written by Reacher CM\nKexAlgorithms sntrup761x25519-sha512@openssh.com"));
    assert_eq!(r.set_in, vec!["/etc/ssh/sshd_config.d/00-reachercm-pq.conf"]);
}

#[test]
fn blockers() {
    // Debian 11: OpenSSH 8.4, no hybrid; a normal user without sudo; no sshd -T.
    let out = "@@REACHERCM-PQ1\n@@OS debian\n@@UID 1000\n@@SSHD /usr/sbin/sshd\n@@SUPPORTED curve25519-sha256\n@@EFFECTIVE \n@@DIR yes\n";
    let r = parse_check(out);
    assert_eq!(r.state, PqState::Unknown);
    assert!(r.blockers.contains(&Blocker::NoPqSupport));
    assert!(r.blockers.contains(&Blocker::NoRoot));
    assert!(r.blockers.contains(&Blocker::NoDropInDir), "no Include line");
    assert!(r.proposed.is_none());

    let r = parse_check("@@REACHERCM-PQ1\n@@OS fedora\n@@OSLIKE \"rhel centos fedora\"\n@@UID 0\n");
    assert!(r.blockers.contains(&Blocker::NotDebian));
    assert!(r.blockers.contains(&Blocker::NoSshd));

    // RouterOS or cmd.exe never prints the marker.
    let r = parse_check("bad command name echo (line 1 column 1)");
    assert_eq!(r.blockers, vec![Blocker::NoShell]);
}

#[test]
fn classical_server() {
    let out = UBUNTU_2404.replace(
        "@@EFFECTIVE sntrup761x25519-sha512@openssh.com,curve25519-sha256,curve25519-sha256@libssh.org",
        "@@EFFECTIVE curve25519-sha256,diffie-hellman-group14-sha256",
    );
    assert_eq!(parse_check(&out).state, PqState::Classical);
}

#[test]
fn step_results() {
    assert_eq!(parse_step("motd\n@@REACHERCM-PQAPPLY\n@@OK systemctl reload ssh\n"), StepResult { ok: true, code: "systemctl reload ssh".into(), detail: String::new() });
    let r = parse_step("@@REACHERCM-PQAPPLY\n@@FAIL override curve25519-sha256\n");
    assert!(!r.ok);
    assert_eq!(r.code, "override");
    assert_eq!(r.detail, "curve25519-sha256");
    let r = parse_step("@@REACHERCM-PQAPPLY\n@@FAIL test\n/etc/ssh/sshd_config.d/x.conf line 1: Bad SSH2 KexAlgorithms\n");
    assert_eq!(r.code, "test");
    assert!(r.detail.contains("Bad SSH2"));
    assert_eq!(parse_step("sudo: a password is required").code, "no_shell");
}

#[test]
fn verify_results() {
    let v = parse_verify("@@REACHERCM-PQVERIFY\n@@CLASSICAL refused\n@@PQ accepted\n");
    assert!(v.ran && v.classical_refused && v.pq_accepted);
    let v = parse_verify("@@REACHERCM-PQVERIFY\n@@CLASSICAL accepted\n\n@@PQ refused\nUnable to negotiate\n");
    assert!(v.ran && !v.classical_refused && !v.pq_accepted);
    assert_eq!(v.detail, "Unable to negotiate");
}

#[test]
fn scripts_are_quoted() {
    let s = apply_script("KexAlgorithms a\nREACHERCM_EOF\nrm -rf /\n", "a");
    assert_eq!(s.matches("REACHERCM_EOF").count(), 2, "the content cannot end the here-document");
    assert!(as_root("echo 'x'", false).starts_with("sudo -n sh -c 'echo '\\''x'\\'''"));
    assert!(as_root("echo x", true).starts_with("sh -c "));
    assert!(verify_script("fe80::1; rm -rf /", 22, "x").contains("'fe80::1; rm -rf /'"));
}

#[test]
fn pq_names_match_the_app() {
    for k in PQ_KEX {
        assert!(is_pq(k));
        assert!(russh::kex::Name::try_from(*k).is_ok(), "{k} is spoken by the client too");
    }
    assert!(!is_pq("curve25519-sha256"));
}

/// Runs the real scripts on this machine, as root, against its own sshd
/// listening on 127.0.0.1:22 with Debian's /etc/ssh layout. Changes
/// /etc/ssh/sshd_config.d, so only on a throwaway machine:
/// `REACHERCM_PQ_LIVE=1 cargo test pq_server -- --ignored --test-threads=1`
#[test]
#[ignore]
fn live_apply_verify_revert() {
    if std::env::var("REACHERCM_PQ_LIVE").as_deref() != Ok("1") {
        return;
    }
    let sh = |cmd: &str| {
        let o = std::process::Command::new("sh").arg("-c").arg(cmd).env("SSH_CONNECTION", "127.0.0.1 1 127.0.0.1 22").output().unwrap();
        String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr)
    };
    let r = parse_check(&sh(CHECK));
    eprintln!("{r:#?}");
    assert!(r.blockers.is_empty(), "{:?}", r.blockers);
    let kex = r.proposed_kex.clone().unwrap();
    let step = parse_step(&sh(&apply_script(r.proposed.as_deref().unwrap(), &kex)));
    eprintln!("{step:?}");
    assert!(step.ok, "{step:?}");
    std::thread::sleep(std::time::Duration::from_millis(500));
    let after = parse_check(&sh(CHECK));
    assert_eq!(after.state, PqState::PqOnly);
    assert!(after.ours.is_some());
    let (addr, port) = after.conn.clone().unwrap();
    let v = parse_verify(&sh(&verify_script(&addr, port, &kex)));
    eprintln!("{v:?}");
    assert!(v.classical_refused && v.pq_accepted, "{v:?}");
    let back = parse_step(&sh(&revert_script()));
    assert!(back.ok, "{back:?}");
    std::thread::sleep(std::time::Duration::from_millis(500));
    let reverted = parse_check(&sh(CHECK));
    assert!(reverted.ours.is_none());
    assert_eq!(reverted.state, PqState::PqOffered);
    let v = parse_verify(&sh(&verify_script(&addr, port, &kex)));
    assert!(!v.classical_refused, "classical works again");

    // A file read earlier that sets KexAlgorithms wins: the change is undone.
    std::fs::write("/etc/ssh/sshd_config.d/00-aaa-test.conf", "KexAlgorithms curve25519-sha256\n").unwrap();
    let step = parse_step(&sh(&apply_script(r.proposed.as_deref().unwrap(), &kex)));
    std::fs::remove_file("/etc/ssh/sshd_config.d/00-aaa-test.conf").unwrap();
    assert_eq!(step.code, "override");
    assert!(!std::path::Path::new(DROP_IN).exists());

    // A bad list fails sshd -t and is undone too.
    let step = parse_step(&sh(&apply_script("KexAlgorithms not-a-kex\n", "not-a-kex")));
    assert_eq!(step.code, "test", "{step:?}");
    assert!(!std::path::Path::new(DROP_IN).exists());
}

#[test]
fn nist_hybrids_only_when_the_server_lists_them() {
    let out = UBUNTU_2404.replace(
        "@@SUPPORTED diffie-hellman-group14-sha256 curve25519-sha256 sntrup761x25519-sha512@openssh.com ",
        "@@SUPPORTED mlkem1024nistp384-sha384 curve25519-sha256 sntrup761x25519-sha512@openssh.com",
    );
    let r = parse_check(&out);
    assert_eq!(r.proposed_kex.as_deref(), Some("mlkem1024nistp384-sha384,sntrup761x25519-sha512@openssh.com"));
    assert!(is_pq("mlkem768nistp256-sha256"));
}
