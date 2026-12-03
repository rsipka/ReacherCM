//! Post-quantum key exchange on a server: check what its sshd offers, and on
//! Debian and Ubuntu limit it to the post-quantum hybrids with a drop-in file
//! in `/etc/ssh/sshd_config.d`.
//!
//! Everything runs over the connection the user already has open, which a
//! reload of sshd does not close, so a bad change can always be taken back
//! from it. Changing the server goes in steps the dialog shows one by one:
//!
//! 1. [`CHECK`] reads the OS, the OpenSSH version, the key exchanges its
//!    `ssh -Q kex` knows, what `sshd -T` has in force, and whether the user
//!    is root or may `sudo -n`. Nothing is changed.
//! 2. [`apply_script`] writes the drop-in (a backup of an earlier one first),
//!    runs `sshd -t`, checks with `sshd -T` that the list really is in force
//!    (OpenSSH keeps the first `KexAlgorithms` it reads, so an earlier file
//!    can win), and only then reloads sshd. Any failure puts the old file
//!    back before sshd is reloaded.
//! 3. [`verify_script`] makes two logins from the server to itself, on the
//!    address and port this connection came in on: a classical key exchange
//!    must now be refused, a post-quantum one accepted. They stop before
//!    authentication, so no credentials are involved.
//! 4. The app then opens a fresh login of its own with only the post-quantum
//!    key exchange (see PqServerDialog.svelte); if that fails, [`revert_script`]
//!    runs over the still-open connection.
//!
//! Host keys and user authentication are untouched: OpenSSH has no
//! post-quantum signatures yet.

use serde::Serialize;

/// The drop-in this writes. `00-` so it is read before other drop-ins.
pub const DROP_IN: &str = "/etc/ssh/sshd_config.d/00-reachercm-pq.conf";
/// Where an earlier file of the same name is kept while a change is tried.
pub const BACKUP: &str = "/etc/ssh/sshd_config.d/00-reachercm-pq.conf.reachercm-bak";

/// The post-quantum hybrids, in the order OpenSSH prefers them. A server
/// gets the ones its OpenSSH knows: ML-KEM from 9.9, sntrup761 under its
/// standard name from 9.9 and its `@openssh.com` name from 8.5. The NIST
/// ML-KEM hybrids only where `ssh -Q kex` lists them (not OpenSSH so far).
pub const PQ_KEX: &[&str] = &[
    "mlkem768x25519-sha256",
    "mlkem768nistp256-sha256",
    "mlkem1024nistp384-sha384",
    "sntrup761x25519-sha512",
    "sntrup761x25519-sha512@openssh.com",
];

/// A classical key exchange every OpenSSH since 6.5 has, for the check that
/// the server now refuses one.
const CLASSICAL_KEX: &str = "curve25519-sha256,curve25519-sha256@libssh.org,ecdh-sha2-nistp256,diffie-hellman-group14-sha256";

const HELLO: &str = "@@REACHERCM-PQ1";

/// Finds sshd: often not on a normal user's PATH.
const FIND_SSHD: &str = r#"S=$(command -v sshd 2>/dev/null); [ -z "$S" ] && [ -x /usr/sbin/sshd ] && S=/usr/sbin/sshd"#;

/// The check, run as the logged-in user with `sh -c`. Reads only.
pub const CHECK: &str = r#"echo @@REACHERCM-PQ1
if [ -r /etc/os-release ]; then . /etc/os-release; fi
echo "@@OS ${ID:-}"
echo "@@OSVERSION ${VERSION_ID:-}"
echo "@@OSLIKE ${ID_LIKE:-}"
echo "@@UID $(id -u 2>/dev/null)"
if command -v sudo >/dev/null 2>&1 && sudo -n true >/dev/null 2>&1; then echo "@@SUDO yes"; fi
S=$(command -v sshd 2>/dev/null); [ -z "$S" ] && [ -x /usr/sbin/sshd ] && S=/usr/sbin/sshd
echo "@@SSHD $S"
v=""
[ -n "$S" ] && v=$("$S" -V 2>&1 | grep -m1 '^OpenSSH')
[ -z "$v" ] && v=$(ssh -V 2>&1 | grep -m1 '^OpenSSH')
echo "@@VERSION $v"
echo "@@SUPPORTED $(ssh -Q kex 2>/dev/null | tr '\n' ' ')"
eff=""
if [ -n "$S" ]; then
  eff=$("$S" -T 2>/dev/null | awk '$1=="kexalgorithms"{print $2; exit}')
  [ -z "$eff" ] && command -v sudo >/dev/null 2>&1 && eff=$(sudo -n "$S" -T 2>/dev/null | awk '$1=="kexalgorithms"{print $2; exit}')
