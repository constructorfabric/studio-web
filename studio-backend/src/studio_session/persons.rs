//! Who is on a shared session, for the IDE proxy (#1311).
//!
//! A shared session (no owner: the project's people work in one) has one gate
//! token, which every person it is handed to carries, so the session itself
//! cannot tell its people apart. When one of them loses their access, ending
//! the session would throw everybody else out; this module lets the proxy
//! close only that person's connections and refuse them back.
//!
//! - A **person ticket** names the person a shared session's URL was handed to:
//!   `<subject>.<mac>`, the MAC an HMAC-SHA256 under the session's own gate
//!   token. Stateless, so a restarted backend still reads the tickets it
//!   handed out; minted only by an authenticated read of the session by a
//!   person who holds `session.open` in its project
//!   ([`super::service::SessionService::person_ticket`]). The proxy takes it
//!   from `?studio_person=` on the first navigation and keeps it in an
//!   HttpOnly cookie scoped to the session.
//! - The **registry** keeps each open websocket under its session and person,
//!   and the people cut off a session: [`PersonConnections::cut_off`] aborts
//!   their sockets and refuses their tickets on that session until a later
//!   authenticated read hands them a ticket again (their access was given
//!   back). Per process, as the chart runs one replica while sessions are on;
//!   a restart forgets who was cut off, and the proxy's check of the person's
//!   access on each websocket upgrade still refuses them.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use sha2::{Digest, Sha256};
use tokio::task::AbortHandle;
use uuid::Uuid;

/// The query parameter the first navigation carries the ticket in.
pub const TICKET_PARAM: &str = "studio_person";

/// The cookie the proxy keeps the ticket in, one per session.
pub fn cookie_name(session: Uuid) -> String {
    format!("studio_person_{}", session.simple())
}

fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut k = [0u8; BLOCK];
    if key.len() > BLOCK {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(k.map(|b| b ^ 0x36));
    inner.update(message);
    let inner = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(k.map(|b| b ^ 0x5c));
    outer.update(inner);
    outer.finalize().into()
}

fn mac(gate_token: &str, session: Uuid, subject: Uuid) -> String {
    hex::encode(hmac_sha256(
        gate_token.as_bytes(),
        format!("studio-person:{session}:{subject}").as_bytes(),
    ))
}

/// The ticket naming `subject` on `session`, under its gate token.
pub fn mint(gate_token: &str, session: Uuid, subject: Uuid) -> String {
    format!("{subject}.{}", mac(gate_token, session, subject))
}

/// The person `ticket` names on `session`, when it is one minted under its
/// gate token.
pub fn verify(gate_token: &str, session: Uuid, ticket: &str) -> Option<Uuid> {
    if gate_token.is_empty() {
        return None;
    }
    let (subject, said) = ticket.split_once('.')?;
    let subject = Uuid::parse_str(subject).ok()?;
    let expected = mac(gate_token, session, subject);
    // Constant time over the hex digits: a MAC compared byte by byte early
    // out tells a guesser how much of it was right.
    let same = said.len() == expected.len()
        && said
            .bytes()
            .zip(expected.bytes())
            .fold(0u8, |acc, (a, b)| acc | (a ^ b))
            == 0;
    same.then_some(subject)
}

/// The ticket a request carries for `session`: `?studio_person=` first (the
/// first navigation), then the session's cookie. The flag says it came from
/// the query, which the proxy then turns into the cookie.
pub fn carried(
    session: Uuid,
    query: Option<&str>,
    headers: &axum::http::HeaderMap,
) -> Option<(String, bool)> {
    if let Some(query) = query {
        for pair in query.split('&') {
            if let Some(value) = pair
                .strip_prefix(TICKET_PARAM)
                .and_then(|r| r.strip_prefix('='))
            {
                return Some((value.to_owned(), true));
            }
        }
    }
    let name = cookie_name(session);
    headers
        .get_all(axum::http::header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|c| c.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| (v.to_owned(), false))
}

/// `query` without the ticket, for the session's own gate.
pub fn without_ticket(query: &str) -> String {
    query
        .split('&')
        .filter(|p| !p.starts_with(&format!("{TICKET_PARAM}=")))
        .collect::<Vec<_>>()
        .join("&")
}

