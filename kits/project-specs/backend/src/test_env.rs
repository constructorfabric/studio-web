//! One lock for the process environment in this crate's tests: the process
//! has one environment, so the lock has to be one too.

use std::sync::{Mutex, MutexGuard};

static ENV_LOCK: Mutex<()> = Mutex::new(());

/// Hold this for as long as a test reads or writes the environment.
pub(crate) fn lock() -> MutexGuard<'static, ()> {
    ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}
