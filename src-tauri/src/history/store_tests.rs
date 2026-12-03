use super::*;
#[cfg(desktop)]
use crate::history::capture::Event;

#[cfg(desktop)]
fn tempdir(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("reach-history-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[cfg(desktop)]
async fn open(dir: &std::path::Path) -> Store {
    Store::open(&dir.join("h.db"), [9u8; 32]).await.unwrap()
}

#[cfg(desktop)]
fn meta(host: &str) -> RunMeta {
    RunMeta { session_id: Some("s1".into()), name: "web".into(), protocol: "ssh".into(), host: host.into(), user: "radek".into() }
}

#[cfg(desktop)]
fn cmd(at: i64, text: &str) -> Event {
    Event::Command { at, text: text.into(), cwd: None, redacted: false }
}

// The file needs page encryption, built for the desktop only.
#[cfg(desktop)]
#[tokio::test]
async fn search_commands_and_output_then_forget() {
    let dir = tempdir("t1");
    let s = open(dir.as_path()).await;
    let run = s.new_run(&meta("web1"), "dev", 1).await.unwrap();
    s.add(&run, &cmd(10, "systemctl restart nginx")).await.unwrap();
    s.add(&run, &Event::Exit { code: 0 }).await.unwrap();
    s.add(&run, &Event::Output { first: 11, last: 12, text: "line one\nJob for nginx.service failed\nline three".into(), redacted: false }).await.unwrap();
    s.add(&run, &cmd(20, "ls")).await.unwrap();

    let hits = s.search(&Query { text: "nginx".into(), ..Default::default() }).await.unwrap();
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].kind, "output");
    assert!(hits[0].text.contains("Job for nginx.service failed"));
    assert_eq!(hits[1].text, "systemctl restart nginx");
    assert_eq!(hits[1].exit, Some(0));

    // Short text: commands and output, by a scan.
    let hits = s.search(&Query { text: "ls".into(), ..Default::default() }).await.unwrap();
    assert_eq!(hits.iter().map(|h| h.kind.as_str()).collect::<Vec<_>>(), vec!["command"]);
    let hits = s.search(&Query { text: "Jo".into(), ..Default::default() }).await.unwrap();
    assert_eq!(hits.len(), 1);
    assert!(hits[0].text.starts_with("Job for"));
    // Empty text: the newest of a session, output included.
    let all = s.search(&Query { session_id: Some("s1".into()), ..Default::default() }).await.unwrap();
    assert_eq!(all.iter().map(|h| h.kind.as_str()).collect::<Vec<_>>(), vec!["command", "output", "command"]);
    assert!(all[1].text.starts_with("line one\nJob for"));
    let hits = s.search(&Query { session_id: Some("s1".into()), kind: Kind::Commands, ..Default::default() }).await.unwrap();
    assert_eq!(hits.iter().map(|h| h.text.as_str()).collect::<Vec<_>>(), vec!["ls", "systemctl restart nginx"]);
    // Quotes in the query are text, not FTS syntax.
    assert!(s.search(&Query { text: "\"nginx OR".into(), ..Default::default() }).await.is_ok());

    let t = s.transcript(&run.sync_id).await.unwrap();
    assert_eq!(t.iter().map(|h| h.kind.as_str()).collect::<Vec<_>>(), vec!["command", "output", "command"]);

    let id = hits[1].id.clone();
    s.forget(&Forget::Command { id }).await.unwrap();
    let hits = s.search(&Query { text: "restart".into(), ..Default::default() }).await.unwrap();
    assert!(hits.is_empty());
    s.forget(&Forget::Host { host: "web1".into() }).await.unwrap();
    assert_eq!(s.stats().await.unwrap().runs, 0);
    assert!(s.search(&Query { text: "nginx".into(), ..Default::default() }).await.unwrap().is_empty());
}

// The file needs page encryption, built for the desktop only.
#[cfg(desktop)]
#[tokio::test]
async fn file_is_encrypted_and_needs_its_key() {
    let dir = tempdir("t2");
    {
        let s = open(dir.as_path()).await;
        let run = s.new_run(&meta("h"), "dev", 1).await.unwrap();
        s.add(&run, &cmd(1, "echo plaintext-marker")).await.unwrap();
    }
    for f in std::fs::read_dir(dir.as_path()).unwrap() {
        let bytes = std::fs::read(f.unwrap().path()).unwrap();
        assert!(!bytes.windows(16).any(|w| w == b"plaintext-marker"));
    }
    assert!(Store::open(&dir.as_path().join("h.db"), [1u8; 32]).await.is_err());
    let s = open(dir.as_path()).await;
    assert_eq!(s.search(&Query { text: "marker".into(), ..Default::default() }).await.unwrap().len(), 1);
}

