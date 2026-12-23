//! Which IDE sessions have a browser on them, as the session proxy sees it.
//!
//! A Kubernetes session is reached only through [`super::proxy`]: every page,
//! asset, socket.io poll and websocket of its IDE passes through this process.
//! The chart runs one backend replica while sessions are on, so the proxy sees
//! all of a session's browser traffic, and that is what the reaper asks before
//! it stops a session for being idle (`SessionService::reap_expired`).
//!
//! What the proxy cannot see it does not claim. A Docker session is opened by
//! the browser directly, and right after this process starts it has seen
//! nothing yet: both read as [`Presence::Unknown`], which never stops a
//! session on its own.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use uuid::Uuid;

/// What the proxy knows of one session's browsers at a moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presence {
    /// A websocket is open through the proxy, or a request passed within the
    /// window asked about.
    Attached,
    /// Nothing passed for the whole window, and the proxy has been watching
    /// for at least that long: no browser has the IDE open.
    Away,
    /// The proxy has not been up long enough to tell.
    Unknown,
}

#[derive(Debug, Default, Clone, Copy)]
struct Seen {
    /// Upgraded connections (the IDE's websocket) open right now.
    open: usize,
    /// When a request or a websocket last passed, epoch seconds.
    last: u64,
}

/// The proxy's record of browser traffic, per session id.
#[derive(Debug)]
pub struct BrowserPresence {
    /// When this process started watching, epoch seconds.
    since: AtomicU64,
    seen: Mutex<HashMap<Uuid, Seen>>,
}

impl BrowserPresence {
    /// A record that starts watching at `since` (epoch seconds).
    pub fn since(since: u64) -> Self {
        Self {
            since: AtomicU64::new(since),
            seen: Mutex::new(HashMap::new()),
        }
    }

    fn with<R>(&self, f: impl FnOnce(&mut HashMap<Uuid, Seen>) -> R) -> R {
        f(&mut self.seen.lock().unwrap_or_else(PoisonError::into_inner))
    }

    pub fn last_seen(&self, id: Uuid) -> Option<u64> {
        self.with(|seen| seen.get(&id).map(|entry| entry.last))
    }

    /// A request for session `id` passed at `now`.
    pub fn touch(&self, id: Uuid, now: u64) {
        self.with(|seen| {
            let entry = seen.entry(id).or_default();
            entry.last = entry.last.max(now);
        });
    }

    /// A websocket for session `id` opened at `now`; it counts as attached
    /// until the returned guard is dropped.
    pub fn attach(self: &Arc<Self>, id: Uuid, now: u64) -> Attached {
        self.with(|seen| {
            let entry = seen.entry(id).or_default();
            entry.open += 1;
            entry.last = entry.last.max(now);
        });
        Attached {
            presence: Arc::clone(self),
            id,
        }
    }

    fn detach(&self, id: Uuid, now: u64) {
        self.with(|seen| {
            if let Some(entry) = seen.get_mut(&id) {
                entry.open = entry.open.saturating_sub(1);
                entry.last = entry.last.max(now);
            }
        });
    }

    /// Whether a browser has had session `id` open within `window` seconds
    /// before `now`.
    pub fn presence(&self, id: Uuid, now: u64, window: u64) -> Presence {
        let recent = now.saturating_sub(window);
        let seen = self.with(|seen| seen.get(&id).copied());
        match seen {
            Some(s) if s.open > 0 || s.last > recent => Presence::Attached,
            _ if self.since.load(Ordering::Relaxed) <= recent => Presence::Away,
            _ => Presence::Unknown,
        }
    }

    /// Pretend the proxy started watching at `since`, for a reaper test.
    #[cfg(test)]
    pub fn backdate(&self, since: u64) {
        self.since.store(since, Ordering::Relaxed);
    }

    /// Drop what is known of session `id` (it was stopped).
    pub fn forget(&self, id: Uuid) {
        self.with(|seen| {
            if seen.get(&id).is_some_and(|s| s.open == 0) {
                seen.remove(&id);
            }
        });
    }
}

/// One open websocket of a session; detaches on drop.
#[derive(Debug)]
pub struct Attached {
    presence: Arc<BrowserPresence>,
    id: Uuid,
}

impl Drop for Attached {
    fn drop(&mut self) {
        self.presence.detach(self.id, super::service::now_secs());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: Uuid = Uuid::from_u128(0x5E55);
    const WINDOW: u64 = 900;

    #[test]
    fn nothing_seen_is_unknown_until_the_proxy_has_watched_a_whole_window() {
        let presence = BrowserPresence::since(10_000);
        assert_eq!(
            presence.presence(ID, 10_000 + WINDOW - 1, WINDOW),
            Presence::Unknown
        );
        assert_eq!(
            presence.presence(ID, 10_000 + WINDOW, WINDOW),
            Presence::Away
        );
    }

    #[test]
    fn a_recent_request_is_attached_and_an_old_one_away() {
        let presence = BrowserPresence::since(0);
        presence.touch(ID, 50_000);
        assert_eq!(
            presence.presence(ID, 50_000 + WINDOW - 1, WINDOW),
            Presence::Attached
        );
        assert_eq!(
            presence.presence(ID, 50_000 + WINDOW, WINDOW),
            Presence::Away
        );
    }

    #[test]
    fn an_open_websocket_is_attached_however_quiet_until_it_closes() {
        let presence = Arc::new(BrowserPresence::since(0));
        let socket = presence.attach(ID, 1_000);
        let second = presence.attach(ID, 1_000);
        assert_eq!(presence.presence(ID, 1_000_000, WINDOW), Presence::Attached);
        drop(second);
        assert_eq!(presence.presence(ID, 1_000_000, WINDOW), Presence::Attached);
        presence.forget(ID);
        assert_eq!(
            presence.presence(ID, 1_000_000, WINDOW),
            Presence::Attached,
            "a session with a socket open is not forgotten"
        );
        drop(socket);
        // Closed now (the drop stamps the real clock): attached for one more window.
        let closed = super::super::service::now_secs();
        assert_eq!(presence.presence(ID, closed, WINDOW), Presence::Attached);
        assert_eq!(
            presence.presence(ID, closed + WINDOW, WINDOW),
            Presence::Away
        );
    }

    #[test]
    fn sessions_are_kept_apart() {
        let presence = BrowserPresence::since(0);
        presence.touch(ID, 5_000);
        let other = Uuid::from_u128(0x07E2);
        assert_eq!(presence.presence(other, 5_000, WINDOW), Presence::Away);
    }
}
