//! A Proxmox Backup Server's pages: the server and its datastores, the
//! backups in them (by namespace, group and snapshot), and what can be done
//! with them: garbage collection, verifying, protecting, pruning and
//! forgetting; and the scheduled jobs (garbage collection, prune, verify,
//! sync) with how their last run went.
//!
//! The API is PBS's own (`/admin/datastore`, `/status/datastore-usage`);
//! the node is always `localhost`, as the PBS web UI calls it.

use serde::Serialize;
use serde_json::{json, Value};

use super::client::{Product, ProxmoxError};
use super::model::{node_status, valid_upid, NodeStatus};
use super::ProxmoxConn;

/// How a PBS calls itself in node paths.
pub const PBS_NODE: &str = "localhost";

fn s(v: &Value, key: &str) -> Option<String> {
    match &v[key] {
        Value::String(x) if !x.trim().is_empty() => Some(x.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn u(v: &Value, key: &str) -> Option<u64> {
    match &v[key] {
        Value::Number(n) => n.as_f64().filter(|x| *x >= 0.0).map(|x| x as u64),
        Value::String(x) => x.trim().parse().ok(),
        _ => None,
    }
}

fn flag(v: &Value, key: &str) -> bool {
    match &v[key] {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_i64().unwrap_or(0) != 0,
        Value::String(x) => x == "1" || x.eq_ignore_ascii_case("true"),
        _ => false,
    }
}

/// A PBS id (datastore, backup id): a letter, digit or `_`, then those,
/// `.` and `-`.
fn safe_id(id: &str, max: usize) -> bool {
    let mut c = id.chars();
    c.next().is_some_and(|f| f.is_ascii_alphanumeric() || f == '_')
        && id.len() <= max
        && c.all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
}

pub fn valid_store(store: &str) -> bool {
    safe_id(store, 32)
}

pub fn valid_backup_type(kind: &str) -> bool {
    matches!(kind, "vm" | "ct" | "host")
}

pub fn valid_backup_id(id: &str) -> bool {
    safe_id(id, 128)
}

/// A namespace: none (the root), or up to 7 ids joined by `/`.
pub fn valid_ns(ns: &str) -> bool {
    ns.is_empty() || (ns.split('/').count() <= 7 && ns.split('/').all(|p| safe_id(p, 32)))
}

/// A datastore, with how full it is.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Datastore {
    pub store: String,
    pub comment: Option<String>,
    /// Maintenance mode, as PBS writes it (`read-only`, `offline`...).
    pub maintenance: Option<String>,
    pub total: Option<u64>,
    pub used: Option<u64>,
    pub avail: Option<u64>,
    /// When PBS expects it to be full, from its growth.
    pub full_at: Option<u64>,
    /// What the last garbage collection removed and left pending.
    pub gc_removed: Option<u64>,
    pub gc_pending: Option<u64>,
    /// Why its usage could not be read (an unmounted removable disk...).
    pub error: Option<String>,
}

/// `/admin/datastore` (names, comments, maintenance) joined with
/// `/status/datastore-usage` (sizes), sorted by name.
pub fn datastores(config: &Value, usage: &Value) -> Vec<Datastore> {
    let mut list: Vec<Datastore> = Vec::new();
    for c in config.as_array().into_iter().flatten() {
        let Some(store) = s(c, "store").or_else(|| s(c, "name")).filter(|n| valid_store(n)) else { continue };
        let maintenance = s(c, "maintenance-mode").or_else(|| s(c, "maintenance")).map(|m| {
            m.split(',').find_map(|p| p.strip_prefix("type=")).map(str::to_owned).unwrap_or(m)
        });
        list.push(Datastore { store, comment: s(c, "comment"), maintenance, ..Default::default() });
    }
    for e in usage.as_array().into_iter().flatten() {
        let Some(store) = s(e, "store").filter(|n| valid_store(n)) else { continue };
        let i = match list.iter().position(|d| d.store == store) {
            Some(i) => i,
            None => {
                list.push(Datastore { store, ..Default::default() });
                list.len() - 1
            }
        };
        let d = &mut list[i];
        d.total = u(e, "total");
        d.used = u(e, "used");
        d.avail = u(e, "avail");
        d.full_at = u(e, "estimated-full-date").filter(|t| *t > 0);
        d.gc_removed = u(&e["gc-status"], "removed-bytes");
        d.gc_pending = u(&e["gc-status"], "pending-bytes");
        d.error = s(e, "error");
    }
    list.sort_by(|a, b| a.store.cmp(&b.store));
    list
}

/// The server and its datastores.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PbsOverview {
    pub node: NodeStatus,
    pub datastores: Vec<Datastore>,
}

/// `/nodes/localhost/status`: as a PVE node's, but its root disk is `root`.
pub fn pbs_node(v: &Value) -> NodeStatus {
    let mut n = node_status("", true, None, v);
    if n.root_total.is_none() {
        n.root_used = u(&v["root"], "used");
        n.root_total = u(&v["root"], "total");
    }
    n.name = s(&v["info"], "hostname").unwrap_or_else(|| PBS_NODE.to_string());
    n
}

/// The namespaces of a datastore, the root (`""`) first.
pub fn namespaces(v: &Value) -> Vec<String> {
    let mut list: Vec<String> = v
        .as_array()
        .into_iter()
        .flatten()
        .map(|e| s(e, "ns").unwrap_or_default())
        .filter(|n| valid_ns(n))
        .collect();
    if !list.iter().any(String::is_empty) {
        list.push(String::new());
    }
    list.sort();
    list.dedup();
    list
}

/// A backup group: every backup of one VM, container or host.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BackupGroup {
    /// `vm`, `ct` or `host`.
    pub kind: String,
    pub id: String,
    pub last: Option<u64>,
    pub count: u64,
    pub owner: Option<String>,
    pub comment: Option<String>,
}

