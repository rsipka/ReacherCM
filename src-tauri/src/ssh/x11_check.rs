//! Why X11 forwarding does not work on a server: a read-only look at what
//! sshd needs for it (X11Forwarding, an xauth program), run over a
//! connection that is already open. sshd refuses the X11 request when
//! X11Forwarding is off or it cannot find xauth (session.c
//! session_setup_x11fwd), and those are the usual causes.
//!
//! `sshd -T` gives the real settings but needs root; otherwise the config
//! files are read as sshd reads them: the first value wins, an Include is
//! read where it stands, and nothing after the first Match counts for
//! every login.

use serde::Serialize;

/// Where xauth usually is, for a PATH without it (sshd uses its own
/// compiled-in path, not the login's PATH).
const XAUTH_PATHS: &str = "/usr/bin/xauth /usr/X11R6/bin/xauth /usr/local/bin/xauth /usr/openwin/bin/xauth /opt/X11/bin/xauth";

/// The script: markers on lines of their own, then what they name.
pub fn check_command() -> String {
    let script = format!(
        concat!(
            "x=$(command -v xauth 2>/dev/null); ",
            "if [ -z \"$x\" ]; then for p in {paths}; do if [ -x \"$p\" ]; then x=$p; break; fi; done; fi; ",
            "echo \"@xauth $x\"; ",
            "echo \"@os $(uname -s 2>/dev/null)\"; ",
            "s=$(command -v sshd 2>/dev/null || echo /usr/sbin/sshd); ",
            "if [ \"$(id -u 2>/dev/null)\" = 0 ] && t=$($s -T 2>/dev/null); then echo '@sshdT'; printf '%s\\n' \"$t\" | grep -i '^x11'; fi; ",
            "for f in /etc/ssh/sshd_config /etc/ssh/sshd_config.d/*.conf; do ",
            "if [ -r \"$f\" ]; then echo \"@file $f\"; head -c 65536 \"$f\"; echo; elif [ -e \"$f\" ]; then echo \"@unreadable $f\"; fi; ",
            "done"
        ),
        paths = XAUTH_PATHS
    );
    format!("sh -c {}", crate::container::sh_quote(&script))
}

/// What the check found.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct X11ServerReport {
    /// The check ran (the server has a POSIX shell).
    pub ran: bool,
    /// `uname -s`.
    pub os: String,
    /// The xauth program found, if any.
    pub xauth: Option<String>,
    /// X11Forwarding in force, as far as it could be found out.
    pub x11_forwarding: Option<String>,
    pub x11_use_localhost: Option<String>,
    /// The values come from `sshd -T`, not from reading the files.
    pub from_sshd_t: bool,
    /// A config file could not be read, so the values may be wrong.
    pub unreadable: Vec<String>,
    /// X11Forwarding is set differently under a Match block.
    pub match_blocks: bool,
}

impl X11ServerReport {
    /// sshd's X11Forwarding: OpenSSH's default is no.
    pub fn forwarding_on(&self) -> bool {
        self.x11_forwarding.as_deref().is_some_and(|v| v.eq_ignore_ascii_case("yes"))
    }
}

/// Reads what `check_command` printed.
pub fn parse_check(out: &str) -> X11ServerReport {
    let mut r = X11ServerReport::default();
    let mut files: Vec<(String, String)> = Vec::new();
    let mut sshd_t: Option<String> = None;
    // Where the lines after a marker go: `sshd -T`, or a file by index.
    enum Cur {
        Nothing,
        SshdT,
        File(usize),
    }
    let mut current = Cur::Nothing;
    for line in out.lines() {
        if let Some(rest) = line.strip_prefix("@xauth") {
            r.ran = true;
            let v = rest.trim();
            r.xauth = (!v.is_empty()).then(|| v.to_string());
            current = Cur::Nothing;
        } else if let Some(rest) = line.strip_prefix("@os") {
            r.os = rest.trim().to_string();
            current = Cur::Nothing;
        } else if line == "@sshdT" {
            sshd_t = Some(String::new());
            current = Cur::SshdT;
        } else if let Some(rest) = line.strip_prefix("@file ") {
            files.push((rest.trim().to_string(), String::new()));
            current = Cur::File(files.len() - 1);
        } else if let Some(rest) = line.strip_prefix("@unreadable ") {
            r.unreadable.push(rest.trim().to_string());
            current = Cur::Nothing;
        } else {
            let target = match current {
                Cur::Nothing => None,
                Cur::SshdT => sshd_t.as_mut(),
                Cur::File(i) => files.get_mut(i).map(|(_, t)| t),
            };
            if let Some(t) = target {
                t.push_str(line);
                t.push('\n');
            }
        }
    }
    if let Some(t) = sshd_t.filter(|t| !t.trim().is_empty()) {
        r.from_sshd_t = true;
        for line in t.lines() {
            let mut w = line.split_whitespace();
            match (w.next().map(str::to_ascii_lowercase).as_deref(), w.next()) {
                (Some("x11forwarding"), Some(v)) => r.x11_forwarding = Some(v.to_string()),
                (Some("x11uselocalhost"), Some(v)) => r.x11_use_localhost = Some(v.to_string()),
                _ => {}
            }
        }
        return r;
    }
    let main = files.iter().find(|(p, _)| p == "/etc/ssh/sshd_config").map(|(_, t)| t.as_str());
    if let Some(main) = main {
        let mut found = Found::default();
        read_config(main, &files, &mut found, 0);
        r.x11_forwarding = found.forwarding;
        r.x11_use_localhost = found.localhost;
        r.match_blocks = found.in_match;
    }
    r
}

