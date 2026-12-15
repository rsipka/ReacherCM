//! Kubernetes clusters in the web app: the app's own reading of the API's
//! objects (`src-tauri/src/k8s/rows.rs`, `helm_data.rs`, built in) over
//! [`crate::https`] through the cluster's route, with a kubeconfig read the
//! way `kubectl` reads it (`config`). The page's commands carry the names
//! and arguments of the app's (`src-tauri/src/ipc/k8s_commands.rs`), so the
//! app's Kubernetes page runs unchanged.

#[path = "../../../../src/k8s/rows.rs"]
#[allow(dead_code)]
pub mod rows;

#[path = "../../../../src/k8s/helm_data.rs"]
#[allow(dead_code)]
pub mod helm_data;

mod api;
mod config;

pub use api::{WebK8s, WebK8sLog};
