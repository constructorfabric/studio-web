use uuid::Uuid;

use super::{repository_key, vendor_revisions};
use crate::share::{
    CopiedPart, Ledger, PartKind, PartState, ProjectShare, ShareVersion, VersionState,
};

const VENDOR: Uuid = Uuid::from_u128(0x7e);
const COMPANY: Uuid = Uuid::from_u128(0xc0);
const WORKSPACE: Uuid = Uuid::from_u128(0x3a);
const OTHER: Uuid = Uuid::from_u128(0x3b);
const URL: &str = "https://git.example/acme/app.git";

fn part(
    state: PartState,
    commit: &str,
    clone_url: Option<&str>,
    target: Option<&str>,
) -> CopiedPart {
    CopiedPart {
        kind: Some(PartKind::Repository),
        state: Some(state),
        commit: Some(commit.to_owned()),
        clone_url: clone_url.map(str::to_owned),
        target_repository: target.map(str::to_owned),
        ..CopiedPart::default()
    }
}

fn version(number: u32, parts: Vec<CopiedPart>) -> ShareVersion {
    ShareVersion {
        number,
        state: VersionState::Published,
        created_at: "2026-12-24T00:00:00Z".to_owned(),
        created_by: Uuid::from_u128(7),
        finished_at: None,
        parts,
        error: None,
    }
}

fn share(id: u128, workspace: Uuid, versions: Vec<ShareVersion>) -> ProjectShare {
    let mut s = ProjectShare::invite(
        Uuid::from_u128(id),
        VENDOR,
        Uuid::from_u128(0x7e1),
        COMPANY,
        Vec::new(),
        Uuid::from_u128(7),
        "2026-12-24T00:00:00Z",
    );
    s.accept(Uuid::from_u128(0xc1), "2026-12-24T00:00:00Z")
        .unwrap();
    s.company_workspace_id = Some(workspace);
    s.versions = versions;
    s
}

/// One repository, whatever way its address is written.
#[test]
fn a_repository_is_the_same_without_scheme_credentials_case_or_git() {
    assert_eq!(
        repository_key("https://bot@Git.Example/Acme/App.git/"),
        "git.example/acme/app"
    );
    assert_eq!(
        repository_key("git.example/acme/app"),
        "git.example/acme/app"
    );
}

/// The session opening the copy is told the copies' commits, newest version
/// first, once each; nothing of another repository, another workspace, a
/// failed copy or a value that is not a commit id.
#[test]
fn the_session_is_told_the_commits_of_its_repository_s_copies() {
    let ledger = Ledger {
        given: vec![
            share(
                1,
                WORKSPACE,
                vec![
                    version(
                        1,
                        vec![part(PartState::Copied, "aaaaaaa1", Some(URL), None)],
                    ),
                    version(
                        2,
                        vec![
                            part(PartState::Copied, "BBBBBBB2", None, Some("acme/app")),
                            part(
                                PartState::Copied,
                                "ccccccc3",
                                Some("https://git.example/acme/other.git"),
                                None,
                            ),
                            part(PartState::Failed, "ddddddd4", Some(URL), None),
                            part(PartState::Copied, "x; rm -rf", Some(URL), None),
                        ],
                    ),
                    version(
                        3,
                        vec![part(PartState::Copied, "aaaaaaa1", Some(URL), None)],
                    ),
                ],
            ),
            share(
                2,
                OTHER,
                vec![version(
                    1,
                    vec![part(PartState::Copied, "eeeeeee5", Some(URL), None)],
                )],
            ),
        ],
        received: Vec::new(),
    };
    assert_eq!(
        vendor_revisions(
            &ledger,
            WORKSPACE,
            &["https://git.example/Acme/App".to_owned()]
        ),
        ["aaaaaaa1", "bbbbbbb2"]
    );
    assert!(
        vendor_revisions(
            &ledger,
            WORKSPACE,
            &["https://git.example/acme/elsewhere".to_owned()]
        )
        .is_empty()
    );
    assert!(vendor_revisions(&ledger, Uuid::from_u128(0x99), &[URL.to_owned()]).is_empty());
}

/// A session whose sources are several repositories is told the copies' commits
/// of any of them, newest version first, once each (#1333); a repository it
/// does not open adds nothing.
#[test]
fn the_session_is_told_the_commits_of_every_repository_it_opens() {
    let other = "https://git.example/acme/other.git";
    let ledger = Ledger {
        given: vec![share(
            1,
            WORKSPACE,
            vec![
                version(
                    1,
                    vec![part(PartState::Copied, "aaaaaaa1", Some(URL), None)],
                ),
                version(
                    2,
                    vec![
                        part(PartState::Copied, "ccccccc3", Some(other), None),
                        part(
                            PartState::Copied,
                            "fffffff6",
                            Some("https://git.example/acme/unopened.git"),
                            None,
                        ),
                    ],
                ),
            ],
        )],
        received: Vec::new(),
    };
    let opened = [URL.to_owned(), other.to_owned()];
    assert_eq!(
        vendor_revisions(&ledger, WORKSPACE, &opened),
        ["ccccccc3", "aaaaaaa1"]
    );
    assert_eq!(
        vendor_revisions(&ledger, WORKSPACE, &[URL.to_owned()]),
        ["aaaaaaa1"]
    );
    assert!(vendor_revisions(&ledger, WORKSPACE, &[]).is_empty());
}
