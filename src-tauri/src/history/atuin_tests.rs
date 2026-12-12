use super::*;
use std::collections::HashMap;

fn tempdir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("reach-atuin-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn scrubber() -> Scrubber {
    Scrubber::new(Vec::new(), &[]).0
}

/// A file shaped like Atuin's, with `deleted_at` or without (Atuin < 14).
async fn atuin_db(path: &Path, deleted_at: bool) {
    let db = libsql::Builder::new_local(path).build().await.unwrap();
    let c = db.connect().unwrap();
    let extra = if deleted_at { ", deleted_at integer" } else { "" };
    c.execute(
        &format!("create table history (id text primary key, timestamp integer not null, duration integer not null, exit integer not null, command text not null, cwd text not null, session text not null, hostname text not null{extra}, unique(timestamp, cwd, command))"),
        (),
    )
    .await
    .unwrap();
    let rows: &[(&str, i64, i64, i64, &str, &str, &str)] = &[
        ("a", 1_000_000_000, 5_000_000, 0, "ls -la", "/home/alice", "s1"),
        ("b", 2_000_000_000, 7_000_000, 1, "kubectl get pods", "/srv", "s1"),
        ("c", 3_000_000_000, 1_000_000, 0, "ls -la", "/tmp", "s2"),
        ("d", 4_000_000_000, -1, -1, "vim notes_100%.md", "unknown", "s2"),
        ("e", 5_000_000_000, 1_000_000, 0, "export API_TOKEN=abcdefghijklmnop1234", "/srv", "s2"),
    ];
    for (id, ts, dur, exit, cmd, cwd, session) in rows {
        c.execute(
            "insert into history (id, timestamp, duration, exit, command, cwd, session, hostname) values (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            libsql::params![*id, *ts, *dur, *exit, *cmd, *cwd, *session, "laptop:alice"],
        )
        .await
        .unwrap();
    }
    if deleted_at {
        c.execute(
            "insert into history values ('z', 6000000000, 1, 0, 'rm -rf gone', '/', 's2', 'laptop:alice', 6000000001)",
            (),
        )
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn reads_newest_first_and_skips_deleted() {
    let dir = tempdir("t1");
    let path = dir.join("history.db");
    atuin_db(&path, true).await;
    let hits = search_file(&path, &Query::default(), &scrubber(), false).await.unwrap();
    let ids: Vec<_> = hits.iter().map(|h| h.id.as_str()).collect();
    assert_eq!(ids, ["e", "d", "c", "b", "a"]);
    assert_eq!(hits[3].at, 2000);
    assert_eq!(hits[3].exit, Some(1));
    assert_eq!(hits[3].duration_ms, Some(7));
    assert_eq!(hits[3].host, "laptop");
    assert_eq!(hits[3].user, "alice");
    // Still running or never ended: no exit, no folder when unknown.
    assert_eq!(hits[1].exit, None);
    assert_eq!(hits[1].cwd, None);
    // A token is masked in the panel.
    assert!(hits[0].redacted);
    assert!(!hits[0].text.contains("abcdefghijklmnop1234"));
}

#[tokio::test]
async fn words_session_unique_and_secrets_for_the_picker() {
    let dir = tempdir("t2");
    let path = dir.join("history.db");
    atuin_db(&path, true).await;
    let s = scrubber();

    let q = Query { text: "LS  -la".into(), ..Default::default() };
    let hits = search_file(&path, &q, &s, false).await.unwrap();
    assert_eq!(hits.iter().map(|h| h.id.as_str()).collect::<Vec<_>>(), ["c", "a"]);

    // % and _ are literal.
    let q = Query { text: "100%".into(), ..Default::default() };
    assert_eq!(search_file(&path, &q, &s, false).await.unwrap().len(), 1);
    let q = Query { text: "l_s".into(), ..Default::default() };
    assert!(search_file(&path, &q, &s, false).await.unwrap().is_empty());

    // One shell, oldest first.
    let q = Query { session: Some("s1".into()), ..Default::default() };
    let ids: Vec<_> = search_file(&path, &q, &s, false).await.unwrap().into_iter().map(|h| h.id).collect();
    assert_eq!(ids, ["a", "b"]);

    // The picker: each command once at its newest use, secrets left out.
    let q = Query { unique: true, ..Default::default() };
    let hits = search_file(&path, &q, &s, true).await.unwrap();
    let texts: Vec<_> = hits.iter().map(|h| h.text.as_str()).collect();
    assert_eq!(texts, ["vim notes_100%.md", "ls -la", "kubectl get pods"]);
    assert_eq!(hits[1].cwd.as_deref(), Some("/tmp"));

    let q = Query { limit: Some(2), ..Default::default() };
    assert_eq!(search_file(&path, &q, &s, false).await.unwrap().len(), 2);
}

/// Atuin keeps its file in WAL mode: readable while Atuin has it open, and
/// after it closed it (no -shm file left).
#[tokio::test]
async fn reads_a_wal_file_open_or_closed() {
    let dir = tempdir("t6");
    let path = dir.join("history.db");
    atuin_db(&path, true).await;
    let db = libsql::Builder::new_local(&path).build().await.unwrap();
    let writer = db.connect().unwrap();
    let mut r = writer.query("PRAGMA journal_mode=WAL", ()).await.unwrap();
    assert_eq!(r.next().await.unwrap().unwrap().get::<String>(0).unwrap(), "wal");
    drop(r);
    writer.execute("insert into history values ('w', 7000000000, 1, 0, 'fresh', '/', 's3', 'laptop:alice', null)", ()).await.unwrap();
    let hits = search_file(&path, &Query::default(), &scrubber(), false).await.unwrap();
    assert_eq!(hits[0].text, "fresh");
    drop(writer);
    drop(db);
    let _ = std::fs::remove_file(dir.join("history.db-shm"));
    let hits = search_file(&path, &Query::default(), &scrubber(), false).await.unwrap();
    assert_eq!(hits[0].text, "fresh");
}

#[tokio::test]
async fn old_atuin_without_deleted_at() {
    let dir = tempdir("t3");
    let path = dir.join("history.db");
    atuin_db(&path, false).await;
    assert_eq!(search_file(&path, &Query::default(), &scrubber(), false).await.unwrap().len(), 5);
}

#[tokio::test]
async fn not_an_atuin_file() {
    let dir = tempdir("t4");
    let path = dir.join("other.db");
    let db = libsql::Builder::new_local(&path).build().await.unwrap();
    db.connect().unwrap().execute("create table x (y)", ()).await.unwrap();
    assert!(search_file(&path, &Query::default(), &scrubber(), false).await.is_err());
}

fn find(vars: &[(&str, &str)], files: &[&str], home: &str) -> Option<PathBuf> {
    let vars: HashMap<String, String> = vars.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let files: Vec<PathBuf> = files.iter().map(PathBuf::from).collect();
    find_db(&|k| vars.get(k).cloned(), Some(Path::new(home)), &|p| files.iter().any(|f| f == p))
}

#[test]
fn finds_the_file_where_atuin_does() {
    let h = "/home/alice";
    // Newer Atuin's default, then the older one.
    assert_eq!(find(&[], &["/home/alice/.atuin/data/history.db"], h), Some("/home/alice/.atuin/data/history.db".into()));
    assert_eq!(
        find(&[], &["/home/alice/.local/share/atuin/history.db"], h),
        Some("/home/alice/.local/share/atuin/history.db".into())
    );
    assert_eq!(find(&[("XDG_DATA_HOME", "/data")], &["/data/atuin/history.db"], h), Some("/data/atuin/history.db".into()));
    assert_eq!(find(&[], &[], h), None);
    // The environment wins.
    assert_eq!(find(&[("ATUIN_DB_PATH", "~/h.db")], &[], h), Some("/home/alice/h.db".into()));
    assert_eq!(find(&[("ATUIN_HOME", "/opt/a")], &["/opt/a/data/history.db"], h), Some("/opt/a/data/history.db".into()));
}

#[test]
fn reads_db_path_and_data_dir_from_config() {
    let dir = tempdir("t5");
    let home = dir.to_string_lossy().into_owned();
    let cfg_dir = dir.join(".config").join("atuin");
    std::fs::create_dir_all(&cfg_dir).unwrap();
    let cfg = cfg_dir.join("config.toml");
    let cfg_s = cfg.to_string_lossy().into_owned();

    std::fs::write(&cfg, "db_path = \"~/custom/history.db\"\n").unwrap();
    assert_eq!(find(&[], &[&cfg_s], &home), Some(dir.join("custom").join("history.db")));

    std::fs::write(&cfg, "# a comment\ndata_dir = \"$HOME/atuin-data\"\n").unwrap();
    assert_eq!(find(&[], &[&cfg_s], &home), Some(dir.join("atuin-data").join("history.db")));

    // A config without either falls through to the defaults.
    std::fs::write(&cfg, "search_mode = \"fuzzy\"\n").unwrap();
    assert_eq!(find(&[], &[&cfg_s], &home), None);
}
