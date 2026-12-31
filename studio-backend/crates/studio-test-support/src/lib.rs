//! What the workspace's tests share: a throwaway PostgreSQL ([`pg`]) and the
//! checks of the helpers a kit copies from the core ([`idempotency`],
//! [`assert_plural_rule!`]). A dev-dependency of every crate that uses it;
//! no production build links it.

pub mod idempotency;
pub mod pg;

/// The rule every copy of `plural` holds: "1 file", "0 files", "21 entries",
/// over the integer types the callers pass.
///
/// A macro rather than a function because `plural` is generic over the
/// count: each call below is a different instance of the copy under test.
#[macro_export]
macro_rules! assert_plural_rule {
    ($plural:path) => {{
        assert_eq!($plural(1usize, "file", "files"), "1 file");
        assert_eq!($plural(0u32, "file", "files"), "0 files");
        assert_eq!($plural(21u64, "entry", "entries"), "21 entries");
    }};
}
