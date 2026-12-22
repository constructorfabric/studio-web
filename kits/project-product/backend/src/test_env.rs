//! One lock for the process environment: the core's `test_env`, as the
//! product's tests write the variables its settings name (a kit names the
//! ports and external crates only).
//!
//! Several gears resolve their settings through environment variables they
//! name in config, and each has tests that must write one. The environment is
//! per-process, not per-module, so a lock inside each module would not
//! serialise them against each other — and `set_var` racing another thread's
//! `getenv` is exactly what makes it `unsafe`. There is one environment, so
//! there is one lock.
//!
//! Distinct variable names are still worth using on top of this: they keep a
//! failure naming one test instead of leaking into the next.
//!
//! The lock is `tokio`'s rather than `std`'s for one reason: an async test has
//! to hold it *across* the await, because the code under test reads the
//! variable when the future runs, not when it is built. A `std` guard held
//! over an await is both non-`Send` and what `clippy::await_holding_lock`
//! exists to stop.

use tokio::sync::{Mutex, MutexGuard};

static ENV_LOCK: Mutex<()> = Mutex::const_new(());

/// Hold this for as long as a plain `#[test]` reads or writes the environment.
///
/// Panics if called from async code.
pub fn lock() -> MutexGuard<'static, ()> {
    ENV_LOCK.blocking_lock()
}

/// Set a variable, run `body`, and remove the variable again.
pub fn with_var<T>(name: &str, value: &str, body: impl FnOnce() -> T) -> T {
    let _guard = lock();
    // SAFETY: this lock is the only thing in the test binary that touches the
    // environment, so nothing reads it concurrently.
    unsafe { std::env::set_var(name, value) };
    let out = body();
    unsafe { std::env::remove_var(name) };
    out
}
