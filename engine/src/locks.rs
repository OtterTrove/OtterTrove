//! In-process execution exclusion. SQLite reservations cover output path ownership.
use std::{
    collections::HashMap,
    sync::{Arc, Weak},
};
use tokio::sync::{Mutex, OwnedMutexGuard};

#[derive(Default)]
pub struct ExecutionLocks(Mutex<HashMap<String, Weak<Mutex<()>>>>);

impl ExecutionLocks {
    pub async fn lock(&self, key: &str) -> OwnedMutexGuard<()> {
        let mutex = {
            let mut locks = self.0.lock().await;
            locks.retain(|_, value| value.strong_count() > 0);
            let mutex = locks
                .get(key)
                .and_then(Weak::upgrade)
                .unwrap_or_else(|| Arc::new(Mutex::new(())));
            locks.insert(key.to_owned(), Arc::downgrade(&mutex));
            mutex
        };
        mutex.lock_owned().await
    }
}
