//! Adding a public key to a server's authorized keys, and taking it back.
//!
//! One command per server over a connection the caller opened with the
//! session's own login. On a POSIX host the file is backed up first (kept
//! next to it as `<file>.reachercm-<time>`, our own backups older than 30
//! days are pruned), the key is added once (a line already there is left
//! alone), and the file is read back. Windows OpenSSH gets the same in
//! PowerShell, including the `administrators_authorized_keys` file and its
//! permissions. MikroTik RouterOS takes the key through `/user ssh-keys add`.
//!
//! Whether a fresh login with the new key works is checked by the caller,
//! which then asks for [`undo_command`] if it does not.

use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde::{Deserialize, Serialize};

const HELLO: &str = "@@REACHERCM-KD1";

/// What runs the command on the far side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Posix,
    Windows,
    Mikrotik,
}

/// Where the key goes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Target {
    /// The file sshd reads for the user who logged in.
    Login,
    /// Another user's file, written as that user through `sudo -n`.
    User { name: String },
    /// A file named by hand (`~/` is the login user's home).
    Path { path: String },
    /// Windows: `%ProgramData%\ssh\administrators_authorized_keys`.
    WindowsAdmin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Added,
    Present,
    /// Taken out (or commented out).
    Removed,
    /// Asked to take out a key the file did not have.
    Absent,
    Undone,
    Failed,
}

/// What happened on one server.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    pub status: Status,
    /// Why it failed, as a short code the frontend words
    /// (`no_sudo`, `sudo_password`, `no_user`, `mkdir`, `backup`, `write`,
    /// `undo`, `conflict`, `not_posix`, `routeros`, `no_answer`).
    pub code: Option<String>,
    /// The server's own words, when it said anything useful.
    pub detail: String,
    pub file: Option<String>,
    pub backup: Option<String>,
}

impl Outcome {
    fn failed(code: &str, detail: impl Into<String>) -> Self {
        Self { status: Status::Failed, code: Some(code.into()), detail: detail.into(), file: None, backup: None }
    }
}

/// `type base64`, the part of a public key line that names the key.
pub fn key_body(public_line: &str) -> Option<String> {
    let mut parts = public_line.split_whitespace();
    let algo = parts.next()?;
    let data = parts.next()?;
    if !(algo.starts_with("ssh-") || algo.starts_with("ecdsa-") || algo.starts_with("sk-")) {
        return None;
    }
    if !data.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/' || b == b'=') {
        return None;
    }
    Some(format!("{algo} {data}"))
}

/// The comment of a public key line, if it has one.
fn key_comment(public_line: &str) -> Option<String> {
    let mut parts = public_line.splitn(3, char::is_whitespace);
    parts.next()?;
    parts.next()?;
    parts.next().map(|c| c.trim().to_string()).filter(|c| !c.is_empty())
}

/// A user name `sudo -u` and RouterOS take as it is.
fn valid_user(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('-')
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-@".contains(&b))
}

fn check(platform: Platform, target: &Target) -> Result<(), String> {
    match (platform, target) {
        (_, Target::User { name }) if !valid_user(name) => Err(format!("'{name}' is not a user name this can use.")),
        (_, Target::Path { path }) if path.trim().is_empty() || path.contains(['\n', '\r', '\0']) => {
            Err("The file path is empty or has a line break in it.".into())
        }
        (Platform::Posix, Target::WindowsAdmin) => Err("The Windows administrators file is only for Windows servers.".into()),
        (Platform::Windows, Target::User { .. } | Target::Path { .. }) => {
            Err("On Windows the key can go to the login user's file or the administrators file.".into())
        }
        (Platform::Mikrotik, Target::Path { .. } | Target::WindowsAdmin) => {
            Err("On MikroTik the key goes to a RouterOS user, not a file.".into())
        }
        _ => Ok(()),
    }
}

