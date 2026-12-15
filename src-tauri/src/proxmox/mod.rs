//! Proxmox sessions: a Proxmox VE node or cluster over its REST API. The
//! pages show the nodes, guests, storage and tasks, run a guest's power
//! buttons and snapshots, and open its consoles in tabs of their own:
//! SPICE in the SPICE player, the display over VNC, a container's or serial
//! console and a node's shell in a terminal (see [`ws`]).
//!
//! An API token can run the pages, but Proxmox opens consoles for a user
//! login only, so a session may hold both: the token for the pages, and a
//! user login made when the first console opens.
//!
//! The backend makes every request; the window only names nodes, guests
//! and tasks this connection listed itself (see [`ProxmoxConn::check_guest`]).

pub mod client;
pub mod model;
pub mod pbs;
pub mod shared;
pub mod ws;

mod conn;

use std::collections::HashMap;
use std::sync::Arc;

pub use client::{Auth, Client, Params, Product, ProxmoxError, Ticket, UserLogin};
pub use conn::*;

/// The open Proxmox sessions, by connection id.
#[derive(Default)]
pub struct ProxmoxManager {
    conns: std::sync::Mutex<HashMap<String, Arc<ProxmoxConn>>>,
}

impl ProxmoxManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, id: &str) -> Option<Arc<ProxmoxConn>> {
        self.conns.lock().ok()?.get(id).cloned()
    }

    /// An open connection of a saved session: what its console tabs use.
    pub fn for_session(&self, session_id: &str) -> Option<Arc<ProxmoxConn>> {
        self.conns.lock().ok()?.values().find(|c| c.session_id == session_id).cloned()
    }

    pub fn insert(&self, id: String, conn: ProxmoxConn) {
        if let Ok(mut m) = self.conns.lock() {
            m.insert(id, Arc::new(conn));
        }
    }

    pub fn remove(&self, id: &str) -> Option<Arc<ProxmoxConn>> {
        self.conns.lock().ok()?.remove(id)
    }
}

#[cfg(test)]
#[path = "mock_tests.rs"]
mod mock_tests;