/// Groups by type, then by id (numbers as numbers).
pub fn groups(v: &Value) -> Vec<BackupGroup> {
    let mut list: Vec<BackupGroup> = v
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let kind = s(e, "backup-type").filter(|k| valid_backup_type(k))?;
            let id = s(e, "backup-id").filter(|i| valid_backup_id(i))?;
            Some(BackupGroup { kind, id, last: u(e, "last-backup"), count: u(e, "backup-count").unwrap_or(0), owner: s(e, "owner"), comment: s(e, "comment") })
        })
        .collect();
    let order = |k: &str| match k {
        "vm" => 0,
        "ct" => 1,
        _ => 2,
    };
    list.sort_by(|a, b| {
        order(&a.kind).cmp(&order(&b.kind)).then_with(|| match (a.id.parse::<u64>(), b.id.parse::<u64>()) {
            (Ok(x), Ok(y)) => x.cmp(&y),
            _ => a.id.cmp(&b.id),
        })
    });
    list
}

/// One backup.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BackupSnapshot {
    pub kind: String,
    pub id: String,
    pub time: u64,
    pub size: Option<u64>,
    pub protected: bool,
    /// The last verification: `ok` or `failed`; none: never verified.
    pub verified: Option<String>,
    pub encrypted: bool,
    pub comment: Option<String>,
    pub owner: Option<String>,
}

/// Snapshots newest first.
pub fn snapshots(v: &Value) -> Vec<BackupSnapshot> {
    let mut list: Vec<BackupSnapshot> = v
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let kind = s(e, "backup-type").filter(|k| valid_backup_type(k))?;
            let id = s(e, "backup-id").filter(|i| valid_backup_id(i))?;
            let time = u(e, "backup-time")?;
            let encrypted = e["files"].as_array().is_some_and(|f| f.iter().any(|x| x["crypt-mode"].as_str() == Some("encrypt")));
            Some(BackupSnapshot {
                kind,
                id,
                time,
                size: u(e, "size"),
                protected: flag(e, "protected"),
                verified: s(&e["verification"], "state"),
                encrypted,
                comment: s(e, "comment"),
                owner: s(e, "owner"),
            })
        })
        .collect();
    list.sort_by_key(|s| std::cmp::Reverse(s.time));
    list
}

