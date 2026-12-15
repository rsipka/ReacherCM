//! Helm releases as Helm stores them, read without the network: the part of
//! `helm` the web app (`src-tauri/crates/web-ssh/src/k8s/`) builds in too.
//! See `helm` for where the release Secrets come from.

use std::io::Read;

use base64::Engine as _;
use k8s_openapi::api::core::v1::Secret;
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, Default)]
pub struct RawRelease {
    #[serde(default)]
    name: String,
    #[serde(default)]
    namespace: String,
    #[serde(default)]
    version: i32,
    #[serde(default)]
    info: RawInfo,
    #[serde(default)]
    chart: RawChart,
    #[serde(default)]
    config: Option<serde_json::Value>,
    #[serde(default)]
    manifest: String,
}

#[derive(Debug, Deserialize, Default)]
struct RawInfo {
    #[serde(default)]
    status: String,
    #[serde(default)]
    last_deployed: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    notes: String,
}

#[derive(Debug, Deserialize, Default)]
struct RawChart {
    #[serde(default)]
    metadata: RawMeta,
    #[serde(default)]
    values: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize, Default)]
struct RawMeta {
    #[serde(default)]
    name: String,
    #[serde(default)]
    version: String,
    #[serde(default, rename = "appVersion")]
    app_version: String,
}

/// One revision of a release.
#[derive(Debug, Serialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Revision {
    pub name: String,
    pub namespace: String,
    pub revision: i32,
    pub status: String,
    pub chart: String,
    pub chart_version: String,
    pub app_version: String,
    pub updated: String,
    pub description: String,
}

/// A revision with what it was installed with.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Detail {
    pub revision: Revision,
    /// The values the user supplied (`helm get values`), as YAML.
    pub values: String,
    /// The chart's defaults merged under them is not stored; these are the
    /// chart's own defaults, as YAML.
    pub chart_values: String,
    pub manifest: String,
    pub notes: String,
}

/// Decode a release Secret's `release` value (after the Secret's own base64).
pub fn decode(stored: &[u8]) -> Result<serde_json::Value, String> {
    let gz = base64::engine::general_purpose::STANDARD
        .decode(stored.trim_ascii())
        .map_err(|e| format!("Not a Helm release: {e}"))?;
    // Helm gzips when it writes; very old releases may be plain JSON.
    let json = if gz.starts_with(&[0x1f, 0x8b]) {
        let mut out = Vec::new();
        flate2::read::GzDecoder::new(gz.as_slice()).read_to_end(&mut out).map_err(|e| format!("Not a Helm release: {e}"))?;
        out
    } else {
        gz
    };
    serde_json::from_slice(&json).map_err(|e| format!("Not a Helm release: {e}"))
}

fn revision_of(raw: &RawRelease) -> Revision {
    Revision {
        name: raw.name.clone(),
        namespace: raw.namespace.clone(),
        revision: raw.version,
        status: raw.info.status.clone(),
        chart: raw.chart.metadata.name.clone(),
        chart_version: raw.chart.metadata.version.clone(),
        app_version: raw.chart.metadata.app_version.clone(),
        updated: raw.info.last_deployed.clone(),
        description: raw.info.description.clone(),
    }
}

fn yaml_of(v: &Option<serde_json::Value>) -> String {
    match v {
        None | Some(serde_json::Value::Null) => String::new(),
        Some(serde_json::Value::Object(m)) if m.is_empty() => String::new(),
        Some(v) => serde_saphyr::to_string(v).unwrap_or_default(),
    }
}

/// The label selector of a release's Secrets (all releases when `name` is None).
pub fn selector(name: Option<&str>) -> String {
    let mut selector = "owner=helm".to_string();
    if let Some(n) = name {
        selector.push_str(&format!(",name={n}"));
    }
    selector
}

/// The releases in Helm's Secrets; one unreadable revision must not hide
/// the rest.
pub fn releases_in(secrets: Vec<Secret>) -> Vec<RawRelease> {
    let mut out = Vec::new();
    for s in secrets {
        if s.type_.as_deref() != Some("helm.sh/release.v1") {
            continue;
        }
        let Some(data) = s.data.as_ref().and_then(|d| d.get("release")) else { continue };
        if let Ok(v) = decode(&data.0) {
            if let Ok(raw) = serde_json::from_value::<RawRelease>(v) {
                out.push(raw);
            }
        }
    }
    out
}

/// Each release at its newest revision, as `helm list --all`.
pub fn latest(raws: &[RawRelease]) -> Vec<Revision> {
    let mut latest: std::collections::BTreeMap<(String, String), Revision> = Default::default();
    for raw in raws {
        let r = revision_of(raw);
        let key = (r.namespace.clone(), r.name.clone());
        if latest.get(&key).is_none_or(|old| old.revision < r.revision) {
            latest.insert(key, r);
        }
    }
    latest.into_values().collect()
}

/// Every revision, newest first, as `helm history`.
pub fn history(raws: &[RawRelease]) -> Vec<Revision> {
    let mut list: Vec<Revision> = raws.iter().map(revision_of).collect();
    list.sort_by_key(|r| std::cmp::Reverse(r.revision));
    list
}

/// One revision's values, chart defaults, manifest and notes.
pub fn detail(raws: Vec<RawRelease>, name: &str, revision: i32) -> Result<Detail, String> {
    let raw = raws.into_iter().find(|r| r.version == revision).ok_or_else(|| format!("{name} has no revision {revision}"))?;
    Ok(Detail {
        revision: revision_of(&raw),
        values: yaml_of(&raw.config),
        chart_values: yaml_of(&raw.chart.values),
        manifest: raw.manifest.clone(),
        notes: raw.info.notes.clone(),
    })
}