fi
echo "@@EFFECTIVE $eff"
[ -d /etc/ssh/sshd_config.d ] && echo "@@DIR yes"
grep -Eiq '^[[:space:]]*Include[[:space:]]+/etc/ssh/sshd_config\.d/\*\.conf' /etc/ssh/sshd_config 2>/dev/null && echo "@@INCLUDE yes"
F=/etc/ssh/sshd_config.d/00-reachercm-pq.conf
if [ -f "$F" ]; then echo "@@OURS"; cat "$F" 2>/dev/null; echo; echo "@@END"; fi
for f in /etc/ssh/sshd_config /etc/ssh/sshd_config.d/*.conf; do
  [ -r "$f" ] && grep -Eiq '^[[:space:]]*KexAlgorithms' "$f" && echo "@@SETS $f"
done
echo "@@CONN ${SSH_CONNECTION:-}"
"#;

/// The check as one command line.
pub fn check_command() -> String {
    format!("sh -c {}", crate::container::sh_quote(CHECK))
}

/// Why the server cannot be limited from here (the dialog words each).
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Blocker {
    /// The exec channel is not a POSIX shell (Windows, RouterOS, a BMC).
    NoShell,
    /// Not Debian, Ubuntu or a distribution built on them.
    NotDebian,
    /// sshd was not found.
    NoSshd,
    /// This OpenSSH has no post-quantum key exchange (before 8.5).
    NoPqSupport,
    /// No `/etc/ssh/sshd_config.d`, or `sshd_config` does not include it.
    NoDropInDir,
    /// Neither root nor `sudo -n`.
    NoRoot,
}

/// What the server offers now.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PqState {
    /// Only post-quantum hybrids.
    PqOnly,
    /// Post-quantum first or among others: a client without it still gets in.
    PqOffered,
    /// No post-quantum key exchange at all.
    Classical,
    /// `sshd -T` could not be read (it needs root on most systems).
    Unknown,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PqServerReport {
    pub os_id: Option<String>,
    pub os_version: Option<String>,
    pub debian_like: bool,
    /// `OpenSSH_9.6p1 Ubuntu-3ubuntu13.20, OpenSSL 3.0.13 30 Jan 2024`.
    pub openssh: Option<String>,
    pub root: bool,
    pub sudo: bool,
    /// The post-quantum hybrids this OpenSSH knows, in [`PQ_KEX`] order.
    pub pq_supported: Vec<String>,
    /// `KexAlgorithms` in force, when `sshd -T` could be read.
    pub effective: Option<Vec<String>>,
    pub state: PqState,
    /// The drop-in from an earlier change, as it is now.
    pub ours: Option<String>,
    /// Files that set `KexAlgorithms` (the first one read wins).
    pub set_in: Vec<String>,
    /// What would be written: the drop-in's text.
    pub proposed: Option<String>,
    /// The `KexAlgorithms` value the drop-in sets.
    pub proposed_kex: Option<String>,
    pub blockers: Vec<Blocker>,
    /// The address and port this connection reached sshd on, as the server
    /// saw them, for the self-test. Not shown.
    #[serde(skip)]
    pub conn: Option<(String, u16)>,
}

/// The drop-in for the hybrids a server knows, or `None` without any.
pub fn drop_in(pq: &[String]) -> Option<String> {
    if pq.is_empty() {
        return None;
    }
    Some(format!(
        "# Written by Reacher CM: SSH key exchange limited to post-quantum hybrids.\n\
         # Clients without ML-KEM or sntrup761 can no longer connect.\n\
         # To undo, delete this file and reload sshd:\n\
         #   sudo rm {DROP_IN} && sudo systemctl reload ssh\n\
         KexAlgorithms {}\n",
        pq.join(",")
    ))
}

/// Reads the check's answer.
pub fn parse_check(out: &str) -> PqServerReport {
    let mut r = PqServerReport {
        os_id: None,
        os_version: None,
        debian_like: false,
        openssh: None,
        root: false,
        sudo: false,
        pq_supported: Vec::new(),
        effective: None,
        state: PqState::Unknown,
        ours: None,
        set_in: Vec::new(),
        proposed: None,
        proposed_kex: None,
        blockers: Vec::new(),
        conn: None,
    };
    let mut lines = out.lines().map(|l| l.trim_end_matches('\r'));
    if !lines.by_ref().any(|l| l.trim() == HELLO) {
        r.blockers.push(Blocker::NoShell);
        return r;
    }
    let some = |v: &str| {
        let v = v.trim();
        (!v.is_empty()).then(|| v.to_string())
    };
    let mut os_like = String::new();
    let mut sshd = None;
    let mut supported: Vec<String> = Vec::new();
    let mut dir = false;
    let mut include = false;
    let mut in_ours: Option<Vec<String>> = None;
    for line in lines {
        if let Some(buf) = in_ours.as_mut() {
            if line == "@@END" {
                let text = buf.join("\n").trim_end().to_string();
                r.ours = Some(text);
                in_ours = None;
            } else {
                buf.push(line.to_string());
            }
            continue;
        }
        let (tag, rest) = line.split_once(' ').unwrap_or((line, ""));
        match tag {
            "@@OS" => r.os_id = some(rest).map(|s| s.to_lowercase()),
            "@@OSVERSION" => r.os_version = some(rest),
            "@@OSLIKE" => os_like = rest.to_lowercase(),
            "@@UID" => r.root = rest.trim() == "0",
            "@@SUDO" => r.sudo = rest.trim() == "yes",
            "@@SSHD" => sshd = some(rest),
            "@@VERSION" => r.openssh = some(rest),
            "@@SUPPORTED" => supported = rest.split_whitespace().map(str::to_string).collect(),
            "@@EFFECTIVE" => {
                r.effective = some(rest).map(|v| v.split(',').map(str::to_string).collect());
            }
            "@@DIR" => dir = rest.trim() == "yes",
            "@@INCLUDE" => include = rest.trim() == "yes",
            "@@OURS" => in_ours = Some(Vec::new()),
            "@@SETS" => {
                if let Some(f) = some(rest) {
                    r.set_in.push(f);
                }
            }
            "@@CONN" => {
                // client_ip client_port server_ip server_port
                let parts: Vec<&str> = rest.split_whitespace().collect();
                if parts.len() == 4 {
                    if let Ok(port) = parts[3].parse::<u16>() {
                        r.conn = Some((parts[2].to_string(), port));
                    }
                }
            }
            _ => {}
        }
    }
    let id = r.os_id.clone().unwrap_or_default();
    r.debian_like = id == "debian"
        || id == "ubuntu"
        || id == "raspbian"
        || os_like.split_whitespace().any(|l| l == "debian" || l == "ubuntu");
    r.pq_supported = PQ_KEX
        .iter()
        .filter(|k| supported.iter().any(|s| s == *k))
        .map(|k| k.to_string())
        .collect();
    r.state = match &r.effective {
        None => PqState::Unknown,
        Some(e) if !e.is_empty() && e.iter().all(|k| is_pq(k)) => PqState::PqOnly,
        Some(e) if e.iter().any(|k| is_pq(k)) => PqState::PqOffered,
        Some(_) => PqState::Classical,
    };
    r.proposed = drop_in(&r.pq_supported);
    r.proposed_kex = (!r.pq_supported.is_empty()).then(|| r.pq_supported.join(","));

    if !r.debian_like {
        r.blockers.push(Blocker::NotDebian);
    }
    if sshd.is_none() {
        r.blockers.push(Blocker::NoSshd);
    }
    if r.pq_supported.is_empty() {
        r.blockers.push(Blocker::NoPqSupport);
    }
    if !dir || !include {
        r.blockers.push(Blocker::NoDropInDir);
    }
    if !r.root && !r.sudo {
        r.blockers.push(Blocker::NoRoot);
    }
    r
}

/// Whether a key exchange name is a post-quantum hybrid (pqc.ts `PQ_KEX`).
pub fn is_pq(name: &str) -> bool {
    matches!(
        name,
        "mlkem768x25519-sha256"
            | "sntrup761x25519-sha512"
            | "sntrup761x25519-sha512@openssh.com"
            | "mlkem768nistp256-sha256"
            | "mlkem1024nistp384-sha384"
    )
}

/// Reloads sshd however this system runs it: systemd's ssh or sshd unit,
/// the SysV script, or a HUP to the pid in /run/sshd.pid. Sets `how`.
const RELOAD: &str = r#"how=""
if command -v systemctl >/dev/null 2>&1 && [ -d /run/systemd/system ]; then
  for u in ssh sshd; do
    if systemctl is-active --quiet "$u.service" 2>/dev/null; then systemctl reload "$u.service" && how="systemctl reload $u"; break; fi
  done
  if [ -z "$how" ] && systemctl is-active --quiet ssh.socket 2>/dev/null; then how="socket"; fi
fi
if [ -z "$how" ] && [ -x /etc/init.d/ssh ]; then /etc/init.d/ssh reload >/dev/null 2>&1 && how="init.d"; fi
if [ -z "$how" ] && [ -r /run/sshd.pid ]; then kill -HUP "$(cat /run/sshd.pid)" 2>/dev/null && how="hup"; fi
"#;

/// Writes the drop-in for `kex` (a [`drop_in`] value), tests it and reloads
/// sshd, as root. Prints `@@OK <how>` or `@@FAIL <reason>`; on failure the
/// earlier file is back in place and sshd was not reloaded.
pub fn apply_script(content: &str, kex: &str) -> String {
    // The text is ours (drop_in), never typed by anyone; still refuse
    // anything that could end the here-document early.
    let content = content.replace("REACHERCM_EOF", "");
    format!(
        r#"echo @@REACHERCM-PQAPPLY
{FIND_SSHD}
F={DROP_IN}
B={BACKUP}
WANT={want}
[ -n "$S" ] || {{ echo "@@FAIL no_sshd"; exit 0; }}
[ -d /etc/ssh/sshd_config.d ] || {{ echo "@@FAIL no_dir"; exit 0; }}
had=0
if [ -e "$F" ]; then cp -p "$F" "$B" || {{ echo "@@FAIL backup"; exit 0; }}; had=1; fi
undo() {{ if [ "$had" = 1 ]; then mv -f "$B" "$F"; else rm -f "$F"; fi; }}
tmp=$(mktemp /etc/ssh/sshd_config.d/.reachercm-pq.XXXXXX) || {{ echo "@@FAIL write"; exit 0; }}
cat > "$tmp" <<'REACHERCM_EOF'
{content}REACHERCM_EOF
if ! {{ chmod 644 "$tmp" && mv -f "$tmp" "$F"; }}; then rm -f "$tmp"; undo; echo "@@FAIL write"; exit 0; fi
if ! out=$("$S" -t 2>&1); then undo; echo "@@FAIL test"; printf '%s\n' "$out"; exit 0; fi
eff=$("$S" -T 2>/dev/null | awk '$1=="kexalgorithms"{{print $2; exit}}')
if [ "$eff" != "$WANT" ]; then undo; echo "@@FAIL override $eff"; exit 0; fi
{RELOAD}
[ -n "$how" ] || {{ undo; echo "@@FAIL reload"; exit 0; }}
echo "@@OK $how"
"#,
        want = crate::container::sh_quote(kex),
    )
}

/// Puts back what was there before (the backup, or no file) and reloads.
pub fn revert_script() -> String {
    format!(
        r#"echo @@REACHERCM-PQAPPLY
{FIND_SSHD}
F={DROP_IN}
B={BACKUP}
if [ -e "$B" ]; then mv -f "$B" "$F" || {{ echo "@@FAIL write"; exit 0; }}; else rm -f "$F" || {{ echo "@@FAIL write"; exit 0; }}; fi
if [ -n "$S" ] && ! out=$("$S" -t 2>&1); then echo "@@FAIL test"; printf '%s\n' "$out"; exit 0; fi
{RELOAD}
[ -n "$how" ] || {{ echo "@@FAIL reload"; exit 0; }}
echo "@@OK $how"
"#
    )
}

/// Once a change worked, the backup of an earlier file is not needed.
pub fn forget_backup_script() -> String {
    format!("rm -f {BACKUP}; echo @@OK done\n")
}

/// Two logins from the server to itself on `addr`/`port`: classical key
/// exchange only (must be refused), then `pq` only (must get past the key
/// exchange to "Permission denied"). No authentication method is allowed,
/// so neither logs in.
pub fn verify_script(addr: &str, port: u16, pq: &str) -> String {
    let opts = "-o BatchMode=yes -o ConnectTimeout=8 -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
                -o PreferredAuthentications=none -o PubkeyAuthentication=no -o PasswordAuthentication=no \
                -o KbdInteractiveAuthentication=no -o GSSAPIAuthentication=no -o HostbasedAuthentication=no";
    let addr = crate::container::sh_quote(addr);
    format!(
        r#"echo @@REACHERCM-PQVERIFY
c=$(ssh {opts} -o KexAlgorithms={classical} -p {port} {addr} true 2>&1)
case "$c" in *"no matching key exchange"*) echo "@@CLASSICAL refused";; *) echo "@@CLASSICAL accepted"; printf '%s\n' "$c" | head -3;; esac
p=$(ssh {opts} -o KexAlgorithms={pq} -p {port} {addr} true 2>&1); pc=$?
case "$p" in *"Permission denied"*) echo "@@PQ accepted";; *) if [ "$pc" = 0 ]; then echo "@@PQ accepted"; else echo "@@PQ refused"; printf '%s\n' "$p" | head -3; fi;; esac
"#,
        classical = CLASSICAL_KEX,
        pq = crate::container::sh_quote(pq),
    )
}

/// The outcome of an apply or revert.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StepResult {
    pub ok: bool,
    /// How sshd was reloaded, or the failure's code (`test`, `override`, ...).
    pub code: String,
    /// sshd's own words, or which list won, when it failed.
    pub detail: String,
}

pub fn parse_step(out: &str) -> StepResult {
    let mut lines = out.lines().map(|l| l.trim_end_matches('\r'));
    if !lines.by_ref().any(|l| l.trim() == "@@REACHERCM-PQAPPLY") {
        return StepResult { ok: false, code: "no_shell".into(), detail: out.trim().chars().take(400).collect() };
    }
    let rest: Vec<&str> = lines.collect();
    for (i, l) in rest.iter().enumerate() {
        if let Some(how) = l.strip_prefix("@@OK") {
            return StepResult { ok: true, code: how.trim().to_string(), detail: String::new() };
        }
        if let Some(why) = l.strip_prefix("@@FAIL ") {
            let (code, first) = why.split_once(' ').unwrap_or((why, ""));
            let mut detail: Vec<&str> = Vec::new();
            if !first.is_empty() {
                detail.push(first);
            }
            detail.extend(rest[i + 1..].iter().filter(|l| !l.trim().is_empty()).take(6));
            return StepResult { ok: false, code: code.trim().to_string(), detail: detail.join("\n") };
        }
    }
    StepResult { ok: false, code: "no_answer".into(), detail: String::new() }
}

/// The self-test's outcome.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VerifyResult {
    /// Not run: the connection's address was not known, or no ssh client.
    pub ran: bool,
    pub classical_refused: bool,
    pub pq_accepted: bool,
    pub detail: String,
}

pub fn parse_verify(out: &str) -> VerifyResult {
    let mut v = VerifyResult { ran: false, classical_refused: false, pq_accepted: false, detail: String::new() };
    let mut detail = Vec::new();
    let mut started = false;
    for l in out.lines().map(|l| l.trim_end_matches('\r')) {
        if l.trim() == "@@REACHERCM-PQVERIFY" {
            started = true;
            continue;
        }
        if !started {
            continue;
        }
        match l {
            "@@CLASSICAL refused" => v.classical_refused = true,
            "@@PQ accepted" => v.pq_accepted = true,
            "@@CLASSICAL accepted" | "@@PQ refused" => {}
            other if !other.trim().is_empty() => detail.push(other.to_string()),
            _ => {}
        }
    }
    v.ran = started;
    v.detail = detail.into_iter().take(6).collect::<Vec<_>>().join("\n");
    v
}

/// How a script runs as root: as is for root, through `sudo -n` otherwise.
pub fn as_root(script: &str, root: bool) -> String {
    let sh = format!("sh -c {}", crate::container::sh_quote(script));
    if root { sh } else { format!("sudo -n {sh}") }
}

#[cfg(test)]
#[path = "pq_server_tests.rs"]
mod tests;