/// How many backups a prune keeps, by PBS's `keep-*` options. A count not
/// given keeps nothing by that rule.
#[derive(Debug, Clone, Default, serde::Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct KeepOptions {
    pub last: Option<u64>,
    pub hourly: Option<u64>,
    pub daily: Option<u64>,
    pub weekly: Option<u64>,
    pub monthly: Option<u64>,
    pub yearly: Option<u64>,
}

impl KeepOptions {
    /// The `keep-*` fields PBS takes, only those given and above zero.
    pub fn to_json(&self) -> serde_json::Map<String, Value> {
        let mut m = serde_json::Map::new();
        for (key, n) in [("keep-last", self.last), ("keep-hourly", self.hourly), ("keep-daily", self.daily), ("keep-weekly", self.weekly), ("keep-monthly", self.monthly), ("keep-yearly", self.yearly)] {
            if let Some(n) = n.filter(|n| *n > 0) {
                m.insert(key.into(), json!(n));
            }
        }
        m
    }

    /// PBS keeps everything when no rule is given; such a prune is refused
    /// here rather than run for nothing (or misread as "remove all").
    pub fn keeps_something(&self) -> bool {
        !self.to_json().is_empty()
    }
}

/// One backup in a group's prune: kept or removed (or would be, in a preview).
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PruneItem {
    pub time: u64,
    pub keep: bool,
    pub protected: bool,
}

/// A group prune's answer, newest first.
pub fn prune_items(v: &Value) -> Vec<PruneItem> {
    let mut list: Vec<PruneItem> = v
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| Some(PruneItem { time: u(e, "backup-time")?, keep: flag(e, "keep"), protected: flag(e, "protected") }))
        .collect();
    list.sort_by_key(|i| std::cmp::Reverse(i.time));
    list
}

/// A scheduled job on the server, with how its last run went.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PbsJob {
    /// `gc`, `prune`, `verify` or `sync`.
    pub kind: String,
    /// The job's id; a garbage collection's is its datastore.
    pub id: String,
    pub store: String,
    pub ns: Option<String>,
    pub schedule: Option<String>,
    pub disabled: bool,
    pub next_run: Option<u64>,
    /// `OK`, a warning or the error, as PBS writes it; none: never ran.
    pub last_state: Option<String>,
    pub last_end: Option<u64>,
    pub last_upid: Option<String>,
    pub comment: Option<String>,
    /// What it does, in short: a prune's keep rules, a sync's other end.
    pub detail: Option<String>,
}

fn keep_summary(e: &Value) -> Option<String> {
    let parts: Vec<String> = ["last", "hourly", "daily", "weekly", "monthly", "yearly"]
        .iter()
        .filter_map(|k| u(e, &format!("keep-{k}")).filter(|n| *n > 0).map(|n| format!("{k} {n}")))
        .collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// One of `/admin/{gc,prune,verify,sync}`'s lists, sorted by datastore, then id.
pub fn jobs(kind: &str, v: &Value) -> Vec<PbsJob> {
    let mut list: Vec<PbsJob> = v
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let store = s(e, "store").filter(|n| valid_store(n))?;
            let id = if kind == "gc" { store.clone() } else { s(e, "id").filter(|i| valid_job_id(i))? };
            let detail = match kind {
                "prune" => keep_summary(e),
                "verify" => flag(e, "ignore-verified").then(|| "skip verified".to_string()),
                "sync" => {
                    let other = [s(e, "remote"), s(e, "remote-store")].into_iter().flatten().collect::<Vec<_>>().join(":");
                    let push = s(e, "sync-direction").as_deref() == Some("push");
                    (!other.is_empty()).then(|| if push { format!("→ {other}") } else { format!("← {other}") })
                }
                _ => None,
            };
            // A garbage collection's last run: its status's own task, else the job state's.
            let last_upid = s(e, "last-run-upid").or_else(|| s(e, "upid"));
            Some(PbsJob {
                kind: kind.to_string(),
                id,
                store,
                ns: s(e, "ns"),
                schedule: s(e, "schedule"),
                disabled: flag(e, "disable"),
                next_run: u(e, "next-run").filter(|t| *t > 0),
                last_state: s(e, "last-run-state"),
                last_end: u(e, "last-run-endtime").filter(|t| *t > 0),
                last_upid,
                comment: s(e, "comment"),
                detail,
            })
        })
        .collect();
    list.sort_by(|a, b| a.store.cmp(&b.store).then_with(|| a.id.cmp(&b.id)));
    list
}

