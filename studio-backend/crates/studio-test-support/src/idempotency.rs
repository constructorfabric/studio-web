//! The `Idempotency-Key` rule, checked once for every kit's copy of the
//! core's `idempotency` module: each copy hands its header reader here.

use http::{HeaderMap, HeaderValue};

/// The header name, as every copy spells it.
const HEADER: &str = "Idempotency-Key";

fn with(values: &[&str]) -> HeaderMap {
    let mut headers = HeaderMap::new();
    for value in values {
        headers.append(HEADER, HeaderValue::from_str(value).unwrap());
    }
    headers
}

/// Hold `parse` (a copy's reader without its error type) to the rule:
/// absent is no key; a key is trimmed; the name is case-insensitive; empty,
/// longer than `max_len`, spaced, non-ASCII or repeated is refused.
pub fn assert_key_rule(
    parse: impl Fn(&HeaderMap) -> Result<Option<String>, &'static str>,
    max_len: usize,
) {
    // Absent is no key.
    assert_eq!(parse(&HeaderMap::new()), Ok(None));
    // A key is trimmed.
    assert_eq!(
        parse(&with(&["  3f2c9a1e-0b7d-4c1a-9e55-1d2f3a4b5c6d "])),
        Ok(Some("3f2c9a1e-0b7d-4c1a-9e55-1d2f3a4b5c6d".to_owned()))
    );
    // The name is case-insensitive.
    let mut headers = HeaderMap::new();
    headers.insert("idempotency-key", HeaderValue::from_static("abc"));
    assert_eq!(parse(&headers), Ok(Some("abc".to_owned())));
    // Empty is refused.
    assert!(parse(&with(&["   "])).is_err(), "an empty key");
    // The length is bounded.
    assert!(
        parse(&with(&[&"k".repeat(max_len)])).is_ok(),
        "{max_len} characters"
    );
    assert!(
        parse(&with(&[&"k".repeat(max_len + 1)])).is_err(),
        "{} characters",
        max_len + 1
    );
    // Spaces and non-ASCII are refused.
    assert!(parse(&with(&["a b"])).is_err(), "a key with a space");
    let mut headers = HeaderMap::new();
    headers.insert(HEADER, HeaderValue::from_bytes("ключ".as_bytes()).unwrap());
    assert!(parse(&headers).is_err(), "a non-ASCII key");
    // A repeated header is refused.
    assert!(parse(&with(&["a", "b"])).is_err(), "a repeated header");
}

/// A header map carrying `values` under the header, for a copy's own checks
/// of what wraps the reader.
pub fn headers_with(values: &[&str]) -> HeaderMap {
    with(values)
}
