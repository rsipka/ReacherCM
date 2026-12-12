//! The Atuin history of this computer, for the History panel and the
//! command picker of local shell tabs.
//!
//! Atuin keeps every command its shell hooks see in a plain SQLite file
//! (`history.db`, table `history`: timestamp in ns, duration in ns, exit,
//! command, cwd, session, hostname as "host:user", deleted_at). The file is
//! opened read-only for each search and never written: deleting stays
//! Atuin's job (`atuin history delete`, or its search UI). Commands synced
//! from the user's other computers through Atuin are in the same file and
//! show with their own host.
//!
//! Nothing read here is stored by the app. Lines that look like a secret
//! (the recorder's masking rules) are masked in the panel and left out of
//! the picker, as for a server's history ([`crate::history::server`]).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::history::scrub::Scrubber;

/// The most rows one search returns.
pub const MAX_ROWS: u32 = 2000;
/// A longer line is a pasted file, not a command.
const MAX_COMMAND_CHARS: usize = 4000;

/// Where Atuin's file was found, for Settings.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub path: Option<String>,
    /// Commands in it, deleted ones not counted.
    pub commands: Option<i64>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Query {
    /// Words that must all be in the command, in any case.
    #[serde(default)]
    pub text: String,
    /// One Atuin session (a shell), oldest first: the panel's "Show run".
    #[serde(default)]
    pub session: Option<String>,
    /// Each command once, where it was last run (the picker).
    #[serde(default)]
    pub unique: bool,
    #[serde(default)]
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hit {
    pub id: String,
    /// Milliseconds since 1970.
    pub at: i64,
    pub duration_ms: Option<i64>,
    pub text: String,
    pub cwd: Option<String>,
    /// None when Atuin did not see it end.
    pub exit: Option<i64>,
    pub session: String,
    pub host: String,
    pub user: String,
    /// A part looked like a secret and is masked.
    pub redacted: bool,
}

/// Where the environment and the home folder say Atuin keeps its file.
pub fn db_path() -> Option<PathBuf> {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
    find_db(&env, dirs::home_dir().as_deref(), &|p: &Path| p.is_file())
}

/// [`db_path`] with its inputs given, for tests: Atuin's own order.
/// `ATUIN_DB_PATH`, then `db_path` or `data_dir` in config.toml (in
/// `$ATUIN_CONFIG_DIR`, `$ATUIN_HOME`, `~/.atuin`, `$XDG_CONFIG_HOME/atuin`
/// or `~/.config/atuin`), then the data folders newer (`~/.atuin/data`)
/// and older (`~/.local/share/atuin`) versions use by default.
pub fn find_db(
    env: &dyn Fn(&str) -> Option<String>,
    home: Option<&Path>,
    exists: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let expand = |v: &str| expand_home(v, home);
    if let Some(p) = env("ATUIN_DB_PATH") {
        return Some(expand(&p));
    }
    let atuin_home = env("ATUIN_HOME").map(|h| expand(&h));
    let default_home = home.map(|h| h.join(".atuin"));
    let xdg_config = env("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| home.map(|h| h.join(".config")));
    let configs = [
        env("ATUIN_CONFIG_DIR").map(|d| expand(&d)),
        atuin_home.clone(),
        default_home.clone(),
        xdg_config.map(|d| d.join("atuin")),
        home.map(|h| h.join(".config").join("atuin")),
    ];
    let config = configs.into_iter().flatten().map(|d| d.join("config.toml")).find(|p| exists(p));
    if let Some(cfg) = config.and_then(|p| std::fs::read_to_string(p).ok()) {
        if let Ok(value) = cfg.parse::<toml::Table>() {
            let get = |k: &str| value.get(k).and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty());
            if let Some(p) = get("db_path") {
                return Some(expand(p));
            }
            if let Some(d) = get("data_dir") {
                return Some(expand(d).join("history.db"));
            }
        }
    }
    if let Some(d) = env("ATUIN_DATA_DIR") {
        return Some(expand(&d).join("history.db"));
    }
    let xdg_data = env("XDG_DATA_HOME").map(PathBuf::from).or_else(|| home.map(|h| h.join(".local").join("share")));
    let data = [
        atuin_home.map(|h| h.join("data")),
        default_home.map(|h| h.join("data")),
        xdg_data.map(|d| d.join("atuin")),
        home.map(|h| h.join(".local").join("share").join("atuin")),
    ];
    data.into_iter().flatten().map(|d| d.join("history.db")).find(|p| exists(p))
}

/// `~/x`, `$HOME/x` and `${HOME}/x` as Atuin's config writes them.
fn expand_home(value: &str, home: Option<&Path>) -> PathBuf {
    let v = value.trim();
    if let Some(home) = home {
        for prefix in ["~", "$HOME", "${HOME}"] {
            if let Some(rest) = v.strip_prefix(prefix) {
                if rest.is_empty() {
                    return home.to_path_buf();
                }
                if rest.starts_with('/') || rest.starts_with('\\') {
                    return home.join(&rest[1..]);
                }
            }
        }
    }
    PathBuf::from(v)
}

async fn open(path: &Path) -> Result<libsql::Connection, String> {
    let db = libsql::Builder::new_local(path)
        .flags(libsql::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .build()
        .await
        .map_err(|e| e.to_string())?;
    let conn = db.connect().map_err(|e| e.to_string())?;
    // Atuin may be writing at the same moment.
    let _ = conn.query("PRAGMA busy_timeout = 2000", ()).await;
    Ok(conn)
}

/// Whether the history table has `deleted_at` (Atuin 14 and later).
async fn has_deleted_at(conn: &libsql::Connection) -> Result<bool, String> {
    let mut rows = conn.query("PRAGMA table_info(history)", ()).await.map_err(|e| e.to_string())?;
    let mut any = false;
    while let Some(r) = rows.next().await.map_err(|e| e.to_string())? {
        any = true;
        if r.get::<String>(1).map_err(|e| e.to_string())? == "deleted_at" {
            return Ok(true);
        }
    }
    if !any {
        return Err("no Atuin history table in this file".into());
    }
    Ok(false)
}

pub async fn status() -> Status {
    let Some(path) = db_path() else { return Status::default() };
    let shown = Some(path.to_string_lossy().into_owned());
    if !path.is_file() {
        return Status { path: shown, commands: None, error: Some("not found".into()) };
    }
    let count = async {
        let conn = open(&path).await?;
        let live = if has_deleted_at(&conn).await? { " WHERE deleted_at IS NULL" } else { "" };
        let mut rows = conn.query(&format!("SELECT COUNT(*) FROM history{live}"), ()).await.map_err(|e| e.to_string())?;
        let r = rows.next().await.map_err(|e| e.to_string())?.ok_or("no row")?;
        r.get::<i64>(0).map_err(|e| e.to_string())
    }
    .await;
    match count {
        Ok(n) => Status { path: shown, commands: Some(n), error: None },
        Err(e) => Status { path: shown, commands: None, error: Some(e) },
    }
}

/// The SQL and its arguments for a query.
pub fn sql(q: &Query, deleted_at: bool) -> (String, Vec<libsql::Value>) {
    let mut wh: Vec<String> = Vec::new();
    let mut args: Vec<libsql::Value> = Vec::new();
    if deleted_at {
        wh.push("deleted_at IS NULL".into());
    }
    for word in q.text.split_whitespace().take(8) {
        args.push(libsql::Value::Text(format!("%{}%", like_escape(word))));
        wh.push(format!("command LIKE ?{} ESCAPE '\\'", args.len()));
    }
    if let Some(s) = q.session.as_deref().filter(|s| !s.is_empty()) {
        args.push(libsql::Value::Text(s.to_string()));
        wh.push(format!("session = ?{}", args.len()));
    }
    let limit = q.limit.unwrap_or(500).clamp(1, MAX_ROWS);
    args.push(libsql::Value::Integer(limit as i64));
    let where_ = if wh.is_empty() { String::new() } else { format!(" WHERE {}", wh.join(" AND ")) };
    let lim = args.len();
    // SQLite takes the other columns of a MAX() group from its newest row.
    let s = if q.unique {
        format!("SELECT id, MAX(timestamp), duration, exit, command, cwd, session, hostname FROM history{where_} GROUP BY command ORDER BY 2 DESC LIMIT ?{lim}")
    } else if q.session.is_some() {
        format!("SELECT id, timestamp, duration, exit, command, cwd, session, hostname FROM history{where_} ORDER BY timestamp ASC LIMIT ?{lim}")
    } else {
        format!("SELECT id, timestamp, duration, exit, command, cwd, session, hostname FROM history{where_} ORDER BY timestamp DESC LIMIT ?{lim}")
    };
    (s, args)
}

fn like_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
}

/// Searches the file. Secrets are masked; with `drop_secrets` (the
/// picker) such commands are left out instead.
pub async fn search(q: &Query, scrubber: &Scrubber, drop_secrets: bool) -> Result<Vec<Hit>, String> {
    let path = db_path().filter(|p| p.is_file()).ok_or("no Atuin history on this computer")?;
    search_file(&path, q, scrubber, drop_secrets).await
}

/// [`search`] in a given file.
pub async fn search_file(path: &Path, q: &Query, scrubber: &Scrubber, drop_secrets: bool) -> Result<Vec<Hit>, String> {
    let conn = open(path).await?;
    let (s, args) = sql(q, has_deleted_at(&conn).await?);
    let mut rows = conn.query(&s, args).await.map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    while let Some(r) = rows.next().await.map_err(|e| e.to_string())? {
        let text: String = r.get(4).unwrap_or_default();
        let ns: i64 = r.get(1).unwrap_or(0);
        let duration: i64 = r.get(2).unwrap_or(-1);
        let exit: i64 = r.get(3).unwrap_or(-1);
        let cwd: String = r.get(5).unwrap_or_default();
        let hostname: String = r.get(7).unwrap_or_default();
        if let Some(hit) = hit(
            r.get(0).unwrap_or_default(),
            ns,
            duration,
            exit,
            text,
            cwd,
            r.get(6).unwrap_or_default(),
            &hostname,
            scrubber,
            drop_secrets,
        ) {
            out.push(hit);
        }
    }
    Ok(out)
}

/// One row as a hit: times from ns, Atuin's "unknown" values (-1, "unknown"
/// folder) as none, "host:user" split.
#[allow(clippy::too_many_arguments)]
pub fn hit(
    id: String,
    ns: i64,
    duration: i64,
    exit: i64,
    text: String,
    cwd: String,
    session: String,
    hostname: &str,
    scrubber: &Scrubber,
    drop_secrets: bool,
) -> Option<Hit> {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.chars().count() > MAX_COMMAND_CHARS {
        return None;
    }
    let mut redacted = false;
    let masked: Vec<String> = text
        .lines()
        .map(|l| {
            let (m, hit) = scrubber.scrub(l);
            redacted |= hit;
            m
        })
        .collect();
    if redacted && drop_secrets {
        return None;
    }
    let (host, user) = match hostname.rsplit_once(':') {
        Some((h, u)) => (h.to_string(), u.to_string()),
        None => (hostname.to_string(), String::new()),
    };
    Some(Hit {
        id,
        at: ns / 1_000_000,
        duration_ms: (duration >= 0).then_some(duration / 1_000_000),
        text: if redacted { masked.join("\n") } else { text },
        cwd: (!cwd.is_empty() && cwd != "unknown").then_some(cwd),
        // Atuin writes -1 until the command ends, and keeps it when it never
        // heard the end (a closed shell).
        exit: (duration >= 0).then_some(exit),
        session,
        host,
        user,
        redacted,
    })
}

#[cfg(test)]
#[path = "atuin_tests.rs"]
mod tests;