/// A job id: as a datastore's name, up to 32 characters.
pub fn valid_job_id(id: &str) -> bool {
    safe_id(id, 32)
}

pub const JOB_KINDS: [&str; 4] = ["gc", "prune", "verify", "sync"];

/// The query naming one backup (and its namespace, when not the root).
fn snapshot_query(ns: &str, kind: &str, id: &str, time: u64) -> Vec<(&'static str, String)> {
    let mut q = vec![("backup-type", kind.to_string()), ("backup-id", id.to_string()), ("backup-time", time.to_string())];
    if !ns.is_empty() {
        q.push(("ns", ns.to_string()));
    }
    q
}

fn bad(what: &str) -> ProxmoxError {
    ProxmoxError::Other(format!("Not a valid {what}"))
}

fn check_backup(ns: &str, kind: &str, id: &str) -> Result<(), ProxmoxError> {
    if !valid_ns(ns) {
        return Err(bad("namespace"));
    }
    if !valid_backup_type(kind) || !valid_backup_id(id) {
        return Err(bad("backup group"));
    }
    Ok(())
}

impl ProxmoxConn {
    fn pbs_only(&self) -> Result<(), ProxmoxError> {
        match self.client.product {
            Product::Pbs => Ok(()),
            Product::Pve => Err(ProxmoxError::Other("This page is for Proxmox Backup Server".into())),
        }
    }

    fn remember_stores(&self, list: &[Datastore]) {
        if let Ok(mut k) = self.known.lock() {
            k.stores.extend(list.iter().map(|d| d.store.clone()));
        }
    }

    /// A datastore the window named: one this connection listed.
    async fn check_store(&self, store: &str) -> Result<String, ProxmoxError> {
        self.pbs_only()?;
        if !valid_store(store) {
            return Err(bad("datastore name"));
        }
        let known = |c: &Self| c.known.lock().map(|k| k.stores.contains(store)).unwrap_or(false);
        if !known(self) {
            self.pbs_datastores().await?;
            if !known(self) {
                return Err(ProxmoxError::Other(format!("No datastore {store} here; refresh the page")));
            }
        }
        Ok(format!("/api2/json/admin/datastore/{store}"))
    }

    async fn pbs_datastores(&self) -> Result<Vec<Datastore>, ProxmoxError> {
        let (config, usage) = tokio::join!(self.client.get("/api2/json/admin/datastore"), self.client.get("/api2/json/status/datastore-usage"));
        // A user may see the usage but not the configuration, or the other way round.
        let (config, usage) = match (config, usage) {
            (Err(e), Err(_)) => return Err(e),
            (c, u) => (c.unwrap_or(Value::Null), u.unwrap_or(Value::Null)),
        };
        let list = datastores(&config, &usage);
        self.remember_stores(&list);
        Ok(list)
    }