/// The POSIX side. Arguments: action (`add`/`undo`), file (`@sshd` for the
/// one sshd reads), the line, the key body, the backup to restore.
pub const POSIX: &str = r##"echo @@REACHERCM-KD1
act=$1 spec=$2 line=$3 key=$4 bak=$5
if [ "$spec" = "@sshd" ]; then
  cfg=$( { sshd -T 2>/dev/null; } | awk 'tolower($1)=="authorizedkeysfile"{print $2;exit}')
  [ -z "$cfg" ] && cfg=$(for f in /etc/ssh/sshd_config.d/*.conf /etc/ssh/sshd_config; do [ -r "$f" ] && cat "$f"; echo "@@EOF"; done 2>/dev/null | awk '$1=="@@EOF"{m=0;next} tolower($1)=="match"{m=1} !m && tolower($1)=="authorizedkeysfile"{print $2;exit}')
  [ -z "$cfg" ] && cfg=.ssh/authorized_keys
  f=$(printf %s "$cfg" | sed -e "s|%h|$HOME|g" -e "s|%u|$(id -un)|g" -e "s|%%|%|g")
else
  f=$spec
  case "$f" in "~/"*) f="$HOME/${f#??}" ;; esac
fi
case "$f" in /*) ;; *) f="$HOME/$f" ;; esac
echo "@@FILE $f"
d=$(dirname "$f")
if [ "$act" = undo ]; then
  # Only an exact, unique line is ours. Work from a fresh snapshot so
  # other grants, revocations and comments survive the approval window.
  conflict() { echo "@@FAIL conflict"; exit 0; }
  [ -f "$f" ] && [ ! -L "$f" ] || conflict
  tmp=$(mktemp -d "$d/.reachercm-undo.XXXXXXXX") || conflict
  trap 'rm -rf "$tmp"' EXIT
  cp -p "$f" "$tmp/current" && cp -p "$tmp/current" "$tmp/next" || conflict
  export LC_ALL=C
  # Decline binary files on awk implementations that truncate at NUL.
  tr -d '\000' < "$tmp/current" > "$tmp/text" && cmp -s "$tmp/current" "$tmp/text" || conflict
  # Byte offsets keep unrelated bytes, even a final unterminated line.
  offset=$(entry="$line" awk '
    $0 == ENVIRON["entry"] { at=pos; count++ }
    { pos+=length($0)+1 }
    END { if (count!=1) exit 1; printf "%.0f", at }
  ' "$tmp/current") || conflict
  end=$((offset + ${#line} + 1))
  [ "$end" -le "$(wc -c < "$tmp/current")" ] || conflict
  { head -c "$offset" "$tmp/current" && tail -c "+$((end+1))" "$tmp/current"; } > "$tmp/next" || conflict
  cmp -s "$tmp/current" "$f" && [ ! -L "$f" ] || conflict
  mv -f "$tmp/next" "$f" && echo @@UNDONE || echo "@@FAIL undo"
  exit 0
fi
if [ "$act" = restore ]; then
  cat "$bak" > "$f" && echo @@UNDONE || echo "@@FAIL undo"
  exit 0
fi
if [ "$act" = dropbackup ]; then
  case "$bak" in *.reachercm-*) rm -f "$bak" && echo @@UNDONE || echo "@@FAIL undo" ;; *) echo "@@FAIL undo" ;; esac
  exit 0
fi
if [ "$act" = remove ] || [ "$act" = comment ]; then
  if [ ! -f "$f" ] || ! grep -v '^[[:space:]]*#' "$f" | grep -qF -- "$key"; then echo @@ABSENT; exit 0; fi
  b="$f.reachercm-$(date +%Y%m%d%H%M%S)-$$"
  cp -p "$f" "$b" || { echo "@@FAIL backup"; exit 0; }
  echo "@@BACKUP $b"
  find "$d" -maxdepth 1 -name "$(basename "$f").reachercm-*" -mtime +30 -exec rm -f {} \; 2>/dev/null
  if [ "$act" = comment ]; then
    awk -v k="$key" '{ if (index($0, k) && $0 !~ /^[[:space:]]*#/) print "# removed by Reacher CM: " $0; else print }' "$f" > "$f.reachercm-tmp"
  else
    grep -vF -- "$key" "$f" > "$f.reachercm-tmp"
  fi
  cat "$f.reachercm-tmp" > "$f"; rm -f "$f.reachercm-tmp"
  if grep -v '^[[:space:]]*#' "$f" | grep -qF -- "$key"; then echo "@@FAIL write"; else echo @@REMOVED; fi
  exit 0
fi
if [ -f "$f" ] && grep -qF -- "$key" "$f"; then echo @@PRESENT; exit 0; fi
if [ ! -d "$d" ]; then mkdir -p "$d" && chmod 700 "$d" || { echo "@@FAIL mkdir"; exit 0; }; fi
if [ -f "$f" ]; then
  b="$f.reachercm-$(date +%Y%m%d%H%M%S)-$$"
  cp -p "$f" "$b" || { echo "@@FAIL backup"; exit 0; }
  echo "@@BACKUP $b"
  find "$d" -maxdepth 1 -name "$(basename "$f").reachercm-*" -mtime +30 -exec rm -f {} \; 2>/dev/null
  if [ -s "$f" ] && [ "$(tail -c 1 "$f" | od -An -c | tr -d ' ')" != '\n' ]; then printf '\n' >> "$f"; fi
  printf '%s\n' "$line" >> "$f" || { echo "@@FAIL write"; exit 0; }
else
  (umask 077; printf '%s\n' "$line" > "$f") || { echo "@@FAIL write"; exit 0; }
fi
command -v restorecon >/dev/null 2>&1 && restorecon -R "$d" 2>/dev/null
if grep -qF -- "$key" "$f"; then echo @@ADDED; else echo "@@FAIL write"; fi
"##;

/// Before writing as another user: sudo must be there and need no password.
const SUDO_FIRST: &str = r#"command -v sudo >/dev/null 2>&1 || { echo @@REACHERCM-KD1; echo "@@FAIL no_sudo"; exit 3; }
id "$1" >/dev/null 2>&1 || { echo @@REACHERCM-KD1; echo "@@FAIL no_user"; exit 3; }
sudo -n true 2>/dev/null || { echo @@REACHERCM-KD1; echo "@@FAIL sudo_password"; exit 3; }
"#;

fn q(s: &str) -> String {
    crate::container::sh_quote(s)
}

fn posix_command(act: &str, target: &Target, line: &str, key: &str, backup: &str) -> String {
    let spec = match target {
        Target::Path { path } => path.trim().to_string(),
        _ => "@sshd".to_string(),
    };
    let args = [act, spec.as_str(), line, key, backup].map(q).join(" ");
    match target {
        Target::User { name } => format!(
            "sh -c {} reachercm {} && sudo -n -H -u {} sh -c {} reachercm {}",
            q(SUDO_FIRST),
            q(name),
            q(name),
            q(POSIX),
            args
        ),
        _ => format!("sh -c {} reachercm {}", q(POSIX), args),
    }
}

/// A PowerShell single-quoted string.
fn ps(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn windows_script(act: &str, target: &Target, line: &str, key: &str, backup: &str) -> String {
    let admin = match target {
        Target::WindowsAdmin => "'admin'",
        _ => "'auto'",
    };
    let header = format!(
        r#"$ErrorActionPreference = 'Stop'
Write-Output '{HELLO}'
$act = {act}; $mode = {admin}; $line = {line}; $key = {key}; $bak = {backup}
try {{
  if ($mode -eq 'auto') {{
    $groups = [Security.Principal.WindowsIdentity]::GetCurrent().Groups | ForEach-Object {{ $_.Value }}
    if ($groups -contains 'S-1-5-32-544') {{ $mode = 'admin' }} else {{ $mode = 'user' }}
  }}
  if ($mode -eq 'admin') {{ $f = Join-Path $env:ProgramData 'ssh\administrators_authorized_keys' }} else {{ $f = Join-Path $env:USERPROFILE '.ssh\authorized_keys' }}
  Write-Output "@@FILE $f"
  $d = Split-Path $f
"#,
        act = ps(act),
        line = ps(line),
        key = ps(key),
        backup = ps(backup),
    );
    if act == "undo" {
        // Hold an exclusive handle from read to truncate. Work in bytes
        // through a reversible one-byte encoding to preserve all other lines.
        return header + r#"
  $stream = [IO.File]::Open($f, 'Open', 'ReadWrite', 'None')
  try {
    $enc = [Text.Encoding]::GetEncoding(28591)
    $reader = [IO.BinaryReader]::new($stream)
    $text = $enc.GetString($reader.ReadBytes([int]$stream.Length))
    $entry = $enc.GetString([Text.Encoding]::UTF8.GetBytes($line))
    $hits = [regex]::Matches($text, '(?m)^' + [regex]::Escape($entry) + '(?:\r?\n|\z)')
    if ($hits.Count -ne 1 -or $hits[0].Length -ne ($entry.Length + 2)) { Write-Output '@@FAIL conflict'; exit 0 }
    $keep = $enc.GetBytes($text.Remove($hits[0].Index, $hits[0].Length))
    $stream.Position = 0
    $stream.Write($keep, 0, $keep.Length)
    $stream.SetLength($keep.Length)
    $stream.Flush($true)
  } finally { $stream.Dispose() }
  Write-Output '@@UNDONE'
} catch { Write-Output ('@@FAIL conflict ' + $_.Exception.Message) }
"#;
    }
    header + r#"
  if ($act -eq 'restore') {
    Copy-Item -LiteralPath $bak -Destination $f -Force
    Write-Output '@@UNDONE'; exit 0
  }
  if ($act -eq 'dropbackup') {
    if ($bak -like '*.reachercm-*') { Remove-Item -LiteralPath $bak -Force; Write-Output '@@UNDONE' } else { Write-Output '@@FAIL undo' }
    exit 0
  }
  if ($act -eq 'remove' -or $act -eq 'comment') {
    $live = { param($t) $t | Where-Object { $_.Contains($key) -and -not $_.TrimStart().StartsWith('#') } }
    if (-not (Test-Path -LiteralPath $f) -or -not (& $live (Get-Content -LiteralPath $f))) { Write-Output '@@ABSENT'; exit 0 }
    $b = $f + '.reachercm-' + (Get-Date -Format 'yyyyMMddHHmmss') + '-' + $PID
    Copy-Item -LiteralPath $f -Destination $b
    Write-Output "@@BACKUP $b"
    $out = @(Get-Content -LiteralPath $f | ForEach-Object {
      if ($_.Contains($key) -and -not $_.TrimStart().StartsWith('#')) { if ($act -eq 'comment') { '# removed by Reacher CM: ' + $_ } } else { $_ }
    })
    [IO.File]::WriteAllLines($f, [string[]]$out, (New-Object Text.UTF8Encoding $false))
    if (& $live (Get-Content -LiteralPath $f)) { Write-Output '@@FAIL write' } else { Write-Output '@@REMOVED' }
    exit 0
  }
  if ((Test-Path -LiteralPath $f) -and ((Get-Content -Raw -LiteralPath $f) -like "*$key*")) { Write-Output '@@PRESENT'; exit 0 }
  if (-not (Test-Path -LiteralPath $d)) { New-Item -ItemType Directory -Path $d -Force | Out-Null }
  $text = ''
  if (Test-Path -LiteralPath $f) {
    $b = $f + '.reachercm-' + (Get-Date -Format 'yyyyMMddHHmmss') + '-' + $PID
    Copy-Item -LiteralPath $f -Destination $b
    Write-Output "@@BACKUP $b"
    $leaf = Split-Path $f -Leaf
    Get-ChildItem -LiteralPath $d -Filter ($leaf + '.reachercm-*') | Where-Object { $_.LastWriteTime -lt (Get-Date).AddDays(-30) } | Remove-Item -Force
    $text = [IO.File]::ReadAllText($f)
    if ($text.Length -gt 0 -and -not $text.EndsWith("`n")) { $text += "`r`n" }
  }
  [IO.File]::WriteAllText($f, $text + $line + "`r`n", (New-Object Text.UTF8Encoding $false))
  if ($mode -eq 'admin') { icacls.exe $f /inheritance:r /grant '*S-1-5-32-544:F' /grant '*S-1-5-18:F' | Out-Null }
  if ((Get-Content -Raw -LiteralPath $f) -like "*$key*") { Write-Output '@@ADDED' } else { Write-Output '@@FAIL write' }
} catch {
  Write-Output ('@@FAIL write ' + $_.Exception.Message)
}
"#
}

fn windows_command(script: &str) -> String {
    let utf16: Vec<u8> = script.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    format!("powershell -NoProfile -NonInteractive -EncodedCommand {}", B64.encode(utf16))
}

/// A RouterOS double-quoted string.
fn ros(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        if matches!(c, '"' | '\\' | '$' | '?') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

fn mikrotik_user<'a>(target: &'a Target, login_user: &'a str) -> &'a str {
    match target {
        Target::User { name } => name,
        _ => login_user,
    }
}

/// The command that adds `public_line` (`type base64 comment`) on a server.
pub fn add_command(platform: Platform, target: &Target, public_line: &str, login_user: &str) -> Result<String, String> {
    check(platform, target)?;
    let line = public_line.trim();
    if line.contains(['\r', '\n', '\0']) {
        return Err("Expected one public key line.".into());
    }
    let key = key_body(line).ok_or("That public key is not in OpenSSH format.")?;
    Ok(match platform {
        Platform::Posix => posix_command("add", target, line, &key, ""),
        Platform::Windows => windows_command(&windows_script("add", target, line, &key, "")),
        Platform::Mikrotik => {
            if key_comment(line).is_none() {
                return Err("RouterOS cannot undo deployment of a key without an owner comment.".into());
            }
            let user = mikrotik_user(target, login_user);
            if !valid_user(user) {
                return Err(format!("'{user}' is not a user name this can use."));
            }
            format!("/user ssh-keys add user={} key={}", ros(user), ros(line))
        }
    })
}

/// Undo an addition only when its original line can be identified.
pub fn undo_command(
    platform: Platform,
    target: &Target,
    public_line: &str,
    login_user: &str,
    _backup: Option<&str>,
) -> Result<String, String> {
    check(platform, target)?;
    let line = public_line.trim();
    if line.contains(['\r', '\n', '\0']) {
        return Err("Expected one public key line.".into());
    }
    let key = key_body(line).ok_or("That public key is not in OpenSSH format.")?;
    Ok(match platform {
        Platform::Posix => posix_command("undo", target, line, &key, ""),
        Platform::Windows => windows_command(&windows_script("undo", target, line, &key, "")),
        Platform::Mikrotik => {
            let user = mikrotik_user(target, login_user);
            let owner = key_comment(line).ok_or("Without a comment on the key, RouterOS cannot tell which key to take back.")?;
            format!(
                "/user ssh-keys remove [find where user={} and key-owner={}]",
                ros(user),
                ros(&owner)
            )
        }
    })
}

/// The command that puts back a key that a removal took out: the backup
/// when there is one, else the key added again (RouterOS keeps no backup).
pub fn restore_command(
    platform: Platform,
    target: &Target,
    public_line: &str,
    login_user: &str,
    backup: Option<&str>,
) -> Result<String, String> {
    match (platform, backup.filter(|b| !b.is_empty())) {
        (Platform::Mikrotik, _) | (_, None) => add_command(platform, target, public_line, login_user),
        (_, Some(b)) => {
            check(platform, target)?;
            if !b.contains(".reachercm-") || b.contains(['\n', '\r', '\0']) {
                return Err("Invalid backup path.".into());
            }
            Ok(if platform == Platform::Windows {
                windows_command(&windows_script("restore", target, "", "", b))
            } else {
                posix_command("restore", target, "", "", b)
            })
        }
    }
}

/// The command that takes a key out of a server's authorized keys (or,
/// with `comment_out`, turns its lines into comments), after a backup.
/// `public_line` may be a bare `type base64`, for a key not in the vault.
pub fn remove_command(
    platform: Platform,
    target: &Target,
    public_line: &str,
    login_user: &str,
    comment_out: bool,
) -> Result<String, String> {
    check(platform, target)?;
    let line = public_line.trim();
    let key = key_body(line).ok_or("That public key is not in OpenSSH format.")?;
    let act = if comment_out { "comment" } else { "remove" };
    Ok(match platform {
        Platform::Posix => posix_command(act, target, line, &key, ""),
        Platform::Windows => windows_command(&windows_script(act, target, line, &key, "")),
        Platform::Mikrotik => {
            if comment_out {
                return Err("RouterOS keeps no file to comment a key out in; remove it instead.".into());
            }
            let user = mikrotik_user(target, login_user);
            let owner = key_comment(line).ok_or("RouterOS lists keys by their comment, and this key has none.")?;
            let find = format!("find where user={} and key-owner={}", ros(user), ros(&owner));
            format!(":if ([:len [/user ssh-keys {find}]] = 0) do={{:put \"@@ABSENT\"}} else={{/user ssh-keys remove [{find}]}}")
        }
    })
}

/// The command that deletes one of our own backups, once the change it was
/// kept for is known to work. Only a file named `*.reachercm-*` is touched.
pub fn drop_backup_command(platform: Platform, target: &Target, backup: &str) -> Result<String, String> {
    if !backup.contains(".reachercm-") || backup.contains(['\n', '\r', '\0']) {
        return Err("That is not a backup this app made.".into());
    }
    Ok(match platform {
        Platform::Posix => posix_command("dropbackup", target, "", "", backup),
        Platform::Windows => windows_command(&windows_script("dropbackup", target, "", "", backup)),
        Platform::Mikrotik => return Err("RouterOS changes leave no backup file.".into()),
    })
}

/// Read what a POSIX or Windows run printed.
pub fn parse(stdout: &str, stderr: &str) -> Outcome {
    let mut lines = stdout.lines().map(|l| l.trim_end_matches('\r'));
    if !lines.any(|l| l.trim() == HELLO) {
        let said = first_words(stdout, stderr);
        return Outcome::failed("not_posix", said);
    }
    let mut file = None;
    let mut backup = None;
    let mut status = None;
    let mut fail: Option<(String, String)> = None;
    for l in lines {
        if let Some(rest) = l.strip_prefix("@@FILE ") {
            file = Some(rest.to_string());
        } else if let Some(rest) = l.strip_prefix("@@BACKUP ") {
            backup = Some(rest.to_string());
        } else if l == "@@ADDED" {
            status = Some(Status::Added);
        } else if l == "@@PRESENT" {
            status = Some(Status::Present);
        } else if l == "@@UNDONE" {
            status = Some(Status::Undone);
        } else if l == "@@REMOVED" {
            status = Some(Status::Removed);
        } else if l == "@@ABSENT" {
            status = Some(Status::Absent);
        } else if let Some(rest) = l.strip_prefix("@@FAIL ") {
            let (code, words) = rest.split_once(' ').unwrap_or((rest, ""));
            fail = Some((code.to_string(), words.to_string()));
        }
    }
    match (fail, status) {
        (Some((code, words)), _) => {
            let detail = if words.is_empty() { first_words("", stderr) } else { words };
            Outcome { status: Status::Failed, code: Some(code), detail, file, backup }
        }
        (None, Some(status)) => Outcome { status, code: None, detail: String::new(), file, backup },
        (None, None) => Outcome { file, backup, ..Outcome::failed("no_answer", first_words(stdout, stderr)) },
    }
}

/// Read what RouterOS printed: nothing means it took the command.
pub fn parse_mikrotik(stdout: &str, stderr: &str, undo: bool) -> Outcome {
    let said = format!("{stdout}\n{stderr}");
    let said = said.trim();
    let done = if undo { Status::Undone } else { Status::Added };
    if said.lines().any(|l| l.trim() == "@@ABSENT") {
        return Outcome { status: Status::Absent, code: None, detail: String::new(), file: None, backup: None };
    }
    if said.is_empty() {
        return Outcome { status: done, code: None, detail: String::new(), file: None, backup: None };
    }
    let lower = said.to_lowercase();
    if !undo && lower.contains("already") {
        return Outcome { status: Status::Present, code: None, detail: String::new(), file: None, backup: None };
    }
    if lower.contains("expected end of command") || lower.contains("unknown parameter") {
        return Outcome::failed("routeros", first_words(said, ""));
    }
    Outcome::failed(if undo { "undo" } else { "write" }, first_words(said, ""))
}

/// The first few lines anyone said, for an error.
fn first_words(stdout: &str, stderr: &str) -> String {
    let text = if stderr.trim().is_empty() { stdout } else { stderr };
    text.lines().map(str::trim).filter(|l| !l.is_empty()).take(3).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
#[path = "key_deploy_tests.rs"]
mod tests;
