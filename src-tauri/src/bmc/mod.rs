//! Server management sessions: a server's BMC (Dell iDRAC, HPE iLO,
//! Supermicro, Lenovo XCC, OpenBMC...) over Redfish, its standard REST API.
//! The pages show health, sensors, hardware, logs and jobs, and run the
//! power button, boot once, virtual media, identify light and BMC reset.
//!
//! The backend makes every request; the window only names resources this
//! connection found itself (see [`BmcConn::known`]), so it cannot send the
//! BMC's login anywhere else.

pub mod client;
pub mod model;
pub mod shared;

mod conn;

use std::collections::HashMap;
use std::sync::Arc;

pub use client::{BmcError, Params, Redfish};
pub use conn::*;

/// The open server management sessions, by connection id.
#[derive(Default)]
pub struct BmcManager {
    conns: std::sync::Mutex<HashMap<String, Arc<BmcConn>>>,
}

impl BmcManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, id: &str) -> Option<Arc<BmcConn>> {
        self.conns.lock().ok()?.get(id).cloned()
    }

    pub fn insert(&self, id: String, conn: BmcConn) {
        if let Ok(mut m) = self.conns.lock() {
            m.insert(id, Arc::new(conn));
        }
    }

    pub fn remove(&self, id: &str) -> Option<Arc<BmcConn>> {
        self.conns.lock().ok()?.remove(id)
    }

    /// Every open one, for logging them all out when the app quits.
    pub fn drain(&self) -> Vec<Arc<BmcConn>> {
        self.conns.lock().map(|mut m| m.drain().map(|(_, c)| c).collect()).unwrap_or_default()
    }
}

#[cfg(test)]
#[path = "live_tests.rs"]
mod live_tests;
