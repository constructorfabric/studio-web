//! An archived project: which requests it refuses, how a request names its
//! project, and how the stored row reads.

use super::*;

const P: &str = "6f1d2c3b-4a5e-4f60-8a7b-9c0d1e2f3a4b";

fn p() -> Uuid {
    Uuid::parse_str(P).unwrap()
}

#[test]
fn only_writes_are_guarded_and_restoring_or_deleting_is_not() {
    assert!(is_guarded_write(
        "PUT",
        "/studio-organizations/v1/project-settings"
    ));
    assert!(is_guarded_write("POST", "/studio-environments/v1/builds"));
    assert!(is_guarded_write(
        "DELETE",
        "/studio-kits/v1/project-kits/sample"
    ));
    assert!(is_guarded_write(
        "PATCH",
        "/studio-documents/v1/documents/d-1"
    ));

    assert!(!is_guarded_write(
        "GET",
        "/studio-organizations/v1/project-settings"
    ));
    assert!(!is_guarded_write(
        "HEAD",
        "/studio-organizations/v1/project-settings"
    ));
    // Restoring it, and deleting it, stay possible.
    assert!(!is_guarded_write(
        "PUT",
        "/studio-organizations/v1/project-archive"
    ));
    assert!(!is_guarded_write(
        "DELETE",
        "/studio-organizations/v1/projects"
    ));
    // What a person is doing, not what the project holds.
    assert!(!is_guarded_write("POST", "/studio-presence/v1/heartbeat"));
    assert!(!is_guarded_write("POST", "/studio-events/v1/subscriptions"));
    // A POST that only asks.
    assert!(!is_guarded_write(
        "POST",
        "/studio-environments/v1/builds/plan"
    ));
    assert!(!is_guarded_write(
        "POST",
        "/studio-kits/v1/organization-shelf/preview"
    ));
    // Another method on an exempt-by-method path is still guarded.
    assert!(is_guarded_write("PUT", "/studio-organizations/v1/projects"));
}

#[test]
fn a_request_names_its_project_in_its_path_or_its_query() {
    assert_eq!(
        project_in(&format!("/studio-ide/v1/projects/{P}/installations"), None),
        Some(p())
    );
    assert_eq!(
        project_in(
            "/studio-kits/v1/project-kits/sample",
            Some(&format!("project_id={P}&x=1"))
        ),
        Some(p())
    );
    assert_eq!(
        project_in(
            "/studio-kits/v1/project-kits/sample",
            Some("organization_id=o")
        ),
        None
    );
    assert_eq!(project_in("/studio-ide/v1/projects/not-a-uuid", None), None);
    assert_eq!(
        project_in("/studio-organizations/v1/projects", Some("project_id=bad")),
        None
    );
}

#[test]
fn a_json_body_names_its_project_at_its_top_level() {
    assert_eq!(
        project_in_body(format!(r#"{{"project_id":"{P}","x":1}}"#).as_bytes()),
        Some(p())
    );
    assert_eq!(
        project_in_body(format!(r#"{{"nested":{{"project_id":"{P}"}}}}"#).as_bytes()),
        None
    );
    assert_eq!(project_in_body(b"not json"), None);
}

#[test]
fn the_refusal_names_the_project_and_how_to_restore_it() {
    let text = tool_text(p());
    assert!(text.starts_with("PROJECT_ARCHIVED: "), "{text}");
    assert!(text.contains(P));
    assert!(text.contains("project_archive_set"));
}

#[test]
fn a_row_reads_with_what_a_newer_studio_wrote() {
    let row: ArchiveRow = serde_json::from_value(serde_json::json!({
        "archived": true, "changed_at": "2026-12-17T10:00:00Z", "changed_by": "u", "reason": "later field"
    }))
    .unwrap();
    assert!(row.archived);
    let empty: ArchiveRow = serde_json::from_value(serde_json::json!({})).unwrap();
    assert!(!empty.archived);
}
