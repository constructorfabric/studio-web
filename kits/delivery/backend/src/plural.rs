//! The core's `plural`, as this kit's crate needs it.
//!
//! A count with its noun, for the sentences a person reads: "1 document",
//! "2 documents" — never "document(s)".

use std::fmt::Display;

/// `n` and `one` when `n` is 1, else `n` and `many`.
pub fn plural<N: Copy + Display + PartialEq + From<u8>>(n: N, one: &str, many: &str) -> String {
    format!("{n} {}", if n == N::from(1) { one } else { many })
}

#[cfg(test)]
mod tests {
    use super::plural;

    /// The core's rule, checked by the workspace's shared helper.
    #[test]
    fn one_takes_the_singular_and_every_other_count_the_plural() {
        studio_test_support::assert_plural_rule!(plural);
    }
}
