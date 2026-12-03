//! A server's own shell history, read over SSH for the command picker
//! (Ctrl+Shift+R): Atuin when it is installed there, otherwise the history
//! files of fish, zsh and bash.
//!
//! What comes back is only shown, never stored or synced. Lines that look
//! like they hold a secret (the same rules as the recorder's masking) are
//! left out rather than shown masked.
//!
//! How current it is depends on the shell: Atuin, fish and zsh with
//! INC_APPEND_HISTORY or SHARE_HISTORY write each command at once; bash
//! writes its file when the shell exits, unless PROMPT_COMMAND says
//! `history -a`.

use crate::history::scrub::Scrubber;

/// How many entries each source is read for.
pub const PER_SOURCE: usize = 3000;
/// The most commands handed to the picker.
pub const MAX_COMMANDS: usize = 2000;
/// A longer line is a pasted file, not a command.
const MAX_COMMAND_CHARS: usize = 2000;

const MARK: &str = "@@reachercm-history:";

/// The script, run by `sh` whatever the login shell (fish does not speak
/// POSIX sh), so it holds no single quotes. Each source starts with a
/// marker line. Atuin is looked for where its installer puts it too, as
/// a non-interactive exec does not read the shell's rc files.
pub fn script() -> String {
    let body = format!(
        r#"A=$(command -v atuin 2>/dev/null); for p in "$HOME/.atuin/bin/atuin" "$HOME/.cargo/bin/atuin" "$HOME/.local/bin/atuin"; do [ -z "$A" ] && [ -x "$p" ] && A="$p"; done; if [ -n "$A" ]; then echo "{MARK}atuin"; "$A" search --limit {n} --format "{{time}}	{{command}}" 2>/dev/null; fi; for f in .local/share/fish/fish_history .zsh_history .zhistory .bash_history; do if [ -r "$HOME/$f" ]; then echo "{MARK}$f"; tail -n {lines} "$HOME/$f"; fi; done; exit 0"#,
        n = PER_SOURCE,
        lines = PER_SOURCE * 3,
    );
    format!("sh -c '{body}'")
}

/// One command from the server, newest first.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct ServerCommand {
    pub text: String,
    /// atuin, fish, zsh or bash.
    pub source: &'static str,
}

/// The script's output as commands: each once (its newest use), newest
/// first, from the best source that had any. Secrets are left out.
pub fn parse(output: &str, scrubber: &Scrubber) -> Vec<ServerCommand> {
    let mut sections: Vec<(&'static str, Vec<String>)> = Vec::new();
    let mut current: Option<(&'static str, String)> = None;
    let mut text = String::new();
    for line in output.lines() {
        if let Some(name) = line.strip_prefix(MARK) {
            let prev = current.take().map(|(s, _)| (s, std::mem::take(&mut text)));
            add(prev, &mut sections);
            let source = match name.trim() {
                "atuin" => "atuin",
                n if n.contains("fish") => "fish",
                n if n.contains("zsh") || n.contains("zhistory") => "zsh",
                _ => "bash",
            };
            current = Some((source, String::new()));
        } else if current.is_some() {
            text.push_str(line);
            text.push('\n');
        }
    }
    let prev = current.take().map(|(s, _)| (s, text));
    add(prev, &mut sections);

    // Atuin has everything the shells wrote, and more; else the longest file
    // (the shell in use writes the most).
    let best = sections
        .iter()
        .position(|(s, _)| *s == "atuin")
        .or_else(|| (0..sections.len()).max_by_key(|&i| sections[i].1.len()));
    let Some(best) = best else { return Vec::new() };
    let (source, oldest_first) = &sections[best];

    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for cmd in oldest_first.iter().rev() {
        let cmd = cmd.trim();
        if cmd.is_empty() || cmd.chars().count() > MAX_COMMAND_CHARS || !seen.insert(cmd.to_string()) {
            continue;
        }
        if cmd.lines().any(|l| scrubber.scrub(l).1) {
            continue;
        }
        out.push(ServerCommand { text: cmd.to_string(), source });
        if out.len() >= MAX_COMMANDS {
            break;
        }
    }
    out
}

/// One source's text as its commands, oldest first, kept when it has any.
fn add(cur: Option<(&'static str, String)>, sections: &mut Vec<(&'static str, Vec<String>)>) {
    let Some((source, text)) = cur else { return };
    let commands = match source {
        "atuin" => atuin(&text),
        "fish" => fish(&text),
        "zsh" => zsh(&text),
        _ => bash(&text),
    };
    if !commands.is_empty() {
        sections.push((source, commands));
    }
}

/// `{time}\t{command}` lines, in whatever order Atuin gave them; a line
/// without a time continues the command above (a multi-line command).
fn atuin(text: &str) -> Vec<String> {
    let mut entries: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        match line.split_once('\t') {
            Some((time, cmd)) if looks_like_time(time) => entries.push((time.to_string(), cmd.to_string())),
            _ => {
                if let Some(last) = entries.last_mut() {
                    last.1.push('\n');
                    last.1.push_str(line);
                }
            }
        }
    }
    // "2026-12-03 13:08:57" sorts as text; stable, so equal times keep order.
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    entries.into_iter().map(|(_, c)| c).collect()
}

fn looks_like_time(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 10 && b[..4].iter().all(u8::is_ascii_digit) && b[4] == b'-' && b[7] == b'-'
}

/// fish_history is YAML-like: `- cmd: <text>` with `\n` and `\\` escaped.
fn fish(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| l.strip_prefix("- cmd: "))
        .map(|c| {
            let mut out = String::with_capacity(c.len());
            let mut chars = c.chars();
            while let Some(ch) = chars.next() {
                if ch == '\\' {
                    match chars.next() {
                        Some('n') => out.push('\n'),
                        Some('\\') => out.push('\\'),
                        Some(o) => {
                            out.push('\\');
                            out.push(o);
                        }
                        None => out.push('\\'),
                    }
                } else {
                    out.push(ch);
                }
            }
            out
        })
        .collect()
}

/// zsh: plain lines, or `: <time>:<duration>;<command>` with
/// EXTENDED_HISTORY. A line ending in a backslash continues.
fn zsh(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut open = false;
    for line in text.lines() {
        if open {
            if let Some(last) = out.last_mut() {
                last.push('\n');
                last.push_str(line.strip_suffix('\\').unwrap_or(line));
            }
        } else {
            let cmd = match line.strip_prefix(": ").and_then(|r| r.split_once(';')) {
                Some((meta, cmd)) if meta.split(':').all(|p| p.chars().all(|c| c.is_ascii_digit())) => cmd,
                _ => line,
            };
            out.push(cmd.strip_suffix('\\').unwrap_or(cmd).to_string());
        }
        open = line.ends_with('\\');
    }
    out
}

/// bash: one command a line; `#<seconds>` lines are HISTTIMEFORMAT times.
fn bash(text: &str) -> Vec<String> {
    text.lines()
        .filter(|l| !(l.starts_with('#') && l.len() > 1 && l[1..].chars().all(|c| c.is_ascii_digit())))
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
#[path = "server_tests.rs"]
mod tests;