/// The open websockets of shared sessions, by session and person, and the
/// people cut off each session.
#[derive(Default)]
pub struct PersonConnections {
    next: AtomicU64,
    open: Mutex<HashMap<(Uuid, Uuid), HashMap<u64, AbortHandle>>>,
    cut: Mutex<HashSet<(Uuid, Uuid)>>,
}

impl PersonConnections {
    /// A number for a connection about to open.
    pub fn next_id(&self) -> u64 {
        self.next.fetch_add(1, Ordering::Relaxed)
    }

    /// `person`'s connection `conn` to `session` is open; `abort` closes it.
    pub fn connected(&self, session: Uuid, person: Uuid, conn: u64, abort: AbortHandle) {
        if abort.is_finished() {
            return;
        }
        if let Ok(mut open) = self.open.lock() {
            open.entry((session, person))
                .or_default()
                .insert(conn, abort);
        }
    }

    /// Connection `conn` closed.
    pub fn disconnected(&self, session: Uuid, person: Uuid, conn: u64) {
        if let Ok(mut open) = self.open.lock()
            && let Some(conns) = open.get_mut(&(session, person))
        {
            conns.remove(&conn);
            if conns.is_empty() {
                open.remove(&(session, person));
            }
        }
    }

    /// Is `person` cut off `session`?
    pub fn is_cut_off(&self, session: Uuid, person: Uuid) -> bool {
        self.cut
            .lock()
            .map(|cut| cut.contains(&(session, person)))
            .unwrap_or(true)
    }

    /// `person` may be on `session` again: an authenticated read handed
    /// them a ticket after checking their access.
    pub fn admit(&self, session: Uuid, person: Uuid) {
        if let Ok(mut cut) = self.cut.lock() {
            cut.remove(&(session, person));
        }
    }

    /// Cut `people` off `session`: their open websockets close and their
    /// tickets are refused there. Answers how many connections closed.
    pub fn cut_off(&self, session: Uuid, people: &[Uuid]) -> usize {
        if let Ok(mut cut) = self.cut.lock() {
            cut.extend(people.iter().map(|p| (session, *p)));
        }
        let mut closed = 0;
        if let Ok(mut open) = self.open.lock() {
            for person in people {
                if let Some(conns) = open.remove(&(session, *person)) {
                    for abort in conns.into_values() {
                        abort.abort();
                        closed += 1;
                    }
                }
            }
        }
        closed
    }

    /// Forget `session`: it ended.
    pub fn forget(&self, session: Uuid) {
        if let Ok(mut open) = self.open.lock() {
            open.retain(|(s, _), _| *s != session);
        }
        if let Ok(mut cut) = self.cut.lock() {
            cut.retain(|(s, _)| *s != session);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ticket_names_its_person_on_its_session_only() {
        let session = Uuid::from_u128(1);
        let person = Uuid::from_u128(2);
        let ticket = mint("gate", session, person);
        assert_eq!(verify("gate", session, &ticket), Some(person));
        assert_eq!(verify("other", session, &ticket), None);
        assert_eq!(verify("gate", Uuid::from_u128(3), &ticket), None);
        assert_eq!(verify("", session, &ticket), None);
        let forged = format!(
            "{}.{}",
            Uuid::from_u128(4),
            ticket.split_once('.').unwrap().1
        );
        assert_eq!(verify("gate", session, &forged), None);
    }

    #[test]
    fn the_ticket_comes_from_the_query_then_the_cookie() {
        let session = Uuid::from_u128(1);
        let mut headers = axum::http::HeaderMap::new();
        headers.insert(
            axum::http::header::COOKIE,
            format!("a=b; {}=fromcookie", cookie_name(session))
                .parse()
                .unwrap(),
        );
        assert_eq!(
            carried(session, Some("token=t&studio_person=q"), &headers),
            Some(("q".to_owned(), true))
        );
        assert_eq!(
            carried(session, Some("token=t"), &headers),
            Some(("fromcookie".to_owned(), false))
        );
        assert_eq!(without_ticket("token=t&studio_person=q"), "token=t");
    }

    #[test]
    fn a_person_cut_off_is_refused_until_admitted() {
        let reg = PersonConnections::default();
        let (s, p) = (Uuid::from_u128(1), Uuid::from_u128(2));
        assert!(!reg.is_cut_off(s, p));
        reg.cut_off(s, &[p]);
        assert!(reg.is_cut_off(s, p));
        reg.admit(s, p);
        assert!(!reg.is_cut_off(s, p));
    }
}
