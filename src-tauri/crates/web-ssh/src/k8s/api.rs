//! `WebK8s`: one open Kubernetes cluster in the web app, answering the
//! app's `k8s_*` commands with the app's rows, YAML and Helm releases.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use futures::channel::oneshot;
use futures::FutureExt;
use js_sys::{Function, Promise};
use k8s_openapi::api::apps::v1::{DaemonSet, Deployment, StatefulSet};
use k8s_openapi::api::batch::v1::{CronJob, Job};
use k8s_openapi::api::core::v1::{Event, Namespace, Node, Pod, Secret, Service};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{future_to_promise, spawn_local};

use super::config::{self, Auth};
use super::helm_data;
use super::rows::{self, Kind};
use crate::https::{encode, Https, HttpsError, Request, Response, Security};
use crate::js_err;
use crate::timer::now_ms;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
/// The app's mark for a note of its own in a log (`logfiles::NOTE`).
const NOTE: char = '\u{1}';
/// What a metadata-only list asks for (`kubectl get` of names, Secrets' values never read).
const METADATA_LIST: &str = "application/json;as=PartialObjectMetadataList;v=v1;g=meta.k8s.io,application/json";

#[derive(Deserialize)]
struct Items<T> {
    #[serde(default = "Vec::new")]
    items: Vec<T>,
}

#[derive(Deserialize)]
struct MetaOnly {
    #[serde(default)]
    metadata: ObjectMeta,
}

/// An object as YAML shows it: its type, metadata, then the rest, in the
/// order the app writes them.
#[derive(Serialize, Deserialize)]
struct Obj {
    #[serde(rename = "apiVersion", default, skip_serializing_if = "Option::is_none")]
    api_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kind: Option<String>,
    #[serde(default)]
    metadata: ObjectMeta,
    #[serde(flatten)]
    rest: serde_json::Map<String, Value>,
}

struct Cluster {
    https: Https,
    /// The API server's address, for messages.
    server: String,
    /// The server address's own path, no `/` at the end.
    base: String,
    authorization: Option<String>,
    namespace: String,
    version: String,
    read_only: bool,
}

fn net(server: &str, e: HttpsError) -> String {
    match e {
        HttpsError::UntrustedCert(_) => format!("Could not reach the API server at {server}: its certificate is not signed by the kubeconfig's CA"),
        other => format!("Could not reach the API server at {server}: {other}"),
    }
}

/// The API server's error, in its own words (as the app shows kube's).
fn explain(r: &Response) -> String {
    let v: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
    match v.get("message").and_then(Value::as_str) {
        Some(m) => format!("{m} ({})", v.get("code").and_then(Value::as_u64).unwrap_or(u64::from(r.status))),
        None if r.status == 401 => "Unauthorized (401)".into(),
        None if r.status == 403 => "Forbidden (403)".into(),
        None => format!("The API server answered {} {} ({})", r.status, r.reason, r.status),
    }
}

fn json<T: Serialize>(v: Result<T, String>) -> Result<Value, String> {
    v.and_then(|v| serde_json::to_value(v).map_err(|e| e.to_string()))
}

fn seg(s: &str) -> String {
    encode(s)
}

impl Cluster {
    fn writable(&self) -> Result<(), String> {
        if self.read_only {
            Err(rows::READ_ONLY.into())
        } else {
            Ok(())
        }
    }

    fn request(&self, method: &'static str, target: String, accept: Option<&str>, body: Option<(Vec<u8>, &str)>) -> Request {
        let mut headers = Vec::new();
        if let Some(a) = &self.authorization {
            headers.push(("Authorization".to_string(), a.clone()));
        }
        if let Some(a) = accept {
            headers.push(("Accept".to_string(), a.to_string()));
        }
        let body = body.map(|(bytes, kind)| {
            headers.push(("Content-Type".to_string(), kind.to_string()));
            bytes
        });
        Request { method, target, headers, body }
    }

    async fn send(&self, req: Request) -> Result<Response, String> {
        let r = self.https.send(&req, REQUEST_TIMEOUT).await.map_err(|e| net(&self.server, e))?;
        if r.is_success() {
            Ok(r)
        } else {
            Err(explain(&r))
        }
    }

    async fn get<T: DeserializeOwned>(&self, target: String, accept: Option<&str>) -> Result<T, String> {
        let r = self.send(self.request("GET", target, accept, None)).await?;
        serde_json::from_slice(&r.body).map_err(|e| format!("The API server's answer could not be read: {e}"))
    }

    /// `/api/v1/namespaces/<ns>/pods` or `/api/v1/pods`.
    fn list_path(&self, kind: Kind, ns: Option<&str>) -> String {
        let (gv, plural) = kind.api_path();
        match ns {
            Some(ns) if kind.namespaced() => format!("{}/{gv}/namespaces/{}/{plural}", self.base, seg(ns)),
            _ => format!("{}/{gv}/{plural}", self.base),
        }
    }

