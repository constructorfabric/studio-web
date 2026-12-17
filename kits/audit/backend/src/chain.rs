//! The hash chain (ADR-0092 D8): each organization's events carry a gapless
//! `seq` and `hash = SHA-256(previous hash ‖ the event's canonical JSON)`.
//!
//! The canonical JSON is the event as kept (its fields, `organization`,
//! `person` and `seq`; never `hash`), objects' keys sorted, no whitespace.
//! It is computed again from the stored row when a chain is verified (step 6
//! of §3.26), so nothing here may depend on the order a map was built in.

use serde_json::Value;
use sha2::{Digest, Sha256};

/// The hash an organization's first event follows.
pub const GENESIS: &str = "";

/// `value` as canonical JSON: keys sorted at every depth, no whitespace,
/// strings and numbers as `serde_json` writes them.
pub fn canonical(value: &Value) -> String {
    let mut out = String::new();
    write(value, &mut out);
    out
}

fn write(value: &Value, out: &mut String) {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (i, key) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String(key.clone()).to_string());
                out.push(':');
                write(&map[key], out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write(item, out);
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

/// The hash of `record`, following `previous`.
pub fn link(previous: &str, record: &Value) -> String {
    let mut hasher = Sha256::new();
    hasher.update(previous.as_bytes());
    hasher.update(canonical(record).as_bytes());
    hex::encode(hasher.finalize())
}

/// The first `seq` of `records` (each with its stored `hash`, oldest first)
/// whose hash does not follow from the one before it, starting from
/// `previous`: what verifying a chain names. `None` when the chain holds.
pub fn first_break<'a>(
    previous: &str,
    records: impl IntoIterator<Item = (i64, &'a str, &'a Value)>,
) -> Option<i64> {
    let mut previous = previous.to_owned();
    for (seq, hash, record) in records {
        if link(&previous, record) != hash {
            return Some(seq);
        }
        hash.clone_into(&mut previous);
    }
    None
}

/// `value` without NUL characters in its strings, keys included: a
/// PostgreSQL `jsonb` refuses `\u0000`, and one such event would stop every
/// batch it is in.
pub fn without_nul(value: Value) -> Value {
    match value {
        Value::String(s) if s.contains('\0') => Value::String(s.replace('\0', "")),
        Value::Array(items) => Value::Array(items.into_iter().map(without_nul).collect()),
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(k, v)| (k.replace('\0', ""), without_nul(v)))
                .collect(),
        ),
        other => other,
    }
}

#[cfg(test)]
#[path = "chain_tests.rs"]
mod tests;