    pub async fn pbs_overview(&self) -> Result<PbsOverview, ProxmoxError> {
        self.pbs_only()?;
        let status = format!("/api2/json/nodes/{PBS_NODE}/status");
        let (node, stores) = tokio::join!(self.client.get(&status), self.pbs_datastores());
        Ok(PbsOverview { node: node.map(|v| pbs_node(&v)).unwrap_or_default(), datastores: stores? })
    }

    pub async fn pbs_namespaces(&self, store: &str) -> Result<Vec<String>, ProxmoxError> {
        let base = self.check_store(store).await?;
        match self.client.get(&format!("{base}/namespace")).await {
            Ok(v) => Ok(namespaces(&v)),
            // Older servers have no namespaces: just the root.
            Err(ProxmoxError::Status { code: 404 | 501, .. }) => Ok(vec![String::new()]),
            Err(e) => Err(e),
        }
    }

    pub async fn pbs_groups(&self, store: &str, ns: &str) -> Result<Vec<BackupGroup>, ProxmoxError> {
        let base = self.check_store(store).await?;
        if !valid_ns(ns) {
            return Err(bad("namespace"));
        }
        let q: Vec<(&str, String)> = if ns.is_empty() { vec![] } else { vec![("ns", ns.to_string())] };
        Ok(groups(&self.client.get_q(&format!("{base}/groups"), &q).await?))
    }

    pub async fn pbs_snapshots(&self, store: &str, ns: &str, kind: &str, id: &str) -> Result<Vec<BackupSnapshot>, ProxmoxError> {
        let base = self.check_store(store).await?;
        check_backup(ns, kind, id)?;
        let mut q = vec![("backup-type", kind.to_string()), ("backup-id", id.to_string())];
        if !ns.is_empty() {
            q.push(("ns", ns.to_string()));
        }
        Ok(snapshots(&self.client.get_q(&format!("{base}/snapshots"), &q).await?))
    }

    /// Start garbage collection on a datastore; its task.
    pub async fn pbs_gc(&self, store: &str) -> Result<String, ProxmoxError> {
        let base = self.check_store(store).await?;
        let v = self.client.post(&format!("{base}/gc"), &json!({})).await?;
        Ok(self.started(&v))
    }

    /// Verify a whole datastore, or one backup; its task.
    pub async fn pbs_verify(&self, store: &str, ns: &str, backup: Option<(&str, &str, u64)>) -> Result<String, ProxmoxError> {
        let base = self.check_store(store).await?;
        let mut body = json!({});
        if let Some((kind, id, time)) = backup {
            check_backup(ns, kind, id)?;
            body = json!({ "backup-type": kind, "backup-id": id, "backup-time": time });
        } else if !valid_ns(ns) {
            return Err(bad("namespace"));
        }
        if !ns.is_empty() {
            body["ns"] = json!(ns);
        }
        let v = self.client.post(&format!("{base}/verify"), &body).await?;
        Ok(self.started(&v))
    }

    /// Protect a backup from pruning and forgetting, or stop protecting it.
    pub async fn pbs_protect(&self, store: &str, ns: &str, kind: &str, id: &str, time: u64, protected: bool) -> Result<(), ProxmoxError> {
        let base = self.check_store(store).await?;
        check_backup(ns, kind, id)?;
        let mut body = json!({ "backup-type": kind, "backup-id": id, "backup-time": time, "protected": protected });
        if !ns.is_empty() {
            body["ns"] = json!(ns);
        }
        self.client.send_as(None, super::client::Method::PUT, &format!("{base}/protected"), &[], Some(&body)).await.map(|_| ())
    }

