//! S3 sessions in the web app: buckets and objects of Amazon S3 or any
//! S3-compatible store, in the web app's file browser. The app's signing,
//! XML and naming (`src-tauri/src/s3/`) are built in; requests go over
//! [`crate::https`] through the session's route instead of reqwest.
//!
//! Paths are `/bucket/key`, as in the app: the root lists the buckets, and
//! a key's `/` separated prefixes are its folders.

#[path = "../../../../src/s3/sign.rs"]
#[allow(dead_code)]
pub mod sign;

#[path = "../../../../src/s3/xml.rs"]
#[allow(dead_code)]
pub mod xml;

#[path = "../../../../src/s3/shared.rs"]
#[allow(dead_code)]
pub mod shared;

mod api;

pub use api::WebS3;