    fn object_path(&self, kind: Kind, ns: Option<&str>, name: &str) -> String {
        format!("{}/{}", self.list_path(kind, ns), seg(name))
    }

    async fn list<T: DeserializeOwned>(&self, kind: Kind, ns: Option<&str>) -> Result<Vec<T>, String> {
        Ok(self.get::<Items<T>>(self.list_path(kind, ns), None).await?.items)
    }

    async fn namespaces(&self) -> Result<Vec<String>, String> {
        let mut names: Vec<String> = self.list::<Namespace>(Kind::Namespace, None).await?.into_iter().filter_map(|n| n.metadata.name).collect();
        names.sort();
        Ok(names)
    }

    async fn workloads(&self, ns: Option<&str>) -> Result<Vec<rows::WorkloadRow>, String> {
        let mut out = Vec::new();
        out.extend(self.list::<Deployment>(Kind::Deployment, ns).await?.iter().map(rows::deployment_row));
        out.extend(self.list::<StatefulSet>(Kind::StatefulSet, ns).await?.iter().map(rows::statefulset_row));
        out.extend(self.list::<DaemonSet>(Kind::DaemonSet, ns).await?.iter().map(rows::daemonset_row));
        Ok(out)
    }

    async fn objects(&self, kind: Kind, ns: Option<&str>) -> Result<Vec<rows::ObjectRow>, String> {
        Ok(match kind {
            Kind::Service => self.list::<Service>(kind, ns).await?.iter().map(rows::service_row).collect(),
            Kind::Node => self.list::<Node>(kind, None).await?.iter().map(rows::node_row).collect(),
            Kind::Job => self.list::<Job>(kind, ns).await?.iter().map(rows::job_row).collect(),
            Kind::CronJob => self.list::<CronJob>(kind, ns).await?.iter().map(rows::cronjob_row).collect(),
            other => {
                // Names only: a Secret's values are never read for a list.
                let list: Items<MetaOnly> = self.get(self.list_path(other, ns), Some(METADATA_LIST)).await?;
                let name = format!("{other:?}");
                list.items.iter().map(|o| rows::meta_row(&name, &o.metadata, String::new())).collect()
            }
        })
    }

    async fn get_yaml(&self, kind: Kind, ns: Option<&str>, name: &str) -> Result<String, String> {
        let mut obj: Obj = self.get(self.object_path(kind, ns, name), None).await?;
        obj.metadata.managed_fields = None;
        serde_saphyr::to_string(&obj).map_err(|e| e.to_string())
    }

    async fn replace_yaml(&self, kind: Kind, ns: Option<&str>, name: &str, yaml: &str) -> Result<(), String> {
        self.writable()?;
        let obj: Obj = serde_saphyr::from_str(yaml).map_err(|e| format!("Not valid YAML: {e}"))?;
        if obj.metadata.name.as_deref() != Some(name) {
            return Err("The name cannot be changed here; that would be a different object.".into());
        }
        if obj.metadata.resource_version.is_none() {
            return Err("metadata.resourceVersion is missing; it is how a change made meanwhile is detected.".into());
        }
        let body = serde_json::to_vec(&obj).map_err(|e| e.to_string())?;
        self.send(self.request("PUT", self.object_path(kind, ns, name), None, Some((body, "application/json")))).await.map(|_| ())
    }

    async fn delete(&self, kind: Kind, ns: Option<&str>, name: &str) -> Result<(), String> {
        self.writable()?;
        self.send(self.request("DELETE", self.object_path(kind, ns, name), None, None)).await.map(|_| ())
    }

    async fn patch(&self, kind: Kind, ns: &str, name: &str, patch: Value, content: &str) -> Result<(), String> {
        let body = serde_json::to_vec(&patch).map_err(|e| e.to_string())?;
        self.send(self.request("PATCH", self.object_path(kind, Some(ns), name), None, Some((body, content)))).await.map(|_| ())
    }

    async fn scale(&self, kind: Kind, ns: &str, name: &str, replicas: i32) -> Result<(), String> {
        self.writable()?;
        rows::check_scale(kind, replicas)?;
        self.patch(kind, ns, name, serde_json::json!({ "spec": { "replicas": replicas } }), "application/merge-patch+json").await
    }

    async fn restart(&self, kind: Kind, ns: &str, name: &str) -> Result<(), String> {
        self.writable()?;
        let now = chrono::DateTime::from_timestamp_millis(now_ms() as i64).unwrap_or_default().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let patch = rows::restart_patch(kind, &now)?;
        self.patch(kind, ns, name, patch, "application/strategic-merge-patch+json").await
    }