#[derive(Default)]
struct Found {
    forwarding: Option<String>,
    localhost: Option<String>,
    /// A Match block was reached: values from here on are not global.
    matched: bool,
    /// X11Forwarding is set inside a Match block.
    in_match: bool,
}

/// One keyword and its value, as sshd splits a line (`Key value`,
/// `Key=value`), without comments.
fn split(line: &str) -> Option<(String, &str)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let at = line.find(|c: char| c.is_whitespace() || c == '=')?;
    let key = line[..at].to_ascii_lowercase();
    let rest = line[at..].trim_start_matches(|c: char| c.is_whitespace() || c == '=');
    let value = rest.split_whitespace().next().unwrap_or("");
    Some((key, value))
}

/// Whether `path` matches an Include pattern: a plain path or one `*`.
fn include_matches(pattern: &str, path: &str) -> bool {
    match pattern.split_once('*') {
        Some((a, b)) => path.len() >= a.len() + b.len() && path.starts_with(a) && path.ends_with(b) && !path[a.len()..path.len() - b.len()].contains('/'),
        None => pattern == path,
    }
}

fn read_config(text: &str, files: &[(String, String)], found: &mut Found, depth: u8) {
    for line in text.lines() {
        let Some((key, value)) = split(line) else { continue };
        match key.as_str() {
            "match" => found.matched = true,
            "include" if depth < 8 => {
                for pattern in line.split_whitespace().skip(1) {
                    // Relative names are under /etc/ssh.
                    let pattern = if pattern.starts_with('/') { pattern.to_string() } else { format!("/etc/ssh/{pattern}") };
                    let mut hits: Vec<_> = files.iter().filter(|(p, _)| include_matches(&pattern, p)).collect();
                    hits.sort_by(|a, b| a.0.cmp(&b.0));
                    for (_, t) in hits {
                        read_config(t, files, found, depth + 1);
                    }
                }
            }
            "x11forwarding" if found.matched => found.in_match = true,
            "x11forwarding" if found.forwarding.is_none() => found.forwarding = Some(value.to_string()),
            "x11uselocalhost" if !found.matched && found.localhost.is_none() => found.localhost = Some(value.to_string()),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn include_first_value_wins() {
        // Debian/Ubuntu: Include at the top, X11Forwarding yes further down.
        let out = "@xauth /usr/bin/xauth\n@os Linux\n@file /etc/ssh/sshd_config\nInclude /etc/ssh/sshd_config.d/*.conf\nX11Forwarding yes\n\n@file /etc/ssh/sshd_config.d/50-local.conf\nX11Forwarding no\n";
        let r = parse_check(out);
        assert!(r.ran);
        assert_eq!(r.xauth.as_deref(), Some("/usr/bin/xauth"));
        assert_eq!(r.os, "Linux");
        assert_eq!(r.x11_forwarding.as_deref(), Some("no"));
        assert!(!r.forwarding_on());
    }

    #[test]
    fn unset_is_openssh_default_and_match_is_noted() {
        let out = "@xauth \n@os Linux\n@file /etc/ssh/sshd_config\n#X11Forwarding yes\nX11UseLocalhost=no\nMatch User admin\n  X11Forwarding yes\n";
        let r = parse_check(out);
        assert_eq!(r.xauth, None);
        assert_eq!(r.x11_forwarding, None);
        assert_eq!(r.x11_use_localhost.as_deref(), Some("no"));
        assert!(r.match_blocks);
        assert!(!r.forwarding_on());
    }

    #[test]
    fn sshd_t_wins() {
        let out = "@xauth /usr/bin/xauth\n@os Linux\n@sshdT\nx11forwarding yes\nx11uselocalhost yes\n@file /etc/ssh/sshd_config\nX11Forwarding no\n";
        let r = parse_check(out);
        assert!(r.from_sshd_t);
        assert!(r.forwarding_on());
    }

    #[test]
    fn unreadable_and_no_shell() {
        let r = parse_check("@xauth /usr/bin/xauth\n@os Linux\n@unreadable /etc/ssh/sshd_config\n");
        assert_eq!(r.unreadable, vec!["/etc/ssh/sshd_config".to_string()]);
        assert_eq!(r.x11_forwarding, None);
        assert!(!parse_check("bad command name \"sh\"\n").ran);
    }

    #[test]
    fn include_patterns() {
        assert!(include_matches("/etc/ssh/sshd_config.d/*.conf", "/etc/ssh/sshd_config.d/10-x.conf"));
        assert!(!include_matches("/etc/ssh/sshd_config.d/*.conf", "/etc/ssh/sshd_config.d/sub/x.conf"));
        assert!(include_matches("/etc/ssh/extra", "/etc/ssh/extra"));
    }
}
