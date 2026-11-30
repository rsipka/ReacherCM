use std::collections::HashMap;
use std::future::Future;
use std::sync::Mutex;

use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const CANCELLED: &str = "Remote desktop connection cancelled";

/// Tracks preparation before a desktop reaches its protocol manager. More
/// than one panel can be attaching to the same tab while it is starting.
#[derive(Default)]
pub(crate) struct PendingDesktops(Mutex<HashMap<String, HashMap<Uuid, CancellationToken>>>);

impl PendingDesktops {
    pub(crate) fn reserve(&self, id: &str, key: Uuid) {
        self.0
            .lock()
            .unwrap()
            .entry(id.to_owned())
            .or_default()
            .insert(key, CancellationToken::new());
    }

    pub(crate) fn start(&self, id: &str, reservation: Option<Uuid>) -> Result<Attempt<'_>, String> {
        let key = reservation.unwrap_or_else(|| {
            let key = Uuid::new_v4();
            self.reserve(id, key);
            key
        });
        let cancel = self
            .0
            .lock()
            .unwrap()
            .get(id)
            .and_then(|attempts| attempts.get(&key))
            .cloned()
            .ok_or(CANCELLED)?;
        Ok(Attempt {
            pending: self,
            id: id.to_owned(),
            key,
            cancel,
        })
    }

    /// Called while holding the protocol manager lock, to serialize with
    /// the final cancellation check and worker registration.
    pub(crate) fn cancel(&self, id: &str) -> bool {
        let Some(attempts) = self.0.lock().unwrap().remove(id) else {
            return false;
        };
        for cancel in attempts.into_values() {
            cancel.cancel();
        }
        true
    }
}

pub(crate) struct Attempt<'a> {
    pending: &'a PendingDesktops,
    id: String,
    key: Uuid,
    cancel: CancellationToken,
}

impl Attempt<'_> {
    pub(crate) async fn run<T>(
        &self,
        prepare: impl Future<Output = Result<T, String>>,
    ) -> Result<T, String> {
        tokio::select! {
            biased;
            _ = self.cancel.cancelled() => Err(CANCELLED.into()),
            result = prepare => result,
        }
    }

    pub(crate) fn check(&self) -> Result<(), String> {
        if self.cancel.is_cancelled() {
            Err(CANCELLED.into())
        } else {
            Ok(())
        }
    }
}

impl Drop for Attempt<'_> {
    fn drop(&mut self) {
        let mut pending = self.pending.0.lock().unwrap();
        if let std::collections::hash_map::Entry::Occupied(mut entry) =
            pending.entry(std::mem::take(&mut self.id))
        {
            entry.get_mut().remove(&self.key);
            if entry.get().is_empty() {
                entry.remove();
            }
        }
    }
}

#[tauri::command]
pub fn desktop_prepare_connect(
    state: tauri::State<'_, crate::state::AppState>,
    id: String,
    reservation: Uuid,
) {
    state.desktop_connects.reserve(&id, reservation);
}
