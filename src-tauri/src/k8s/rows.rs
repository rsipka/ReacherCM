//! What the Kubernetes pages show, from the API's objects: the network-free
//! part of `super`, so the web app (`src-tauri/crates/web-ssh/src/k8s/`,
//! which builds this file in) reads a cluster exactly as the app does.

use k8s_openapi::api::apps::v1::{DaemonSet, Deployment, StatefulSet};
use k8s_openapi::api::batch::v1::{CronJob, Job};
use k8s_openapi::api::core::v1::{Event, Node, Pod, PodSpec, Service};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PodRow {
    pub name: String,
    pub namespace: String,
    pub ready: String,
    pub status: String,
    pub restarts: i32,
    pub created: Option<String>,
    pub node: String,
    pub containers: Vec<String>,
    pub owner: Option<String>,
}

/// The STATUS column of `kubectl get pods`, from the same fields in the
/// same order (kubectl's `printPod`): the pod's reason, then init
/// containers, then each container's waiting or terminated reason, then
/// Terminating if it is being deleted.
pub fn pod_status(p: &Pod) -> String {
    let st = p.status.as_ref();
    let mut reason = st.and_then(|s| s.reason.clone()).or_else(|| st.and_then(|s| s.phase.clone())).unwrap_or_else(|| "Unknown".into());

    let inits = st.and_then(|s| s.init_container_statuses.as_ref());
    let init_total = p.spec.as_ref().and_then(|s| s.init_containers.as_ref()).map_or(0, |v| v.len());
    let mut initializing = false;
    for (i, c) in inits.into_iter().flatten().enumerate() {
        let state = c.state.as_ref();
        if let Some(t) = state.and_then(|s| s.terminated.as_ref()) {
            if t.exit_code == 0 {
                continue;
            }
            reason = match (&t.reason, t.signal) {
                (Some(r), _) if !r.is_empty() => format!("Init:{r}"),
                (_, Some(sig)) if sig != 0 => format!("Init:Signal:{sig}"),
                _ => format!("Init:ExitCode:{}", t.exit_code),
            };
        } else if let Some(w) = state.and_then(|s| s.waiting.as_ref()).filter(|w| w.reason.as_deref().is_some_and(|r| !r.is_empty() && r != "PodInitializing")) {
            reason = format!("Init:{}", w.reason.clone().unwrap_or_default());
        } else {
            reason = format!("Init:{i}/{init_total}");
        }
        initializing = true;
        break;
    }

    if !initializing {
        let mut has_running = false;
        for c in st.and_then(|s| s.container_statuses.as_ref()).into_iter().flatten().rev() {
            let state = c.state.as_ref();
            if let Some(w) = state.and_then(|s| s.waiting.as_ref()).and_then(|w| w.reason.clone()).filter(|r| !r.is_empty()) {
                reason = w;
            } else if let Some(t) = state.and_then(|s| s.terminated.as_ref()) {
                reason = match (&t.reason, t.signal) {
                    (Some(r), _) if !r.is_empty() => r.clone(),
                    (_, Some(sig)) if sig != 0 => format!("Signal:{sig}"),
                    _ => format!("ExitCode:{}", t.exit_code),
                };
            } else if c.ready && state.is_some_and(|s| s.running.is_some()) {
                has_running = true;
            }
        }
        if reason == "Completed" && has_running {
            reason = "Running".into();
        }
    }

    if p.metadata.deletion_timestamp.is_some() {
        reason = if st.and_then(|s| s.reason.as_deref()) == Some("NodeLost") { "Unknown".into() } else { "Terminating".into() };
    }
    reason
}

