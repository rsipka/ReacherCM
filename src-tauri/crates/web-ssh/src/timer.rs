//! Time in the browser: the clock and a sleep, from the page's own timers
//! (WebAssembly has no clock of its own). Off the web (the crate's tests)
//! the clock is the system's and nothing sleeps.

use std::future::Future;
use std::time::Duration;

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_name = setTimeout)]
    fn set_timeout(handler: &js_sys::Function, ms: i32) -> JsTimer;
    type JsTimer;
}

/// Milliseconds since 1970.
pub(crate) fn now_ms() -> f64 {
    #[cfg(target_arch = "wasm32")]
    {
        js_sys::Date::now()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64() * 1000.0).unwrap_or(0.0)
    }
}

/// Resolves after `d`.
pub(crate) async fn sleep(d: Duration) {
    #[cfg(target_arch = "wasm32")]
    {
        let ms = d.as_millis().min(i32::MAX as u128) as i32;
        let promise = js_sys::Promise::new(&mut |resolve, _| {
            let _ = set_timeout(&resolve, ms);
        });
        let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = d;
        std::future::pending::<()>().await
    }
}

/// `job`, or `None` once `d` has passed.
pub(crate) async fn timeout<T>(d: Duration, job: impl Future<Output = T>) -> Option<T> {
    use futures::future::{select, Either};
    let job = std::pin::pin!(job);
    let timer = std::pin::pin!(sleep(d));
    match select(job, timer).await {
        Either::Left((out, _)) => Some(out),
        Either::Right(_) => None,
    }
}
