//! Reading a server's `authorized_keys`.
//!
//! Read-only for now: one probe over an open connection finds which files
//! sshd reads for this user (`AuthorizedKeysFile`, from `sshd -T` when the
//! user may run it, else the config files, else OpenSSH's default), whether
//! keys come from an `AuthorizedKeysCommand` instead, and the files' modes,
//! then prints each file between markers. Parsing happens here, not on the
//! server, so nothing more than POSIX `sh`, `awk`, `cat` and `stat` is needed.
//!
//! Hosts whose exec channel is not a POSIX shell (Windows `cmd`, MikroTik
//! RouterOS) never print the first marker, and are reported as unsupported.

use russh::keys::ssh_key::PublicKey;
use serde::Serialize;

/// First line of the probe's answer; without it the host did not run `sh`.
const HELLO: &str = "@@REACHERCM-AK1";

/// The probe, run as `sh -c '<this>'` so a fish or csh login shell does not
/// matter. Each file is printed between `@@FILE <path> <mode>` and `@@END`.
pub const PROBE: &str = r#"echo @@REACHERCM-AK1
echo "@@USER $(id -un 2>/dev/null)"
cfg=$( { sshd -T 2>/dev/null; } | awk 'tolower($1)=="authorizedkeysfile"{$1="";print;exit}')
src=sshd-T
if [ -z "$cfg" ]; then
  cfg=$(for f in /etc/ssh/sshd_config.d/*.conf /etc/ssh/sshd_config; do [ -r "$f" ] && cat "$f"; echo "@@EOF"; done 2>/dev/null | awk '$1=="@@EOF"{m=0;next} tolower($1)=="match"{m=1} !m && tolower($1)=="authorizedkeysfile"{$1="";print;exit}')
  src=config
fi
if [ -z "$cfg" ]; then cfg=".ssh/authorized_keys .ssh/authorized_keys2"; src=default; fi
echo "@@SOURCE $src"
akc=$( { sshd -T 2>/dev/null; for f in /etc/ssh/sshd_config.d/*.conf /etc/ssh/sshd_config; do [ -r "$f" ] && cat "$f"; done; } 2>/dev/null | awk 'tolower($1)=="authorizedkeyscommand" && $2!="none"{$1="";print;exit}')
[ -n "$akc" ] && echo "@@COMMAND$akc"
for d in "$HOME" "$HOME/.ssh"; do
  m=$(stat -c %a "$d" 2>/dev/null || stat -f %Lp "$d" 2>/dev/null)
  echo "@@DIR $m $d"
done
for p in $cfg; do
  f=$(printf %s "$p" | sed -e "s|%h|$HOME|g" -e "s|%u|$(id -un)|g" -e "s|%%|%|g")
  case "$f" in /*) ;; *) f="$HOME/$f" ;; esac
  if [ -f "$f" ]; then
    m=$(stat -c %a "$f" 2>/dev/null || stat -f %Lp "$f" 2>/dev/null)
    echo "@@FILE $m $f"
    if [ -r "$f" ]; then cat "$f"; echo; else echo "@@UNREADABLE"; fi
    echo "@@END"
  else
    echo "@@MISSING $f"
  fi
done
"#;

/// The probe as one command line.
pub fn probe_command() -> String {
    format!("sh -c {}", crate::container::sh_quote(PROBE))
}

/// First line of the every-user probe's answer.
const HELLO_ALL: &str = "@@REACHERCM-AKA1";

/// Finds out whether the login can read every user's files: it is root, or
/// `sudo` lets it in without a password. Then runs [`ALL_USERS_INNER`] (its
/// `$1`) as root; otherwise says `@@NOROOT` and stops.
pub const ALL_USERS_OUTER: &str = r#"echo @@REACHERCM-AKA1
if [ "$(id -u 2>/dev/null)" = 0 ]; then echo "@@VIA root"; exec sh -c "$1" reachercm
elif command -v sudo >/dev/null 2>&1 && sudo -n true 2>/dev/null; then echo "@@VIA sudo"; exec sudo -n sh -c "$1" reachercm
else echo "@@NOROOT"; fi
"#;

/// As root: every account in the password database that has a key file sshd
/// would read, each between `@@BEGINUSER` and `@@ENDUSER` in the same form
/// as [`PROBE`]. The files are asked of `sshd -T -C user=…` so `Match User`
/// blocks count; without it, the config files, else OpenSSH's default.
pub const ALL_USERS_INNER: &str = r#"akc=$( { sshd -T 2>/dev/null </dev/null; for f in /etc/ssh/sshd_config.d/*.conf /etc/ssh/sshd_config; do [ -r "$f" ] && cat "$f"; done; } 2>/dev/null | awk 'tolower($1)=="authorizedkeyscommand" && $2!="none"{$1="";print;exit}')
[ -n "$akc" ] && echo "@@COMMAND$akc"
dflt=$(for f in /etc/ssh/sshd_config.d/*.conf /etc/ssh/sshd_config; do [ -r "$f" ] && cat "$f"; echo "@@EOF"; done 2>/dev/null | awk '$1=="@@EOF"{m=0;next} tolower($1)=="match"{m=1} !m && tolower($1)=="authorizedkeysfile"{$1="";print;exit}')
{ getent passwd 2>/dev/null || cat /etc/passwd; } | while IFS=: read -r u _ _ _ _ h _; do
  [ -n "$u" ] && [ -n "$h" ] || continue
  cfg=$(sshd -T -C "user=$u,host=localhost,addr=127.0.0.1" 2>/dev/null </dev/null | awk 'tolower($1)=="authorizedkeysfile"{$1="";print;exit}')
  src=sshd-T
  if [ -z "$cfg" ]; then cfg=$dflt; src=config; fi
  if [ -z "$cfg" ]; then cfg=".ssh/authorized_keys .ssh/authorized_keys2"; src=default; fi
  found=
  for p in $cfg; do
    f=$(printf %s "$p" | sed -e "s|%h|$h|g" -e "s|%u|$u|g" -e "s|%%|%|g")
    case "$f" in /*) ;; *) f="$h/$f" ;; esac
    [ -f "$f" ] && found=1
  done
  [ -n "$found" ] || continue
  echo "@@BEGINUSER $u"
  echo "@@USER $u"
  echo "@@SOURCE $src"
  for d in "$h" "$h/.ssh"; do
    m=$(stat -c %a "$d" 2>/dev/null || stat -f %Lp "$d" 2>/dev/null)
    echo "@@DIR $m $d"
  done
  for p in $cfg; do
    f=$(printf %s "$p" | sed -e "s|%h|$h|g" -e "s|%u|$u|g" -e "s|%%|%|g")
    case "$f" in /*) ;; *) f="$h/$f" ;; esac
    if [ -f "$f" ]; then
      m=$(stat -c %a "$f" 2>/dev/null || stat -f %Lp "$f" 2>/dev/null)
      echo "@@FILE $m $f"
      if [ -r "$f" ]; then cat "$f"; echo; else echo "@@UNREADABLE"; fi
      echo "@@END"
    else
      echo "@@MISSING $f"
    fi
  done
  echo "@@ENDUSER"
done
"#;

/// The every-user probe as one command line.
pub fn all_users_command() -> String {
    format!(
        "sh -c {} reachercm {}",
        crate::container::sh_quote(ALL_USERS_OUTER),
        crate::container::sh_quote(ALL_USERS_INNER)
    )
}

/// Every user's keys on a server, read as root.
#[derive(Debug, Clone, Serialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct AllUsersReport {
    /// False when the host did not run the probe (not a POSIX shell).
    pub supported: bool,
    /// How root was had: `root` (logged in as root) or `sudo`; `None` when
    /// it could not be, and only the login user can be read.
    pub via: Option<String>,
    /// One report per user with a key file, in the password database's order.
    pub users: Vec<Report>,
}

/// Read the every-user probe's output.
pub fn parse_all_users(out: &str) -> AllUsersReport {
    let mut lines = out.lines();
    if !lines.by_ref().any(|l| l.trim() == HELLO_ALL) {
        return AllUsersReport::default();
    }
    let mut all = AllUsersReport { supported: true, ..Default::default() };
    let mut keys_command: Option<String> = None;
    let mut block: Option<String> = None;
    for raw in lines {
        let line = raw.trim_end();
        if let Some(b) = block.as_mut() {
            if line == "@@ENDUSER" {
                let text = block.take().unwrap_or_default();
                all.users.push(parse_report(&text));
            } else {
                b.push_str(raw);
                b.push('\n');
            }
            continue;
        }
        if let Some(via) = line.strip_prefix("@@VIA ") {
            all.via = Some(via.trim().to_string());
        } else if line == "@@NOROOT" {
            all.via = None;
        } else if let Some(cmd) = line.strip_prefix("@@COMMAND") {
            keys_command = Some(cmd.trim().to_string()).filter(|c| !c.is_empty());
        } else if line.starts_with("@@BEGINUSER ") {
            block = Some(format!("{HELLO}\n"));
        }
    }
    // A cut-off answer: keep the user that was arriving.
    if let Some(text) = block.take() {
        all.users.push(parse_report(&text));
    }
    for u in &mut all.users {
        u.keys_command = keys_command.clone();
    }
    all
}

/// One line of a file.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    /// 1-based line number in its file.
    pub line: usize,
    /// `from="…",restrict,…` when the line has options.
    pub options: Option<String>,
    /// `ssh-ed25519`, `ssh-rsa`, … as written.
    pub algo: Option<String>,
    pub fingerprint: Option<String>,
    /// Key size in bits, for RSA.
    pub bits: Option<u32>,
    pub comment: Option<String>,
    /// The public key as `type base64` (no options, no comment), for copying.
    pub key: Option<String>,
    /// What is wrong with the line, for the list to warn about.
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct KeyFile {
    pub path: String,
    /// Octal mode as `stat` printed it (`600`), when known.
    pub mode: Option<String>,
    pub exists: bool,
    pub readable: bool,
    pub entries: Vec<Entry>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    /// False when the host did not run the probe (not a POSIX shell).
    pub supported: bool,
    pub user: Option<String>,
    /// Where the file list came from: `sshd-T`, `config` or `default`.
    pub source: Option<String>,
    /// sshd's `AuthorizedKeysCommand`, when keys come from it too.
    pub keys_command: Option<String>,
    pub files: Vec<KeyFile>,
    pub warnings: Vec<String>,
}

/// Read the probe's output into a report.
pub fn parse_report(out: &str) -> Report {
    let mut lines = out.lines();
    if !lines.by_ref().any(|l| l.trim() == HELLO) {
        return Report::default();
    }
    let mut report = Report { supported: true, ..Default::default() };
    let mut current: Option<(KeyFile, Vec<String>)> = None;
    for raw in lines {
        if let Some((file, body)) = current.as_mut() {
            if raw == "@@END" {
                let (file, body) = current.take().unwrap();
                report.files.push(finish_file(file, &body));
            } else if raw == "@@UNREADABLE" {
                file.readable = false;
            } else {
                body.push(raw.to_string());
            }
            continue;
        }
        let line = raw.trim_end();
        if let Some(user) = line.strip_prefix("@@USER ") {
            report.user = Some(user.trim().to_string()).filter(|u| !u.is_empty());
        } else if let Some(src) = line.strip_prefix("@@SOURCE ") {
            report.source = Some(src.trim().to_string());
        } else if let Some(cmd) = line.strip_prefix("@@COMMAND") {
            report.keys_command = Some(cmd.trim().to_string()).filter(|c| !c.is_empty());
        } else if let Some(rest) = line.strip_prefix("@@DIR ") {
            let (mode, dir) = split_mode(rest);
            if let Some(m) = mode.as_deref().and_then(|m| u32::from_str_radix(m, 8).ok()) {
                if m & 0o022 != 0 {
                    report.warnings.push(format!("{dir} is writable by others (mode {:o}); sshd ignores keys under it", m));
                }
            }
        } else if let Some(rest) = line.strip_prefix("@@FILE ") {
            let (mode, path) = split_mode(rest);
            current = Some((KeyFile { path, mode, exists: true, readable: true, entries: Vec::new(), warnings: Vec::new() }, Vec::new()));
        } else if let Some(path) = line.strip_prefix("@@MISSING ") {
            report.files.push(KeyFile { path: path.to_string(), mode: None, exists: false, readable: false, entries: Vec::new(), warnings: Vec::new() });
        }
    }
    // A cut-off answer: keep what arrived.
    if let Some((file, body)) = current.take() {
        report.files.push(finish_file(file, &body));
    }
    report
}

/// `600 /home/u/.ssh/authorized_keys` → mode and path; the mode can be
/// empty when `stat` was missing, leaving only the path.
fn split_mode(rest: &str) -> (Option<String>, String) {
    match rest.split_once(' ') {
        Some((m, p)) if !m.is_empty() && m.bytes().all(|b| b.is_ascii_digit()) => (Some(m.to_string()), p.to_string()),
        Some(("", p)) => (None, p.to_string()),
        _ => (None, rest.to_string()),
    }
}

fn finish_file(mut file: KeyFile, body: &[String]) -> KeyFile {
    if let Some(m) = file.mode.as_deref().and_then(|m| u32::from_str_radix(m, 8).ok()) {
        if m & 0o022 != 0 {
            file.warnings.push(format!("Writable by others (mode {m:o}); sshd ignores this file"));
        }
    }
    let mut seen: Vec<(String, usize)> = Vec::new();
    for (i, text) in body.iter().enumerate() {
        let Some(mut entry) = parse_line(i + 1, text) else { continue };
        if let Some(fp) = entry.fingerprint.clone() {
            if let Some((_, first)) = seen.iter().find(|(f, _)| *f == fp) {
                entry.warnings.push(format!("Same key as line {first}"));
            } else {
                seen.push((fp, entry.line));
            }
        }
        file.entries.push(entry);
    }
    file
}

const KEY_TYPES: &[&str] = &[
    "ssh-ed25519",
    "ssh-rsa",
    "ssh-dss",
    "ecdsa-sha2-nistp256",
    "ecdsa-sha2-nistp384",
    "ecdsa-sha2-nistp521",
    "sk-ssh-ed25519@openssh.com",
    "sk-ecdsa-sha2-nistp256@openssh.com",
    "ssh-ed25519-cert-v01@openssh.com",
    "ssh-rsa-cert-v01@openssh.com",
];

/// One line of `authorized_keys`; `None` for blank lines and comments.
pub fn parse_line(line: usize, text: &str) -> Option<Entry> {
    let text = text.trim();
    if text.is_empty() || text.starts_with('#') {
        return None;
    }
    let (options, rest) = if KEY_TYPES.iter().any(|t| text.starts_with(&format!("{t} "))) {
        (None, text)
    } else {
        let end = options_end(text);
        (Some(text[..end].to_string()), text[end..].trim_start())
    };
    let mut entry = Entry { line, options, algo: None, fingerprint: None, bits: None, comment: None, key: None, warnings: Vec::new() };
    let mut parts = rest.splitn(3, char::is_whitespace);
    let (Some(algo), Some(b64)) = (parts.next(), parts.next()) else {
        entry.warnings.push("Not a key line sshd can read".into());
        return Some(entry);
    };
    entry.algo = Some(algo.to_string());
    entry.comment = parts.next().map(|c| c.trim().to_string()).filter(|c| !c.is_empty());
    entry.key = Some(format!("{algo} {b64}"));
    match PublicKey::from_openssh(&format!("{algo} {b64}")) {
        Ok(key) => {
            entry.fingerprint = Some(key.fingerprint(Default::default()).to_string());
            if let Some(rsa) = key.key_data().rsa() {
                let bits = rsa_bits(rsa);
                entry.bits = Some(bits);
                if bits < 2048 {
                    entry.warnings.push(format!("RSA key of {bits} bits is too weak; current OpenSSH refuses it"));
                }
            }
            if algo == "ssh-dss" {
                entry.warnings.push("DSA keys are disabled in current OpenSSH".into());
            }
        }
        Err(_) => entry.warnings.push("The key data is damaged or of an unknown type".into()),
    }
    Some(entry)
}

fn rsa_bits(rsa: &russh::keys::ssh_key::public::RsaPublicKey) -> u32 {
    rsa.key_size()
}

/// Where the options part of a line ends: the first whitespace outside
/// double quotes (`command="a b"` keeps its space).
fn options_end(text: &str) -> usize {
    let mut quoted = false;
    let mut escaped = false;
    for (i, c) in text.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => return i,
            _ => {}
        }
    }
    text.len()
}

#[cfg(test)]
#[path = "authorized_keys_tests.rs"]
mod tests;