pub fn pod_row(p: Pod) -> PodRow {
    let statuses = p.status.as_ref().and_then(|s| s.container_statuses.clone()).unwrap_or_default();
    let total = p.spec.as_ref().map_or(0, |s| s.containers.len());
    let ready = statuses.iter().filter(|c| c.ready).count();
    PodRow {
        status: pod_status(&p),
        name: p.metadata.name.clone().unwrap_or_default(),
        namespace: p.metadata.namespace.clone().unwrap_or_default(),
        ready: format!("{ready}/{total}"),
        restarts: statuses.iter().map(|c| c.restart_count).sum(),
        created: p.metadata.creation_timestamp.as_ref().map(|t| t.0.to_string()),
        node: p.spec.as_ref().and_then(|s| s.node_name.clone()).unwrap_or_default(),
        containers: p.spec.as_ref().map(|s| s.containers.iter().map(|c| c.name.clone()).collect()).unwrap_or_default(),
        owner: p.metadata.owner_references.as_ref().and_then(|o| o.first()).map(|o| format!("{}/{}", o.kind, o.name)),
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkloadRow {
    pub kind: String,
    pub name: String,
    pub namespace: String,
    pub desired: i32,
    pub ready: i32,
    pub available: i32,
    pub created: Option<String>,
    pub images: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectRow {
    pub kind: String,
    pub name: String,
    pub namespace: String,
    pub created: Option<String>,
    /// One line on what it is: a service's type and ports, a node's
    /// readiness, a job's completions.
    pub summary: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventRow {
    pub kind: String,
    pub reason: String,
    pub object: String,
    pub message: String,
    pub count: i32,
    pub last: Option<String>,
    pub namespace: String,
}

/// The kinds the workspace lists. Anything else is still reachable as YAML.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub enum Kind {
    Pod,
    Deployment,
    StatefulSet,
    DaemonSet,
    Job,
    CronJob,
    Service,
    Ingress,
    ConfigMap,
    Secret,
    PersistentVolumeClaim,
    Node,
    Namespace,
}

impl Kind {
    pub fn namespaced(self) -> bool {
        !matches!(self, Kind::Node | Kind::Namespace)
    }

    /// Kinds with replicas, which can be scaled.
    pub fn scalable(self) -> bool {
        matches!(self, Kind::Deployment | Kind::StatefulSet)
    }

    /// Kinds `kubectl rollout restart` works on.
    pub fn restartable(self) -> bool {
        matches!(self, Kind::Deployment | Kind::StatefulSet | Kind::DaemonSet)
    }
}


impl Kind {
    /// Where its objects are in the API: the group/version path and the
    /// plural name (`apis/apps/v1`, `deployments`).
    pub fn api_path(self) -> (&'static str, &'static str) {
        match self {
            Kind::Pod => ("api/v1", "pods"),
            Kind::Deployment => ("apis/apps/v1", "deployments"),
            Kind::StatefulSet => ("apis/apps/v1", "statefulsets"),
            Kind::DaemonSet => ("apis/apps/v1", "daemonsets"),
            Kind::Job => ("apis/batch/v1", "jobs"),
            Kind::CronJob => ("apis/batch/v1", "cronjobs"),
            Kind::Service => ("api/v1", "services"),
            Kind::Ingress => ("apis/networking.k8s.io/v1", "ingresses"),
            Kind::ConfigMap => ("api/v1", "configmaps"),
            Kind::Secret => ("api/v1", "secrets"),
            Kind::PersistentVolumeClaim => ("api/v1", "persistentvolumeclaims"),
            Kind::Node => ("api/v1", "nodes"),
            Kind::Namespace => ("api/v1", "namespaces"),
        }
    }
}

fn created(m: &ObjectMeta) -> Option<String> {
    m.creation_timestamp.as_ref().map(|t| t.0.to_string())
}

fn images(s: Option<&PodSpec>) -> Vec<String> {
    s.map(|s| s.containers.iter().filter_map(|c| c.image.clone()).collect()).unwrap_or_default()
}

pub fn deployment_row(d: &Deployment) -> WorkloadRow {
    let st = d.status.clone().unwrap_or_default();
    WorkloadRow {
        kind: "Deployment".into(),
        created: created(&d.metadata),
        name: d.metadata.name.clone().unwrap_or_default(),
        namespace: d.metadata.namespace.clone().unwrap_or_default(),
        desired: d.spec.as_ref().and_then(|s| s.replicas).unwrap_or(1),
        ready: st.ready_replicas.unwrap_or(0),
        available: st.available_replicas.unwrap_or(0),
        images: images(d.spec.as_ref().and_then(|s| s.template.spec.as_ref())),
    }
}

pub fn statefulset_row(s: &StatefulSet) -> WorkloadRow {
    let st = s.status.clone().unwrap_or_default();
    WorkloadRow {
        kind: "StatefulSet".into(),
        created: created(&s.metadata),
        name: s.metadata.name.clone().unwrap_or_default(),
        namespace: s.metadata.namespace.clone().unwrap_or_default(),
        desired: s.spec.as_ref().and_then(|s| s.replicas).unwrap_or(1),
        ready: st.ready_replicas.unwrap_or(0),
        available: st.available_replicas.unwrap_or(0),
        images: images(s.spec.as_ref().and_then(|s| s.template.spec.as_ref())),
    }
}

pub fn daemonset_row(d: &DaemonSet) -> WorkloadRow {
    let st = d.status.clone().unwrap_or_default();
    WorkloadRow {
        kind: "DaemonSet".into(),
        created: created(&d.metadata),
        name: d.metadata.name.clone().unwrap_or_default(),
        namespace: d.metadata.namespace.clone().unwrap_or_default(),
        desired: st.desired_number_scheduled,
        ready: st.number_ready,
        available: st.number_available.unwrap_or(0),
        images: images(d.spec.as_ref().and_then(|s| s.template.spec.as_ref())),
    }
}

/// A row of any listed kind by its metadata, with a one-line summary.
pub fn meta_row(kind: &str, m: &ObjectMeta, summary: String) -> ObjectRow {
    ObjectRow {
        kind: kind.into(),
        name: m.name.clone().unwrap_or_default(),
        namespace: m.namespace.clone().unwrap_or_default(),
        created: created(m),
        summary,
    }
}

pub fn service_row(s: &Service) -> ObjectRow {
    let spec = s.spec.clone().unwrap_or_default();
    let ports: Vec<String> = spec
        .ports
        .unwrap_or_default()
        .iter()
        .map(|p| match p.node_port {
            Some(np) => format!("{}:{}/{}", p.port, np, p.protocol.clone().unwrap_or_else(|| "TCP".into())),
            None => format!("{}/{}", p.port, p.protocol.clone().unwrap_or_else(|| "TCP".into())),
        })
        .collect();
    let summary = format!("{} {} {}", spec.type_.unwrap_or_else(|| "ClusterIP".into()), spec.cluster_ip.unwrap_or_default(), ports.join(","));
    meta_row("Service", &s.metadata, summary.trim().to_string())
}

pub fn node_row(n: &Node) -> ObjectRow {
    let st = n.status.clone().unwrap_or_default();
    let ready = st
        .conditions
        .unwrap_or_default()
        .iter()
        .find(|c| c.type_ == "Ready")
        .map(|c| if c.status == "True" { "Ready" } else { "NotReady" })
        .unwrap_or("Unknown");
    let version = st.node_info.map(|i| i.kubelet_version).unwrap_or_default();
    meta_row("Node", &n.metadata, format!("{ready} {version}"))
}

pub fn job_row(j: &Job) -> ObjectRow {
    let done = j.status.as_ref().and_then(|s| s.succeeded).unwrap_or(0);
    let want = j.spec.as_ref().and_then(|s| s.completions).unwrap_or(1);
    meta_row("Job", &j.metadata, format!("{done}/{want} complete"))
}

pub fn cronjob_row(c: &CronJob) -> ObjectRow {
    let spec = c.spec.clone().unwrap_or_default();
    let paused = if spec.suspend == Some(true) { " (suspended)" } else { "" };
    meta_row("CronJob", &c.metadata, format!("{}{paused}", spec.schedule))
}

/// Events as rows, newest first.
pub fn event_rows(items: Vec<Event>) -> Vec<EventRow> {
    let mut rows: Vec<EventRow> = items
        .into_iter()
        .map(|e| EventRow {
            kind: e.type_.unwrap_or_default(),
            reason: e.reason.unwrap_or_default(),
            object: format!("{}/{}", e.involved_object.kind.unwrap_or_default(), e.involved_object.name.unwrap_or_default()),
            message: e.message.unwrap_or_default(),
            count: e.count.unwrap_or(1),
            last: e.last_timestamp.map(|t| t.0.to_string()).or_else(|| e.event_time.map(|t| t.0.to_string())),
            namespace: e.metadata.namespace.unwrap_or_default(),
        })
        .collect();
    rows.sort_by(|a, b| b.last.cmp(&a.last));
    rows
}

/// Why a change is refused on a read-only cluster.
pub const READ_ONLY: &str = "This cluster is read-only. Turn that off in its settings to make changes.";

/// A scale's checks: the kind can be scaled, the count is not negative.
pub fn check_scale(kind: Kind, replicas: i32) -> Result<(), String> {
    if !kind.scalable() {
        return Err(format!("A {kind:?} cannot be scaled"));
    }
    if replicas < 0 {
        return Err("Replicas cannot be negative".into());
    }
    Ok(())
}

/// `kubectl rollout restart`'s patch: a new template annotation, so the
/// controller replaces the pods under its own rollout rules. `now` is an
/// RFC 3339 time.
pub fn restart_patch(kind: Kind, now: &str) -> Result<serde_json::Value, String> {
    if !kind.restartable() {
        return Err(format!("A {kind:?} cannot be restarted"));
    }
    Ok(serde_json::json!({
        "spec": { "template": { "metadata": { "annotations": { "kubectl.kubernetes.io/restartedAt": now } } } }
    }))
}
