//! The refs a project's build can take: the branches of its repository as
//! the server's checkout last fetched them, newest first, and the one
//! Releases proposes -- the branch the IDE last pushed, else the base.
//!
//! Read from the checkout (`ProjectCheckout`). Its branch list is kept up
//! to the provider's heads cheaply, without a sync: a push through Studio's
//! git proxy refreshes it in the background, and `?fetch=true` refreshes it
//! before the read (`git_checkout::refresh_branch_heads`), at most
//! [`FETCH_TIMEOUT`]; a refresh that fails answers the list as it was, with
//! [`BuildRefs::fetch_warning`] saying why.

use crate::connectors::sdk::git_checkout::RemoteBranch;

/// What `GET /project-build/refs` answers, before it is a DTO.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildRefs {
    /// `owner/name`.
    pub repository: String,
    /// The branch a build takes when none is asked for.
    pub base_branch: String,
    /// The ref Releases proposes ([`suggested_ref`]).
    pub suggested: String,
    /// The checkout has been synced: without one, `branches` is empty and
    /// `suggested` the base branch.
    pub synced: bool,
    /// Newest tip first, at most [`MAX_BRANCHES`].
    pub branches: Vec<RemoteBranch>,
    /// How many the checkout holds, before the cut.
    pub total: usize,
    /// The project's other repositories, each with its own refs: what an
    /// own build of several repositories (ADR-0054 §7) can take from each.
    /// Empty for a project of one repository.
    pub others: Vec<BuildRefs>,
    /// The branches were asked to be fetched first and could not be: why.
    /// The list is then the checkout's as it was.
    pub fetch_warning: Option<String>,
}

/// The longest a read waits for the provider's branch heads.
pub const FETCH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

/// What a reader is told when `repository`'s branches could not be fetched
/// (`error`), or not within [`FETCH_TIMEOUT`] (`None`).
pub fn fetch_warning(repository: &str, error: Option<&str>) -> String {
    let why = match error.map(str::trim).filter(|e| !e.is_empty()) {
        Some(error) => error.chars().take(300).collect::<String>(),
        None => format!("no answer within {} s", FETCH_TIMEOUT.as_secs()),
    };
    format!(
        "the branches of {repository} could not be fetched ({why});          they are listed as the server last had them"
    )
}

/// The most branches answered: a repository with hundreds lists its newest.
pub const MAX_BRANCHES: usize = 100;

/// The ref a build is proposed to take. The branch the checkout has checked
/// out, when that is not the base and was pushed (the IDE works in the same
/// checkout where it shares the server's); else the branch whose tip is
/// newest, when that is not the base -- the one last pushed; else the base.
/// A `product/…` branch is Studio's save of a description, never somebody's
/// code, and is not proposed.
pub fn suggested_ref(base: &str, head: Option<&str>, branches: &[RemoteBranch]) -> String {
    let proposable = |name: &str| name != base && !super::build::is_product_branch(name);
    if let Some(head) = head.map(str::trim).filter(|h| proposable(h))
        && branches.iter().any(|b| b.name == head)
    {
        return head.to_owned();
    }
    match branches.first() {
        Some(newest) if proposable(newest.name.as_str()) => newest.name.clone(),
        _ => base.to_owned(),
    }
}

/// [`BuildRefs`] out of what the checkout said: at most [`MAX_BRANCHES`],
/// newest first as read.
pub fn build_refs(
    repository: String,
    base_branch: String,
    read: Option<(Vec<RemoteBranch>, Option<String>)>,
) -> BuildRefs {
    let synced = read.is_some();
    let (mut branches, head) = read.unwrap_or_default();
    let suggested = suggested_ref(&base_branch, head.as_deref(), &branches);
    let total = branches.len();
    branches.truncate(MAX_BRANCHES);
    BuildRefs {
        total,
        repository,
        base_branch,
        suggested,
        synced,
        branches,
        others: Vec::new(),
        fetch_warning: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn branch(name: &str) -> RemoteBranch {
        RemoteBranch {
            name: name.into(),
            commit: "a".repeat(40),
            committed_at: None,
            subject: None,
        }
    }

    #[test]
    fn the_newest_pushed_branch_is_proposed() {
        let b = [branch("feature/x"), branch("main")];
        assert_eq!(suggested_ref("main", Some("main"), &b), "feature/x");
    }

    #[test]
    fn the_branch_the_ide_works_on_is_proposed_when_it_was_pushed() {
        let b = [branch("feature/y"), branch("feature/x"), branch("main")];
        assert_eq!(suggested_ref("main", Some("feature/x"), &b), "feature/x");
        // Committed but never pushed: no build could clone it.
        assert_eq!(suggested_ref("main", Some("local-only"), &b), "feature/y");
    }

    #[test]
    fn the_base_branch_is_proposed_when_nothing_newer_was_pushed() {
        assert_eq!(suggested_ref("main", None, &[]), "main");
        assert_eq!(
            suggested_ref("main", None, &[branch("main"), branch("old")]),
            "main"
        );
        // Studio's save of a description is no code to build.
        assert_eq!(
            suggested_ref("main", None, &[branch("product/shop-1a2b"), branch("main")]),
            "main"
        );
    }

    #[test]
    fn an_unsynced_checkout_answers_the_base_branch() {
        let r = build_refs("acme/shop".into(), "main".into(), None);
        assert!(!r.synced);
        assert!(r.branches.is_empty());
        assert_eq!(r.suggested, "main");
    }

    #[test]
    fn at_most_the_newest_branches_are_answered() {
        let many: Vec<_> = (0..MAX_BRANCHES + 5)
            .map(|i| branch(&format!("b{i}")))
            .collect();
        let r = build_refs("acme/shop".into(), "main".into(), Some((many, None)));
        assert_eq!(r.branches.len(), MAX_BRANCHES);
        assert_eq!(r.branches[0].name, "b0");
        assert_eq!(r.suggested, "b0");
    }

    #[test]
    fn a_failed_fetch_says_which_repository_and_why() {
        let w = fetch_warning(
            "acme/shop",
            Some(
                "git ls-remote failed: denied
",
            ),
        );
        assert!(w.contains("acme/shop"), "{w}");
        assert!(w.contains("git ls-remote failed: denied)"), "{w}");
        assert!(w.contains("as the server last had them"), "{w}");
        let w = fetch_warning("acme/shop", None);
        assert!(w.contains("no answer within 20 s"), "{w}");
        let long = "x".repeat(1000);
        assert!(fetch_warning("a/b", Some(&long)).len() < 500);
    }
}