// The file needs page encryption, built for the desktop only.
#[cfg(desktop)]
#[tokio::test]
async fn prune_drops_old_rows() {
    let dir = tempdir("t3");
    let s = open(dir.as_path()).await;
    let day = 86_400_000;
    let run = s.new_run(&meta("h"), "dev", 0).await.unwrap();
    s.add(&run, &cmd(0, "old command")).await.unwrap();
    s.add(&run, &Event::Output { first: 0, last: 0, text: "old output".into(), redacted: false }).await.unwrap();
    s.add(&run, &cmd(200 * day, "new command")).await.unwrap();
    s.prune(200 * day, Retention { output_days: 90, command_days: 365, max_mb: 2048 }).await.unwrap();
    let st = s.stats().await.unwrap();
    assert_eq!((st.commands, st.outputs), (2, 0));
    s.prune(400 * day, Retention { output_days: 90, command_days: 365, max_mb: 2048 }).await.unwrap();
    assert_eq!(s.stats().await.unwrap().commands, 1);
}

#[cfg(desktop)]
#[tokio::test]
async fn history_sync_ids_survive_migration_and_reopen() {
    async fn ids(store: &Store, row: i64) -> Vec<String> {
        let mut ids = Vec::new();
        for table in ["runs", "commands", "output"] {
            let mut rows = store.conn
                .query(&format!("SELECT sync_id FROM {table} WHERE id = ?1"), [row])
                .await.unwrap();
            ids.push(rows.next().await.unwrap().unwrap().get(0).unwrap());
        }
        ids
    }

    let dir = tempdir("sync-identities");
    {
        let db = build(&dir.join("h.db"), [9u8; 32]).await.unwrap();
        let conn = db.connect().unwrap();
        conn.execute_batch(SCHEMA).await.unwrap();
        conn.execute_batch(
            "INSERT INTO runs (id, session_id, protocol, device, started) VALUES (1, 's1', 'ssh', 'laptop-a', 1);
             INSERT INTO commands (id, run, at, text) VALUES (1, 1, 2, 'echo ready');
             INSERT INTO commands_fts (rowid, text) VALUES (1, 'echo ready');",
        ).await.unwrap();
        conn.execute("INSERT INTO output (id, run, first, last, body) VALUES (1, 1, 3, 3, ?1)", [deflate("ready")])
            .await.unwrap();
        conn.execute("INSERT INTO output_fts (rowid, text) VALUES (1, 'ready')", ())
            .await.unwrap();
    }

    let store = open(&dir).await;
    let migrated = ids(&store, 1).await;
    let matches = store.search(&Query { text: "ready".into(), session_id: Some("s1".into()), ..Default::default() })
        .await.unwrap();
    assert_eq!(matches.len(), 2);
    assert!(matches.iter().all(|hit| hit.run == migrated[0] && hit.device == "laptop-a"));
    assert_eq!(store.transcript(&migrated[0]).await.unwrap().len(), 2);
    drop(store);

    let store = open(&dir).await;
    assert_eq!(ids(&store, 1).await, migrated);
    let run = store.new_run(&meta("example.com"), "laptop-a", 4).await.unwrap();
    store.add(&run, &cmd(5, "echo ready")).await.unwrap();
    store.add(&run, &Event::Output { first: 6, last: 6, text: "ready".into(), redacted: false })
        .await.unwrap();
    let new = ids(&store, 2).await;
    let unique: std::collections::HashSet<_> = migrated.iter().chain(&new).collect();
    assert_eq!(unique.len(), 6);
    assert!(unique.iter().all(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())));
}

#[test]
fn snippet_keeps_lines_around_match() {
    let body = "a\nb\nthe needle line\nc\nd";
    assert_eq!(snippet(body, "NEEDLE"), "the needle line");
    let long = format!("{}needle", "x".repeat(500));
    assert!(snippet(&long, "needle").ends_with("needle"));
}

