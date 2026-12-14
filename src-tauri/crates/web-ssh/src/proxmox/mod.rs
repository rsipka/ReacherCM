//! Proxmox sessions in the web app: the app's own code for the pages
//! (`src-tauri/src/proxmox/`), with a client and console websocket of the
//! web app's (HTTPS through a Reacher Link agent, see [`crate::https`]).

#[allow(dead_code)]
pub mod client;
pub mod ws;

#[path = "../../../../src/proxmox/shared.rs"]
#[allow(dead_code)]
pub mod shared;

#[path = "../../../../src/proxmox/model.rs"]
#[allow(dead_code)]
pub mod model;

#[path = "../../../../src/proxmox/pbs.rs"]
#[allow(dead_code)]
pub mod pbs;

#[path = "../../../../src/proxmox/conn.rs"]
#[allow(dead_code)]
mod conn;

mod api;

pub use api::WebProxmox;
#[allow(unused_imports)]
pub use client::{Auth, Client, Product, ProxmoxError, Ticket, UserLogin};
pub use conn::*;