    async fn helm_raws(&self, ns: Option<&str>, name: Option<&str>) -> Result<Vec<helm_data::RawRelease>, String> {
        let target = format!("{}?labelSelector={}", self.list_path(Kind::Secret, ns), encode(&helm_data::selector(name)));
        let list: Items<Secret> = self.get(target, None).await.map_err(|e| format!("Reading Helm releases: {e}"))?;
        Ok(helm_data::releases_in(list.items))
    }

    async fn call(&self, command: &str, args: &Value) -> Result<Value, String> {
        let ns: Option<String> = args.get("namespace").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
        let ns = ns.as_deref();
        let str_arg = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
        let kind = || -> Result<Kind, String> { serde_json::from_value(args.get("kind").cloned().unwrap_or(Value::Null)).map_err(|e| format!("kind: {e}")) };
        let need_ns = || ns.ok_or_else(|| "A namespace is needed".to_string());
        match command {
            "k8s_namespaces" => json(self.namespaces().await),
            "k8s_pods" => json(self.list::<Pod>(Kind::Pod, ns).await.map(|l| l.into_iter().map(rows::pod_row).collect::<Vec<_>>())),
            "k8s_workloads" => json(self.workloads(ns).await),
            "k8s_objects" => json(self.objects(kind()?, ns).await),
            "k8s_events" => json(self.events(ns).await),
            "k8s_get_yaml" => json(self.get_yaml(kind()?, ns, &str_arg("name")).await),
            "k8s_replace_yaml" => json(self.replace_yaml(kind()?, ns, &str_arg("name"), &str_arg("yaml")).await),
            "k8s_delete" => json(self.delete(kind()?, ns, &str_arg("name")).await),
            "k8s_scale" => json(self.scale(kind()?, need_ns()?, &str_arg("name"), args.get("replicas").and_then(Value::as_i64).unwrap_or(-1) as i32).await),
            "k8s_restart" => json(self.restart(kind()?, need_ns()?, &str_arg("name")).await),
            "k8s_helm_releases" => json(self.helm_raws(ns, None).await.map(|r| helm_data::latest(&r))),
            "k8s_helm_history" => {
                let name = str_arg("name");
                json(self.helm_raws(Some(need_ns()?), Some(&name)).await.map(|r| helm_data::history(&r)))
            }
            "k8s_helm_detail" => {
                let name = str_arg("name");
                let revision = args.get("revision").and_then(Value::as_i64).unwrap_or(0) as i32;
                let raws = self.helm_raws(Some(need_ns()?), Some(&name)).await?;
                json(helm_data::detail(raws, &name, revision))
            }
            other => Err(format!("{other} is not a Kubernetes command")),
        }
    }

    async fn events(&self, ns: Option<&str>) -> Result<Vec<rows::EventRow>, String> {
        let (gv, plural) = ("api/v1", "events");
        let target = match ns {
            Some(ns) => format!("{}/{gv}/namespaces/{}/{plural}", self.base, seg(ns)),
            None => format!("{}/{gv}/{plural}", self.base),
        };
        Ok(rows::event_rows(self.get::<Items<Event>>(target, None).await?.items))
    }
}

/// One open cluster.
#[wasm_bindgen]
pub struct WebK8s(Rc<Cluster>);

fn to_js(v: &Value) -> Result<JsValue, JsValue> {
    let text = serde_json::to_string(v).map_err(js_err)?;
    js_sys::JSON::parse(&text)
}

#[wasm_bindgen]
impl WebK8s {
    /// The contexts of a kubeconfig: `{ contexts, current }`, as the app's `k8s_contexts`.
    pub fn contexts(yaml: String) -> Result<JsValue, JsValue> {
        let (contexts, current) = config::contexts(&yaml).map_err(js_err)?;
        to_js(&serde_json::json!({ "contexts": contexts, "current": current }))
    }

    /// Where a context's API server is, for its route: `{ host, port }`.
    pub fn server(yaml: String, context: String) -> Result<JsValue, JsValue> {
        let (host, port) = config::server_of(&yaml, &context).map_err(js_err)?;
        to_js(&serde_json::json!({ "host": host, "port": port }))
    }