    /// Forget (delete) a backup.
    pub async fn pbs_forget(&self, store: &str, ns: &str, kind: &str, id: &str, time: u64) -> Result<(), ProxmoxError> {
        let base = self.check_store(store).await?;
        check_backup(ns, kind, id)?;
        let q = snapshot_query(ns, kind, id, time);
        self.client.send_as(None, super::client::Method::DELETE, &format!("{base}/snapshots"), &q, None).await.map(|_| ())
    }
    /// Preview (`dry_run`) or run a prune of one backup group; what it keeps
    /// and removes.
    #[allow(clippy::too_many_arguments)]
    pub async fn pbs_prune_group(&self, store: &str, ns: &str, kind: &str, id: &str, keep: &KeepOptions, dry_run: bool) -> Result<Vec<PruneItem>, ProxmoxError> {
        let base = self.check_store(store).await?;
        check_backup(ns, kind, id)?;
        if !keep.keeps_something() {
            return Err(ProxmoxError::Other("Say how many backups to keep".into()));
        }
        let mut body = Value::Object(keep.to_json());
        body["backup-type"] = json!(kind);
        body["backup-id"] = json!(id);
        body["dry-run"] = json!(dry_run);
        if !ns.is_empty() {
            body["ns"] = json!(ns);
        }
        Ok(prune_items(&self.client.post(&format!("{base}/prune"), &body).await?))
    }

    /// Prune a whole datastore (or a namespace and those under it); its task.
    pub async fn pbs_prune_store(&self, store: &str, ns: &str, keep: &KeepOptions) -> Result<String, ProxmoxError> {
        let base = self.check_store(store).await?;
        if !valid_ns(ns) {
            return Err(bad("namespace"));
        }
        if !keep.keeps_something() {
            return Err(ProxmoxError::Other("Say how many backups to keep".into()));
        }
        let mut body = Value::Object(keep.to_json());
        if !ns.is_empty() {
            body["ns"] = json!(ns);
        }
        let v = self.client.post(&format!("{base}/prune-datastore"), &body).await?;
        Ok(self.started(&v))
    }

    /// Every scheduled job this login may see: garbage collection, prune,
    /// verify and sync (both ways). A list the server lacks (older versions
    /// have no `/admin/gc`) or refuses is left out; all refused is an error.
    pub async fn pbs_jobs(&self) -> Result<Vec<PbsJob>, ProxmoxError> {
        self.pbs_only()?;
        let sync = async {
            match self.client.get_q("/api2/json/admin/sync", &[("sync-direction", "all".to_string())]).await {
                // Before push sync (PBS 3.3) the parameter is unknown.
                Err(ProxmoxError::Status { code: 400, .. }) => self.client.get("/api2/json/admin/sync").await,
                r => r,
            }
        };
        let (gc, prune, verify, sync) = tokio::join!(self.client.get("/api2/json/admin/gc"), self.client.get("/api2/json/admin/prune"), self.client.get("/api2/json/admin/verify"), sync);
        let mut list = Vec::new();
        let mut first_err = None;
        let mut any_ok = false;
        for (kind, r) in [("gc", gc), ("prune", prune), ("verify", verify), ("sync", sync)] {
            match r {
                Ok(v) => {
                    any_ok = true;
                    list.extend(jobs(kind, &v));
                }
                Err(e) => {
                    first_err.get_or_insert(e);
                }
            }
        }
        if !any_ok {
            if let Some(e) = first_err {
                return Err(e);
            }
        }
        // Their last runs' logs may be opened from the page.
        self.remember_tasks(list.iter().filter_map(|j| j.last_upid.as_deref()).filter(|u| valid_upid(u)));
        Ok(list)
    }

    /// Run a scheduled job now; its task.
    pub async fn pbs_run_job(&self, kind: &str, id: &str) -> Result<String, ProxmoxError> {
        self.pbs_only()?;
        if !JOB_KINDS.contains(&kind) || !valid_job_id(id) {
            return Err(bad("job"));
        }
        if kind == "gc" {
            return self.pbs_gc(id).await;
        }
        let v = self.client.post(&format!("/api2/json/admin/{kind}/{id}/run"), &json!({})).await?;
        Ok(self.started(&v))
    }
}


#[cfg(test)]
#[path = "pbs_tests.rs"]
mod tests;