// A local shell is kept under the computer it ran on, not "localhost".
#[cfg(desktop)]
#[tokio::test]
async fn local_runs_are_kept_under_the_device() {
    let dir = tempdir("t4");
    let s = open(dir.as_path()).await;
    let local = RunMeta { session_id: None, name: String::new(), protocol: "local".into(), host: "localhost".into(), user: String::new() };
    let run = s.new_run(&local, "laptop-a", 1).await.unwrap();
    s.add(&run, &cmd(2, "uptime")).await.unwrap();
    let wsl = RunMeta { protocol: "wsl".into(), host: "Ubuntu".into(), ..local.clone() };
    let run = s.new_run(&wsl, "laptop-a", 3).await.unwrap();
    s.add(&run, &cmd(4, "uname -a")).await.unwrap();
    let hits = s.search(&Query::default()).await.unwrap();
    assert_eq!(hits.iter().map(|h| (h.host.as_str(), h.device.as_str())).collect::<Vec<_>>(), vec![("Ubuntu", "laptop-a"), ("laptop-a", "laptop-a")]);
    assert_eq!(s.search(&Query { host: Some("laptop-a".into()), ..Default::default() }).await.unwrap().len(), 1);
}

#[cfg(desktop)]
#[tokio::test]
async fn history_merge_preserves_both_devices_and_replays_deletions() {
    use super::sync::RecordKind;

    let a = open(&tempdir("merge-a")).await;
    let b = open(&tempdir("merge-b")).await;
    let c = open(&tempdir("merge-c")).await;
    let run_a = a.new_run(&meta("example.com"), "laptop-a", 1).await.unwrap();
    let run_b = b.new_run(&meta("example.com"), "laptop-b", 1).await.unwrap();
    assert_eq!(run_a.id, run_b.id);
    a.add(&run_a, &cmd(2, "echo alpha")).await.unwrap();
    a.add(&run_a, &Event::Output { first: 3, last: 4, text: "alpha output".into(), redacted: true })
        .await.unwrap();
    b.add(&run_b, &cmd(4, "echo beta")).await.unwrap();

    let commands = a.history_entries(RecordKind::Command, None).await.unwrap();
    let output = a.history_entries(RecordKind::Output, None).await.unwrap();
    assert!(a.history_entries(RecordKind::Command, Some(&commands[0].sync_id)).await.unwrap().is_empty());
    for _ in 0..2 {
        b.merge_history(&output, &[]).await.unwrap();
        b.merge_history(&commands, &[]).await.unwrap();
    }

    a.add(&run_a, &Event::Exit { code: 1 }).await.unwrap();
    a.end_run(&run_a, 5).await.unwrap();
    let updated_commands = a.history_entries(RecordKind::Command, None).await.unwrap();
    b.merge_history(&updated_commands, &[]).await.unwrap();
    b.merge_history(&commands, &[]).await.unwrap();

    let results = b.search(&Query { session_id: Some("s1".into()), ..Default::default() }).await.unwrap();
    assert_eq!(results.len(), 3);
    assert_eq!(results[0].device, "laptop-b");
    assert_eq!(results[0].run, run_b.sync_id);
    assert_ne!(results[1].run, run_b.sync_id);
    assert_eq!(results[1].run, results[2].run);
    assert_eq!(results[2].exit, Some(1));
    assert_eq!(results[2].device, "laptop-a");
    assert!(results[1].redacted);

    let output_id = results[1].id.clone();
    b.forget(&Forget::Output { id: output_id }).await.unwrap();
    let deletions = b.history_deletions(RecordKind::Output, None).await.unwrap();
    assert_eq!(deletions.len(), 1);
    a.merge_history(&output, &deletions).await.unwrap();
    a.merge_history(&output, &[]).await.unwrap();
    assert!(a.search(&Query { text: "alpha output".into(), ..Default::default() }).await.unwrap().is_empty());

    a.forget(&Forget::Session { session_id: "s1".into() }).await.unwrap();
    let deletions = a.history_deletions(RecordKind::Run, None).await.unwrap();
    b.merge_history(&[], &deletions).await.unwrap();
    c.merge_history(&[], &deletions).await.unwrap();
    c.merge_history(&commands, &[]).await.unwrap();
    c.merge_history(&output, &[]).await.unwrap();
    assert_eq!(b.stats().await.unwrap().commands, 1);
    assert_eq!(c.stats().await.unwrap().runs, 0);
    assert_eq!(c.stats().await.unwrap().outputs, 0);
}

