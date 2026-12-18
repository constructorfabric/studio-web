//! The People page's Insight figures: pull requests authored and reviews
//! given, per git login and repository, over a window of days.
//!
//! The statements are made here, from logins the organization's members
//! confirmed (`access::Access::member_logins`), so the page asks for its
//! figures without holding the right to run a statement of its own.

/// The window asked about when the caller names none, in days.
pub const DEFAULT_DAYS: u32 = 90;
/// The longest window, in days.
pub const MAX_DAYS: u32 = 365;
/// The most logins one request names.
pub const MAX_LOGINS: usize = 500;

/// A login the statement may name: a letter or digit, then letters, digits,
/// `.`, `_` and `-`, at most 100 in all, lower case. Anything else is left
/// out rather than escaped.
fn safe_login(login: &str) -> bool {
    let b = login.as_bytes();
    !b.is_empty()
        && b.len() <= 100
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter().all(|c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'.' | b'_' | b'-')
        })
}

/// The two statements for `logins` over `days`: `(authored, reviewed)`.
/// `None` when no login is one the statement may name.
pub fn statements(logins: &[String], days: Option<u32>) -> Option<(String, String)> {
    let mut safe: Vec<String> = logins
        .iter()
        .map(|l| l.trim().to_lowercase())
        .filter(|l| safe_login(l))
        .collect();
    safe.sort();
    safe.dedup();
    if safe.is_empty() {
        return None;
    }
    let list = safe
        .iter()
        .map(|l| format!("'{l}'"))
        .collect::<Vec<_>>()
        .join(", ");
    let window = days.unwrap_or(DEFAULT_DAYS).clamp(1, MAX_DAYS);
    let authored = format!(
        "SELECT lower(author_name) AS login, lower(concat(project_key, '/', repo_slug)) AS repo, \
         count() AS prs, countIf(state_norm = 'merged') AS merged, toString(max(created_on)) AS last \
         FROM silver.fct_git_pr WHERE lower(author_name) IN ({list}) \
         AND created_on >= now() - INTERVAL {window} DAY GROUP BY login, repo"
    );
    let reviewed = format!(
        "SELECT lower(reviewer_name) AS login, lower(concat(project_key, '/', repo_slug)) AS repo, \
         count() AS reviews, toString(max(reviewed_at)) AS last \
         FROM silver.fct_git_review WHERE lower(reviewer_name) IN ({list}) \
         AND reviewed_at >= now() - INTERVAL {window} DAY GROUP BY login, repo"
    );
    Some((authored, reviewed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_safe_logins_are_named_each_once() {
        let logins = vec![
            "Ann".to_owned(),
            "ann".to_owned(),
            "bob-1".to_owned(),
            "x'); DROP TABLE t; --".to_owned(),
            "-lead".to_owned(),
            String::new(),
        ];
        let (authored, reviewed) = statements(&logins, None).unwrap();
        assert!(authored.contains("IN ('ann', 'bob-1')"), "{authored}");
        assert!(reviewed.contains("IN ('ann', 'bob-1')"), "{reviewed}");
        assert!(!authored.contains("DROP"));
        assert!(authored.contains("INTERVAL 90 DAY"));
        assert!(authored.starts_with("SELECT ") && reviewed.starts_with("SELECT "));
    }

    #[test]
    fn the_window_is_kept_within_a_year() {
        let one = vec!["ann".to_owned()];
        assert!(
            statements(&one, Some(0))
                .unwrap()
                .0
                .contains("INTERVAL 1 DAY")
        );
        assert!(
            statements(&one, Some(10_000))
                .unwrap()
                .0
                .contains("INTERVAL 365 DAY")
        );
    }

    #[test]
    fn no_safe_login_is_no_statement() {
        assert!(statements(&[], None).is_none());
        assert!(statements(&["'".to_owned()], None).is_none());
    }
}
