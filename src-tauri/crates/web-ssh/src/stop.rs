//! Stopping a connection step from the page: each step that waits on the
//! network takes an optional promise that the page resolves when the step
//! has taken too long (`"timeout"`) or the tab was closed (`"cancelled"`).
//! The step's future, and with it the stream it holds, is then dropped, so
//! nothing is left open. The step fails with `stopped:<reason>`.

use std::future::Future;

use js_sys::Promise;
use wasm_bindgen::JsValue;
use wasm_bindgen_futures::JsFuture;

use crate::js_err;

pub(crate) async fn guarded<T>(step: impl Future<Output = Result<T, JsValue>>, stop: Option<Promise>) -> Result<T, JsValue> {
    let Some(stop) = stop else { return step.await };
    tokio::select! {
        biased;
        result = step => result,
        reason = JsFuture::from(stop) => {
            let reason = reason.ok().and_then(|r| r.as_string()).unwrap_or_else(|| "cancelled".to_string());
            Err(js_err(format!("stopped:{reason}")))
        }
    }
}