#[cfg(desktop)]
#[tokio::test]
async fn forgotten_live_run_cannot_append_to_a_reused_row_id() {
    let s = open(&tempdir("forgotten-live-run")).await;
    let old = s.new_run(&meta("old.example.com"), "laptop-a", 1).await.unwrap();
    s.add(&old, &cmd(1, "echo old")).await.unwrap();
    let old_hits = s.transcript(&old.sync_id).await.unwrap();
    s.forget(&Forget::Run { id: old.sync_id.clone() }).await.unwrap();
    let new = s.new_run(&meta("new.example.com"), "laptop-a", 2).await.unwrap();
    assert_eq!(old.id, new.id);
    s.add(&new, &cmd(3, "echo new")).await.unwrap();
    s.add(&old, &cmd(4, "echo stale")).await.unwrap();
    s.add(&old, &Event::Exit { code: 9 }).await.unwrap();
    s.end_run(&old, 5).await.unwrap();

    assert!(s.transcript(&old.sync_id).await.unwrap().is_empty());
    s.forget(&Forget::Command { id: old_hits[0].id.clone() }).await.unwrap();
    s.forget(&Forget::Run { id: old_hits[0].run.clone() }).await.unwrap();
    let hits = s.transcript(&new.sync_id).await.unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(old_hits[0].row_id, hits[0].row_id);
    assert_ne!(old_hits[0].id, hits[0].id);
    assert_eq!(hits[0].text, "echo new");
    assert_eq!(hits[0].exit, None);
    let mut rows = s.conn.query("SELECT ended FROM runs WHERE id = ?1", [new.id]).await.unwrap();
    assert_eq!(rows.next().await.unwrap().unwrap().get::<Option<i64>>(0).unwrap(), None);
}

#[cfg(desktop)]
#[tokio::test]
async fn invalid_history_page_rolls_back_deletions_and_search_changes() {
    use super::sync::{Deletion, RecordKind};

    let s = open(&tempdir("merge-rollback")).await;
    let run = s.new_run(&meta("example.com"), "laptop-a", 1).await.unwrap();
    s.add(&run, &cmd(2, "echo rollback")).await.unwrap();
    let mut entries = s.history_entries(RecordKind::Command, None).await.unwrap();
    let deletion = Deletion { kind: RecordKind::Command, sync_id: entries[0].sync_id.clone() };
    entries[0].sync_id = "invalid".into();
    assert!(s.merge_history(&entries, &[deletion]).await.is_err());
    assert!(s.history_deletions(RecordKind::Command, None).await.unwrap().is_empty());

    let hits = s.search(&Query { text: "rollback".into(), ..Default::default() }).await.unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].text, "echo rollback");
}

#[cfg(desktop)]
#[tokio::test]
async fn sealed_history_pages_and_cursors_survive_reopen() {
    use super::super::sync_cipher::{Change, Cipher};
    use super::sync::{HistoryCursor, RecordKind};

    const SCOPE: &str = "https://example.com/personal-vault";
    let key = [3; 32];
    let source = open(&tempdir("encrypted-page-source")).await;
    let destination_dir = tempdir("encrypted-page-destination");
    let destination = open(&destination_dir).await;
    let run = source.new_run(&meta("example.com"), "laptop-a", 1).await.unwrap();
    source.add(&run, &cmd(2, "echo synthetic-plaintext")).await.unwrap();
    let entries = source.history_entries(RecordKind::Command, None).await.unwrap();
    let wire = Cipher::new(&key, SCOPE).seal(&Change::Entry(Box::new(entries.into_iter().next().unwrap()))).unwrap();
    let json = serde_json::to_string(&wire).unwrap();
    assert!(json.contains("run_id") && json.contains("ciphertext"));
    assert!(!json.contains("example.com") && !json.contains("synthetic-plaintext") && !json.contains("laptop-a"));
    let wire = serde_json::from_str(&json).unwrap();
    let Change::Entry(entry) = Cipher::new(&key, SCOPE).open(&wire).unwrap() else {
        panic!("expected an entry");
    };

    let zero = HistoryCursor::default();
    let first = HistoryCursor { revision: 1, anchor: "a".repeat(32) };
    let second = HistoryCursor { revision: 2, anchor: "b".repeat(32) };
    assert_eq!(destination.history_cursor(SCOPE).await.unwrap(), zero);
    destination.merge_history_page(SCOPE, &zero, &first, &[*entry], &[]).await.unwrap();
    drop(destination);

    let destination = open(&destination_dir).await;
    assert_eq!(destination.history_cursor(SCOPE).await.unwrap(), first);
    assert_eq!(destination.history_cursor("another account").await.unwrap(), zero);
    assert!(destination.merge_history_page(SCOPE, &zero, &second, &[], &[]).await.is_err());
    let mut entries = destination.history_entries(RecordKind::Command, None).await.unwrap();
    entries[0].sync_id = "invalid".into();
    assert!(destination.merge_history_page(SCOPE, &first, &second, &entries, &[]).await.is_err());
    assert_eq!(destination.history_cursor(SCOPE).await.unwrap(), first);
    assert!(destination.reset_history_cursor(SCOPE, &second).await.is_err());
    destination.reset_history_cursor(SCOPE, &first).await.unwrap();
    assert_eq!(destination.history_cursor(SCOPE).await.unwrap(), zero);
    let hits = destination.search(&Query { text: "synthetic-plaintext".into(), ..Default::default() }).await.unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].device, "laptop-a");
}

