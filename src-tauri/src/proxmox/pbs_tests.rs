use super::*;

#[test]
fn names_are_checked() {
    assert!(valid_store("store1") && valid_store("_b.k-2") && !valid_store("") && !valid_store("a/b") && !valid_store("../x"));
    assert!(valid_backup_type("vm") && valid_backup_type("host") && !valid_backup_type("disk"));
    assert!(valid_backup_id("100") && valid_backup_id("web.example") && !valid_backup_id("a b") && !valid_backup_id(".x"));
    assert!(valid_ns("") && valid_ns("lab/old") && !valid_ns("lab/") && !valid_ns("/lab") && !valid_ns("a/../b"));
    assert!(!valid_ns("a/b/c/d/e/f/g/h"));
}

#[test]
fn namespaces_always_have_the_root() {
    assert_eq!(namespaces(&json!([{"ns": "b"}, {"ns": "a"}])), vec!["", "a", "b"]);
    assert_eq!(namespaces(&json!([{"ns": "ok"}, {"ns": "../bad"}])), vec!["", "ok"]);
}

#[test]
fn groups_sort_by_type_then_number() {
    let g = groups(&json!([
        {"backup-type": "host", "backup-id": "laptop"},
        {"backup-type": "vm", "backup-id": "1000"},
        {"backup-type": "ct", "backup-id": "101"},
        {"backup-type": "vm", "backup-id": "200"}
    ]));
    let ids: Vec<_> = g.iter().map(|x| format!("{}/{}", x.kind, x.id)).collect();
    assert_eq!(ids, vec!["vm/200", "vm/1000", "ct/101", "host/laptop"]);
}

#[test]
fn a_datastore_only_in_the_usage_is_still_shown() {
    let d = datastores(&Value::Null, &json!([{"store": "b", "total": 10}, {"store": "a", "total": 5, "estimated-full-date": -1}]));
    assert_eq!(d.iter().map(|x| x.store.as_str()).collect::<Vec<_>>(), vec!["a", "b"]);
    assert_eq!(d[0].full_at, None);
}

#[test]
fn a_pbs_node_reads_its_root_disk() {
    let n = pbs_node(&json!({"root": {"used": 1, "total": 2}, "info": {"hostname": "backup1"}}));
    assert_eq!((n.root_used, n.root_total, n.name.as_str()), (Some(1), Some(2), "backup1"));
}

#[test]
fn keep_options_send_only_counts_given() {
    let k = KeepOptions { last: Some(3), daily: Some(0), weekly: Some(4), ..Default::default() };
    assert_eq!(Value::Object(k.to_json()), json!({"keep-last": 3, "keep-weekly": 4}));
    assert!(k.keeps_something());
    assert!(!KeepOptions { daily: Some(0), ..Default::default() }.keeps_something());
}

#[test]
fn prune_items_newest_first() {
    let p = prune_items(&json!([
        {"backup-type": "vm", "backup-id": "100", "backup-time": 10, "keep": false, "protected": false},
        {"backup-type": "vm", "backup-id": "100", "backup-time": 30, "keep": true, "protected": false},
        {"backup-type": "vm", "backup-id": "100", "backup-time": 20, "keep": true, "protected": true}
    ]));
    assert_eq!(p.iter().map(|i| (i.time, i.keep, i.protected)).collect::<Vec<_>>(), vec![(30, true, false), (20, true, true), (10, false, false)]);
}

#[test]
fn jobs_read_each_kind() {
    let gc = jobs("gc", &json!([{"store": "b", "schedule": "daily", "next-run": 200, "last-run-state": "OK", "last-run-endtime": 100, "upid": "UPID:x", "removed-bytes": 1}]));
    assert_eq!((gc[0].id.as_str(), gc[0].store.as_str(), gc[0].last_upid.as_deref()), ("b", "b", Some("UPID:x")));
    let prune = jobs("prune", &json!([{"id": "p1", "store": "a", "schedule": "daily", "keep-last": 3, "keep-daily": 7, "disable": true}, {"id": "../x", "store": "a"}]));
    assert_eq!(prune.len(), 1, "a job with a bad id is left out");
    assert_eq!((prune[0].detail.as_deref(), prune[0].disabled, prune[0].next_run), (Some("last 3, daily 7"), true, None));
    let sync = jobs("sync", &json!([
        {"id": "s2", "store": "a", "remote": "offsite", "remote-store": "copy", "sync-direction": "push"},
        {"id": "s1", "store": "a", "remote": "main", "remote-store": "store1", "last-run-state": "error: connection refused", "last-run-upid": "UPID:y"}
    ]));
    assert_eq!(sync.iter().map(|j| j.id.as_str()).collect::<Vec<_>>(), vec!["s1", "s2"]);
    assert_eq!((sync[0].detail.as_deref(), sync[1].detail.as_deref()), (Some("← main:store1"), Some("→ offsite:copy")));
    assert_eq!(sync[0].last_upid.as_deref(), Some("UPID:y"));
    let local = jobs("sync", &json!([{"id": "l", "store": "a", "remote-store": "other"}]));
    assert_eq!(local[0].detail.as_deref(), Some("← other"));
}
