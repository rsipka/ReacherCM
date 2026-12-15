//! Server management (Redfish) sessions in the web app: the app's own code
//! for the pages (`src-tauri/src/bmc/`), with a Redfish client of the web
//! app's (HTTPS through a Reacher Link agent, see [`crate::https`]).

#[allow(dead_code)]
pub mod client;

#[path = "../../../../src/bmc/shared.rs"]
#[allow(dead_code)]
pub mod shared;

#[path = "../../../../src/bmc/model.rs"]
#[allow(dead_code)]
pub mod model;

#[path = "../../../../src/bmc/conn.rs"]
#[allow(dead_code)]
mod conn;

mod api;

pub use api::WebBmc;
#[allow(unused_imports)]
pub use client::{BmcError, Params, Redfish};
pub use conn::*;
