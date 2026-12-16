//! One lock for the process environment in this crate's tests: the process
//! has one environment, so the lock has to be one too.

use std::sync::Mutex;

static ENV_LOCK: Mutex<()> = Mutex::new(());

/// Set a variable, run `body`, and remove the variable again.
pub(crate) fn with_var<T>(name: &str, value: &str, body: impl FnOnce() -> T) -> T {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: this lock is the only thing in the test binary that touches the
    // environment, so nothing reads it concurrently.
    unsafe { std::env::set_var(name, value) };
    let out = body();
    unsafe { std::env::remove_var(name) };
    out
}