    /// Connect to `context` of `kubeconfig` over connections from `opener`
    /// (`() => Promise<WebTcp>`) and ask the server's version. Resolves to a
    /// `WebK8s`; its `opened()` is what the app's `k8s_open` answers.
    pub fn open(kubeconfig: String, context: String, opener: Function, read_only: bool) -> Promise {
        future_to_promise(async move {
            let r = config::resolve(&kubeconfig, &context).map_err(js_err)?;
            let security = match &r.tls {
                Some((config, name)) => Security::Custom { config: config.clone(), name: name.clone() },
                None => Security::Plain,
            };
            let authorization = match &r.auth {
                Auth::Bearer(t) => Some(format!("Bearer {t}")),
                Auth::Basic(b) => Some(format!("Basic {b}")),
                Auth::None => None,
            };
            let mut cluster = Cluster {
                https: Https::secured(&r.host, r.port, opener, security),
                server: r.server.clone(),
                base: r.base.clone(),
                authorization,
                namespace: r.namespace.clone(),
                version: String::new(),
                read_only,
            };
            let version: Value = cluster.get(format!("{}/version", cluster.base), None).await.map_err(js_err)?;
            cluster.version = version.get("gitVersion").and_then(Value::as_str).unwrap_or_default().to_string();
            Ok(WebK8s(Rc::new(cluster)).into())
        })
    }

    /// `{ version, namespace }` of the open cluster.
    pub fn opened(&self) -> Result<JsValue, JsValue> {
        to_js(&serde_json::json!({ "version": self.0.version, "namespace": self.0.namespace }))
    }

    /// One of the app's `k8s_*` list, YAML, change and Helm commands, with
    /// its arguments (JSON). Fails with the API server's message.
    pub fn call(&self, command: String, args: String) -> Promise {
        let cluster = self.0.clone();
        future_to_promise(async move {
            let args: Value = serde_json::from_str(&args).map_err(js_err)?;
            let out = cluster.call(&command, &args).await.map_err(js_err)?;
            to_js(&out)
        })
    }

    /// Follow a pod container's log, as `kubectl logs -f`: `view` is the
    /// app's LogView (JSON: tail, sinceSecs, timestamps); `onData` gets the
    /// text, line by line, and a note if it ends with an error.
    pub fn logs(&self, namespace: String, pod: String, container: Option<String>, view: String, on_data: Function) -> Result<WebK8sLog, JsValue> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct View {
            #[serde(default)]
            tail: u32,
            #[serde(default)]
            since_secs: Option<u32>,
            #[serde(default)]
            timestamps: bool,
        }
        let view: View = serde_json::from_str(&view).map_err(js_err)?;
        let mut q = vec!["follow=true".to_string()];
        if let Some(c) = container.filter(|c| !c.is_empty()) {
            q.push(format!("container={}", encode(&c)));
        }
        // With a since, everything since then: a count would cut it.
        match view.since_secs {
            Some(s) => q.push(format!("sinceSeconds={s}")),
            None => q.push(format!("tailLines={}", view.tail)),
        }
        if view.timestamps {
            q.push("timestamps=true".into());
        }
        let cluster = self.0.clone();
        let target = format!("{}/api/v1/namespaces/{}/pods/{}/log?{}", cluster.base, seg(&namespace), seg(&pod), q.join("&"));
        let (stop_tx, stop_rx) = oneshot::channel::<()>();
        spawn_local(async move {
            let req = cluster.request("GET", target, Some("*/*"), None);
            let send = |text: String| {
                let _ = on_data.call1(&JsValue::NULL, &JsValue::from_str(&text));
            };
            let pending = RefCell::new(Vec::<u8>::new());
            let result = cluster
                .https
                .stream(&req, stop_rx.map(|_| ()), |bytes| {
                    let mut buf = pending.borrow_mut();
                    buf.extend_from_slice(bytes);
                    let Some(end) = buf.iter().rposition(|b| *b == b'\n') else { return };
                    let lines: Vec<u8> = buf.drain(..=end).collect();
                    let text = String::from_utf8_lossy(&lines).replace(NOTE, "").replace("\r\n", "\n").replace('\n', "\r\n");
                    send(text);
                })
                .await;
            let rest = std::mem::take(&mut *pending.borrow_mut());
            if !rest.is_empty() {
                send(format!("{}\r\n", String::from_utf8_lossy(&rest).replace(NOTE, "")));
            }
            let error = match result {
                Ok(()) => None,
                Err(Ok(r)) => Some(explain(&r)),
                Err(Err(e)) => Some(net(&cluster.server, e)),
            };
            if let Some(e) = error {
                send(format!("\r\n{NOTE}{e}\r\n"));
            }
        });
        Ok(WebK8sLog { stop: RefCell::new(Some(stop_tx)) })
    }

    /// Drop the open connections.
    pub fn close(&self) {
        self.0.https.close();
    }
}

/// A followed log; `stop()` ends it.
#[wasm_bindgen]
pub struct WebK8sLog {
    stop: RefCell<Option<oneshot::Sender<()>>>,
}

#[wasm_bindgen]
impl WebK8sLog {
    pub fn stop(&self) {
        if let Some(s) = self.stop.borrow_mut().take() {
            let _ = s.send(());
        }
    }
}