#[cfg(desktop)]
#[tokio::test]
async fn outgoing_changes_clear_on_ack_and_skip_what_the_relay_sent() {
    use super::sync::{HistoryCursor, OutgoingChange, Sent};

    const SCOPE: &str = "https://example.com/personal-vault";
    let a = open(&tempdir("outbox-a")).await;
    let b = open(&tempdir("outbox-b")).await;
    let run = a.new_run(&meta("example.com"), "laptop-a", 1).await.unwrap();
    a.add(&run, &cmd(2, "echo one")).await.unwrap();
    a.add(&run, &Event::Output { first: 3, last: 4, text: "one".into(), redacted: false }).await.unwrap();

    // A new stream offers every command; output stays on this device.
    a.history_bootstrap(SCOPE).await.unwrap();
    let out = a.history_outgoing().await.unwrap();
    assert_eq!(out.len(), 1);
    let zero = HistoryCursor::default();
    let first = HistoryCursor { revision: 2, anchor: "a".repeat(32) };

    // The exit arrives while the batch is in flight: the command stays pending.
    a.add(&run, &Event::Exit { code: 0 }).await.unwrap();
    let sent: Vec<Sent> = out.iter().map(|o| o.sent()).collect();
    a.history_ack(SCOPE, &zero, &first, &sent).await.unwrap();
    assert_eq!(a.history_cursor(SCOPE).await.unwrap(), first);
    let again = a.history_outgoing().await.unwrap();
    assert_eq!(again.len(), 1);
    let OutgoingChange::Entry(entry) = &again[0].change else { panic!("expected the command") };
    assert!(serde_json::to_string(entry).unwrap().contains("\"exit\":0"));
    // A stale cursor is refused and changes nothing.
    assert!(a.history_ack(SCOPE, &zero, &first, &[again[0].sent()]).await.is_err());
    a.history_skip(&[again[0].sent()]).await.unwrap();
    assert!(a.history_outgoing().await.unwrap().is_empty());
    // Bootstrapping a known stream again changes nothing.
    a.history_bootstrap(SCOPE).await.unwrap();
    assert!(a.history_outgoing().await.unwrap().is_empty());

    // What arrives from the relay is not sent back, and neither is a copy
    // this side already had.
    let entries: Vec<_> = out.into_iter().filter_map(|o| match o.change {
        OutgoingChange::Entry(e) => Some(*e),
        OutgoingChange::Deletion(_) => None,
    }).collect();
    b.history_bootstrap(SCOPE).await.unwrap();
    b.merge_history_page(SCOPE, &zero, &first, &entries, &[]).await.unwrap();
    assert!(b.history_outgoing().await.unwrap().is_empty());

    // A local deletion is offered; a remote one is not.
    let hits = b.search(&Query { text: "echo one".into(), ..Default::default() }).await.unwrap();
    b.forget(&Forget::Command { id: hits[0].id.clone() }).await.unwrap();
    let out = b.history_outgoing().await.unwrap();
    assert_eq!(out.len(), 1);
    let OutgoingChange::Deletion(deletion) = &out[0].change else { panic!("expected a deletion") };
    let second = HistoryCursor { revision: 3, anchor: "b".repeat(32) };
    let deletion = super::sync::Deletion { kind: deletion.kind, sync_id: deletion.sync_id.clone() };
    a.merge_history_page(SCOPE, &first, &second, &[], &[deletion]).await.unwrap();
    assert!(a.history_outgoing().await.unwrap().is_empty());

    // A new account's stream gets this device's history again: here only
    // the deletion, as output is not synced.
    a.history_bootstrap("https://example.com/other-vault").await.unwrap();
    assert_eq!(a.history_outgoing().await.unwrap().len(), 1);
}
