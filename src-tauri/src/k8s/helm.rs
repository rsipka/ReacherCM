//! Helm releases, read where Helm keeps them.
//!
//! Helm's default storage driver keeps every revision of a release as a
//! Secret of type `helm.sh/release.v1`, labelled `owner=helm`, named
//! `sh.helm.release.v1.<name>.v<revision>`. Its `release` key holds the
//! release as JSON, gzipped and base64-encoded once more on top of the
//! Secret's own encoding (Helm's `pkg/storage/driver/util.go`). Reading
//! those needs no helm program, so releases, history and values show on a
//! phone too. Changing a release (rollback, upgrade, uninstall) runs `helm`
//! on a host, as Helm's hooks and checks belong to it.

use k8s_openapi::api::core::v1::Secret;
use kube::api::{Api, ListParams};
use serde::Deserialize;

pub use super::helm_data::{decode, Detail, Revision};
use super::helm_data::{detail, history, latest, releases_in, selector, RawRelease};
use super::Cluster;

impl Cluster {
    async fn release_secrets(&self, ns: Option<&str>, name: Option<&str>) -> Result<Vec<RawRelease>, String> {
        let api: Api<Secret> = match ns {
            Some(ns) => Api::namespaced(self.client.clone(), ns),
            None => Api::all(self.client.clone()),
        };
        let list = api
            .list(&ListParams::default().labels(&selector(name)))
            .await
            .map_err(|e| format!("Reading Helm releases: {e}"))?;
        Ok(releases_in(list.items))
    }

    /// Each release at its newest revision, as `helm list --all`.
    pub async fn releases(&self, ns: Option<&str>) -> Result<Vec<Revision>, String> {
        Ok(latest(&self.release_secrets(ns, None).await?))
    }

    /// Every revision of one release, newest first, as `helm history`.
    pub async fn release_history(&self, ns: &str, name: &str) -> Result<Vec<Revision>, String> {
        Ok(history(&self.release_secrets(Some(ns), Some(name)).await?))
    }

    /// One revision's values, chart defaults, manifest and notes.
    pub async fn release_detail(&self, ns: &str, name: &str, revision: i32) -> Result<Detail, String> {
        detail(self.release_secrets(Some(ns), Some(name)).await?, name, revision)
    }
}

/// The `helm` command line for a change to a release, every value quoted.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum HelmAction {
    Rollback,
    Uninstall,
}

pub fn arguments(action: HelmAction, ns: &str, name: &str, revision: Option<i32>, context: &str) -> Result<Vec<String>, String> {
    if name.is_empty() || name.starts_with('-') {
        return Err("Invalid Helm release name".into());
    }
    let mut args = match action {
        HelmAction::Rollback => {
            let r = revision.ok_or("A rollback needs the revision to go back to")?;
            if r < 1 {
                return Err("Revisions start at 1".into());
            }
            vec!["rollback".into(), name.into(), r.to_string()]
        }
        HelmAction::Uninstall => vec!["uninstall".into(), name.into()],
    };
    args.extend(["--wait", "--namespace", ns, "--kube-context", context].map(str::to_owned));
    Ok(args)
}

pub fn remote_command(args: &[String]) -> String {
    let words: Vec<_> = args.iter().map(|s| crate::container::sh_quote(s)).collect();
    format!("helm {}", words.join(" "))
}

/// `helm_cmd` run on a POSIX host with the kubeconfig Reach is using, which
/// arrives on stdin: written to a file only its owner can read, used, and
/// removed when the shell exits, whatever happened. The kubeconfig never
/// appears on a command line, where `ps` would show it to every user.
pub fn with_stdin_kubeconfig(helm_cmd: &str) -> String {
    format!(r#"umask 077; f=$(mktemp) || exit 1; trap 'rm -f "$f"' EXIT; cat > "$f" && {helm_cmd} --kubeconfig "$f""#)
}
