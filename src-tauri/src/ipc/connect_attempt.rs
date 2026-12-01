use std::collections::HashMap;
use std::future::Future;
use std::sync::Mutex;

use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const CANCELLED: &str = "Connection cancelled";

/// Keep independently managed connections with the same ID separate.
#[derive(Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ConnectKind {
    S3,
    Mqtt,
    Bmc,
    Proxmox,
    Telnet,
    Serial,
    Freerdp,
    Db,
    Containers,
    Tunnel,
}

impl ConnectKind {
    pub(crate) fn key(self, id: &str) -> String {
        format!("{}:{id}", self as u8)
    }
}

/// Tracks connection setup before it reaches its protocol manager. A tab
/// can have multiple reservations when a panel reattaches during setup.
#[derive(Default)]
pub(crate) struct PendingConnections(Mutex<HashMap<String, HashMap<Uuid, CancellationToken>>>);

impl PendingConnections {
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

    /// Serialize with registrations made by Attempt::complete. Managers
    /// that register under their own lock also take that lock to cancel.
    pub(crate) fn cancel(&self, id: &str) -> bool {
        let mut pending = self.0.lock().unwrap();
        let Some(attempts) = pending.remove(id) else {
            return false;
        };
        for cancel in attempts.into_values() {
            cancel.cancel();
        }
        true
    }
    /// Withdraw one reservation without disturbing another caller for the
    /// same saved connection.
    pub(crate) fn cancel_one(&self, id: &str, key: Uuid) {
        let mut pending = self.0.lock().unwrap();
        if let Some(attempts) = pending.get_mut(id) {
            if let Some(cancel) = attempts.remove(&key) {
                cancel.cancel();
            }
            if attempts.is_empty() {
                pending.remove(id);
            }
        }
    }
}

pub(crate) struct Attempt<'a> {
    pending: &'a PendingConnections,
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

    /// Register synchronously, before a competing cancellation can check
    /// for the newly opened connection.
    pub(crate) fn complete<T>(&self, register: impl FnOnce() -> T) -> Result<T, String> {
        let _pending = self.pending.0.lock().unwrap();
        self.check()?;
        Ok(register())
    }

    pub(crate) fn cancellation_token(&self) -> CancellationToken {
        self.cancel.clone()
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

#[tauri::command]
pub fn prepare_connection(
    state: tauri::State<'_, crate::state::AppState>,
    kind: ConnectKind,
    id: String,
    reservation: Uuid,
) {
    state.pending_connects.reserve(&kind.key(&id), reservation);
}

#[tauri::command]
pub fn cancel_connection(
    state: tauri::State<'_, crate::state::AppState>,
    kind: ConnectKind,
    id: String,
    reservation: Uuid,
) {
    state
        .pending_connects
        .cancel_one(&kind.key(&id), reservation);
}

#[cfg(test)]
mod cancellation_tests {
    use super::*;

    #[tokio::test]
    async fn cancelling_one_reservation_leaves_the_other_attempt_available() {
        let pending = PendingConnections::default();
        let containers = ConnectKind::Containers.key("saved");
        let databases = ConnectKind::Db.key("saved");
        let abandoned = Uuid::new_v4();
        let retry = Uuid::new_v4();
        pending.reserve(&containers, abandoned);
        pending.reserve(&containers, retry);
        pending.reserve(&databases, abandoned);

        let attempt = pending.start(&containers, Some(abandoned)).unwrap();
        pending.cancel_one(&containers, abandoned);
        assert!(attempt
            .run(std::future::pending::<Result<(), String>>())
            .await
            .is_err());
        assert!(attempt.complete(|| ()).is_err());
        assert!(pending.start(&containers, Some(abandoned)).is_err());

        let retry = pending.start(&containers, Some(retry)).unwrap();
        assert_eq!(retry.complete(|| 42).unwrap(), 42);
        assert!(pending.start(&databases, Some(abandoned)).is_ok());
    }
}
