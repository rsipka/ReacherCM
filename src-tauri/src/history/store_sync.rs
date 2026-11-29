//! Logical history records. Callers must seal these records before transport.

use libsql::Transaction;
use serde::{Deserialize, Serialize};

use super::{deflate, err, inflate, RunMeta, Store};

const BATCH_SIZE: i64 = 64;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(in crate::history) enum RecordKind {
    Run,
    Command,
    Output,
}

impl RecordKind {
    fn table(self) -> &'static str {
        match self {
            Self::Run => "runs",
            Self::Command => "commands",
            Self::Output => "output",
        }
    }

    pub(in crate::history) fn name(self) -> &'static str {
        match self {
            Self::Run => "run",
            Self::Command => "command",
            Self::Output => "output",
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::history) struct HistoryCursor {
    pub revision: i64,
    pub anchor: String,
}

impl HistoryCursor {
    pub(in crate::history) fn valid(&self) -> bool {
        match self.revision {
            0 => self.anchor.is_empty(),
            n if n > 0 => valid_sync_id(&self.anchor),
            _ => false,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::history) struct Deletion {
    pub kind: RecordKind,
    pub sync_id: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::history) struct Entry {
    pub sync_id: String,
    run: Run,
    content: Content,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Run {
    sync_id: String,
    meta: RunMeta,
    device: String,
    started: i64,
    ended: Option<i64>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Content {
    Command {
        at: i64,
        text: String,
        cwd: Option<String>,
        exit: Option<i64>,
        redacted: bool,
    },
    Output {
        first: i64,
        last: i64,
        text: String,
        redacted: bool,
    },
}

#[cfg(desktop)]
impl Entry {
    pub(in crate::history) fn routing(&self) -> (RecordKind, &str) {
        (self.content.kind(), &self.run.sync_id)
    }
}

impl Content {
    fn kind(&self) -> RecordKind {
        match self {
            Self::Command { .. } => RecordKind::Command,
            Self::Output { .. } => RecordKind::Output,
        }
    }
}

/// Record explicit user deletions with the same transaction that updates
/// the FTS indexes. Local retention pruning doesn't publish deletions.
pub(super) async fn forget_matching(
    tx: &Transaction,
    kind: RecordKind,
    filter: &str,
    value: libsql::Value,
) -> Result<(), String> {
    let table = kind.table();
    let rows = format!("SELECT id FROM {table} WHERE {filter}");
    tx.execute(
        &format!(
            "INSERT OR IGNORE INTO history_deletions (kind, sync_id)
                  SELECT '{}', sync_id FROM {table} WHERE {filter}",
            kind.name()
        ),
        [value.clone()],
    )
    .await
    .map_err(err)?;
    if kind == RecordKind::Run {
        for table in ["commands", "output"] {
            delete_entries(tx, table, &format!("run IN ({rows})"), &value).await?;
        }
        tx.execute(&format!("DELETE FROM runs WHERE {filter}"), [value])
            .await
            .map_err(err)?;
    } else {
        delete_entries(tx, table, filter, &value).await?;
    }
    Ok(())
}

async fn delete_entries(
    tx: &Transaction,
    table: &str,
    filter: &str,
    value: &libsql::Value,
) -> Result<(), String> {
    tx.execute(
        &format!("DELETE FROM {table}_fts WHERE rowid IN (SELECT id FROM {table} WHERE {filter})"),
        [value.clone()],
    )
    .await
    .map_err(err)?;
    tx.execute(
        &format!("DELETE FROM {table} WHERE {filter}"),
        [value.clone()],
    )
    .await
    .map_err(err)?;
    Ok(())
}

// Used by the history transport once it is wired up. Keep the bootstrap
// scan separate from the incremental change cursor the transport will use.
#[allow(dead_code)]
impl Store {
    /// Read a page of existing entries of a single kind. Use the last
    /// returned item's sync ID as the next cursor for this kind.
    pub(in crate::history) async fn history_entries(
        &self,
        kind: RecordKind,
        after: Option<&str>,
    ) -> Result<Vec<Entry>, String> {
        let fields = match kind {
            RecordKind::Command => "e.at, e.text, e.cwd, e.exit, e.redacted",
            RecordKind::Output => "e.first, e.last, e.body, e.redacted",
            RecordKind::Run => return Err(err("runs are sent with history entries")),
        };
        let mut rows = self
            .conn
            .query(
                &format!(
                    "SELECT e.sync_id, r.sync_id, r.session_id, r.name, r.protocol, r.host, r.user,
                             r.device, r.started, r.ended, {fields}
                      FROM {} e JOIN runs r ON r.id = e.run
                      WHERE e.sync_id > ?1 ORDER BY e.sync_id LIMIT ?2",
                    kind.table()
                ),
                libsql::params![after.unwrap_or(""), BATCH_SIZE],
            )
            .await
            .map_err(err)?;
        let mut entries = Vec::new();
        while let Some(row) = rows.next().await.map_err(err)? {
            let content = if kind == RecordKind::Command {
                Content::Command {
                    at: row.get(10).map_err(err)?,
                    text: row.get(11).map_err(err)?,
                    cwd: row.get(12).map_err(err)?,
                    exit: row.get(13).map_err(err)?,
                    redacted: row.get::<i64>(14).map_err(err)? != 0,
                }
            } else {
                Content::Output {
                    first: row.get(10).map_err(err)?,
                    last: row.get(11).map_err(err)?,
                    text: inflate(&row.get::<Vec<u8>>(12).map_err(err)?),
                    redacted: row.get::<i64>(13).map_err(err)? != 0,
                }
            };
            entries.push(Entry {
                sync_id: row.get(0).map_err(err)?,
                run: Run {
                    sync_id: row.get(1).map_err(err)?,
                    meta: RunMeta {
                        session_id: row.get(2).map_err(err)?,
                        name: row.get(3).map_err(err)?,
                        protocol: row.get(4).map_err(err)?,
                        host: row.get(5).map_err(err)?,
                        user: row.get(6).map_err(err)?,
                    },
                    device: row.get(7).map_err(err)?,
                    started: row.get(8).map_err(err)?,
                    ended: row.get(9).map_err(err)?,
                },
                content,
            });
        }
        Ok(entries)
    }

    pub(in crate::history) async fn history_deletions(
        &self,
        kind: RecordKind,
        after: Option<&str>,
    ) -> Result<Vec<Deletion>, String> {
        let mut rows = self.conn.query(
            "SELECT sync_id FROM history_deletions WHERE kind = ?1 AND sync_id > ?2 ORDER BY sync_id LIMIT ?3",
            libsql::params![kind.name(), after.unwrap_or(""), BATCH_SIZE],
        ).await.map_err(err)?;
        let mut deletions = Vec::new();
        while let Some(row) = rows.next().await.map_err(err)? {
            deletions.push(Deletion {
                kind,
                sync_id: row.get(0).map_err(err)?,
            });
        }
        Ok(deletions)
    }

    pub(in crate::history) async fn history_cursor(
        &self,
        namespace: &str,
    ) -> Result<HistoryCursor, String> {
        history_cursor(&self.conn, namespace).await
    }

    /// Merge a verified page and persist its cursor together. A batch that
    /// fails to merge will be downloaded again from the last committed cursor.
    pub(in crate::history) async fn merge_history_page(
        &self,
        namespace: &str,
        expected: &HistoryCursor,
        cursor: &HistoryCursor,
        entries: &[Entry],
        deletions: &[Deletion],
    ) -> Result<(), String> {
        if !expected.valid()
            || !cursor.valid()
            || cursor.revision < expected.revision
            || (cursor.revision == expected.revision
                && (cursor != expected || !entries.is_empty() || !deletions.is_empty()))
        {
            return Err(err("invalid terminal history page cursor"));
        }
        let tx = self
            .conn
            .transaction_with_behavior(libsql::TransactionBehavior::Immediate)
            .await
            .map_err(err)?;
        if history_cursor(&tx, namespace).await? != *expected {
            return Err(err("local terminal history cursor changed"));
        }
        merge_history(&tx, entries, deletions).await?;
        save_history_cursor(&tx, namespace, cursor).await?;
        tx.commit().await.map_err(err)
    }

    /// A relay that cannot verify the cursor requires a replay from zero.
    pub(in crate::history) async fn reset_history_cursor(
        &self,
        namespace: &str,
        expected: &HistoryCursor,
    ) -> Result<(), String> {
        let tx = self
            .conn
            .transaction_with_behavior(libsql::TransactionBehavior::Immediate)
            .await
            .map_err(err)?;
        if history_cursor(&tx, namespace).await? != *expected {
            return Err(err("local terminal history cursor changed"));
        }
        tx.execute(
            "DELETE FROM history_sync_cursors WHERE namespace = ?1",
            [namespace],
        )
        .await
        .map_err(err)?;
        tx.commit().await.map_err(err)
    }

    #[cfg(test)]
    pub(in crate::history) async fn merge_history(
        &self,
        entries: &[Entry],
        deletions: &[Deletion],
    ) -> Result<(), String> {
        let tx = self.conn.transaction().await.map_err(err)?;
        merge_history(&tx, entries, deletions).await?;
        tx.commit().await.map_err(err)
    }
}

async fn history_cursor(
    conn: &libsql::Connection,
    namespace: &str,
) -> Result<HistoryCursor, String> {
    let mut rows = conn
        .query(
            "SELECT cursor, anchor FROM history_sync_cursors WHERE namespace = ?1",
            [namespace],
        )
        .await
        .map_err(err)?;
    match rows.next().await.map_err(err)? {
        Some(row) => Ok(HistoryCursor {
            revision: row.get(0).map_err(err)?,
            anchor: row.get(1).map_err(err)?,
        }),
        None => Ok(HistoryCursor::default()),
    }
}

async fn save_history_cursor(
    tx: &Transaction,
    namespace: &str,
    cursor: &HistoryCursor,
) -> Result<(), String> {
    tx.execute(
        "INSERT INTO history_sync_cursors (namespace, cursor, anchor) VALUES (?1, ?2, ?3)
         ON CONFLICT(namespace) DO UPDATE SET cursor = excluded.cursor, anchor = excluded.anchor",
        libsql::params![namespace, cursor.revision, cursor.anchor.as_str()],
    )
    .await
    .map_err(err)?;
    Ok(())
}

/// A deletion wins over any arrival of the same record, including replay.
async fn merge_history(
    tx: &Transaction,
    entries: &[Entry],
    deletions: &[Deletion],
) -> Result<(), String> {
    if entries.len().saturating_add(deletions.len()) > BATCH_SIZE as usize {
        return Err(err("history sync page is too large"));
    }
    for deletion in deletions {
        validate_sync_id(&deletion.sync_id)?;
        // Keep the deletion even if its entry has never arrived here.
        tx.execute(
            "INSERT OR IGNORE INTO history_deletions (kind, sync_id) VALUES (?1, ?2)",
            libsql::params![deletion.kind.name(), deletion.sync_id.clone()],
        )
        .await
        .map_err(err)?;
        forget_matching(
            tx,
            deletion.kind,
            "sync_id = ?1",
            deletion.sync_id.clone().into(),
        )
        .await?;
    }
    for entry in entries {
        merge_entry(tx, entry).await?;
    }
    Ok(())
}

fn validate_sync_id(id: &str) -> Result<(), String> {
    if !valid_sync_id(id) {
        return Err(err("invalid history sync ID"));
    }
    Ok(())
}

fn valid_sync_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

async fn merge_entry(tx: &Transaction, entry: &Entry) -> Result<(), String> {
    validate_sync_id(&entry.sync_id)?;
    let run = &entry.run;
    validate_sync_id(&run.sync_id)?;
    let kind = entry.content.kind();
    if tx
        .query(
            "SELECT 1 FROM history_deletions WHERE (kind = 'run' AND sync_id = ?1)
         OR (kind = ?2 AND sync_id = ?3) LIMIT 1",
            libsql::params![run.sync_id.clone(), kind.name(), entry.sync_id.clone()],
        )
        .await
        .map_err(err)?
        .next()
        .await
        .map_err(err)?
        .is_some()
    {
        return Ok(());
    }
    let local_run: i64 = tx.query(
        "INSERT INTO runs (sync_id, session_id, name, protocol, host, user, device, started, ended)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(sync_id) DO UPDATE SET ended = COALESCE(runs.ended, excluded.ended)
         RETURNING id",
        libsql::params![run.sync_id.clone(), run.meta.session_id.clone(), run.meta.name.clone(),
            run.meta.protocol.clone(), run.meta.host.clone(), run.meta.user.clone(), run.device.clone(),
            run.started, run.ended],
    ).await.map_err(err)?.next().await.map_err(err)?
        .ok_or_else(|| err("could not merge a history run"))?.get(0).map_err(err)?;

    let (inserted, text) = match &entry.content {
        Content::Command {
            at,
            text,
            cwd,
            exit,
            redacted,
        } => {
            // A command may be sent before its exit status is recorded.
            tx.execute(
                "UPDATE commands SET exit = COALESCE(exit, ?1) WHERE sync_id = ?2",
                libsql::params![*exit, entry.sync_id.clone()],
            )
            .await
            .map_err(err)?;
            let inserted = tx
                .execute(
                    "INSERT INTO commands (sync_id, run, at, text, cwd, exit, redacted)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) ON CONFLICT(sync_id) DO NOTHING",
                    libsql::params![
                        entry.sync_id.clone(),
                        local_run,
                        *at,
                        text.clone(),
                        cwd.clone(),
                        *exit,
                        *redacted as i64
                    ],
                )
                .await
                .map_err(err)?;
            (inserted, text)
        }
        Content::Output {
            first,
            last,
            text,
            redacted,
        } => {
            let inserted = tx
                .execute(
                    "INSERT INTO output (sync_id, run, first, last, body, redacted)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT(sync_id) DO NOTHING",
                    libsql::params![
                        entry.sync_id.clone(),
                        local_run,
                        *first,
                        *last,
                        deflate(text),
                        *redacted as i64
                    ],
                )
                .await
                .map_err(err)?;
            (inserted, text)
        }
    };
    if inserted != 0 {
        tx.execute(
            &format!(
                "INSERT INTO {}_fts (rowid, text) VALUES (?1, ?2)",
                kind.table()
            ),
            libsql::params![tx.last_insert_rowid(), text.clone()],
        )
        .await
        .map_err(err)?;
    }
    Ok(())
}
