//! The SIEM formats and framing, without a receiver.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::*;

fn entry(outcome: &str) -> Entry {
    Entry {
        seq: 7,
        hash: "ab".repeat(32),
        record: json!({
            "schema": 3,
            "id": "0190f0a0-0000-7000-8000-000000000001",
            "at": "2026-12-24T10:00:00Z",
            "actor": "00000000-0000-0000-0000-0000000000a1",
            "person": "person-1",
            "tenant": "00000000-0000-0000-0000-0000000000b1",
            "organization": "00000000-0000-0000-0000-0000000000b1",
            "gear": "studio-vendor-code",
            "action": "project_share.revoked",
            "outcome": outcome,
            "channel": "ui",
            "client": "203.0.113.9",
            "session": "s-1",
            "subject": "share|1=2",
            "detail": { "share_id": "x" },
            "seq": 7,
        }),
    }
}

#[test]
fn ocsf_maps_an_event_to_api_activity_with_its_chain() {
    let o = ocsf(&entry("done"));
    assert_eq!(o["class_uid"], 6003);
    assert_eq!(o["activity_id"], 4, "revoked is a delete");
    assert_eq!(o["type_uid"], 600304);
    assert_eq!(o["status_id"], 1);
    assert_eq!(o["time"], 1_798_106_400_000_i64);
    assert_eq!(o["metadata"]["uid"], "0190f0a0-0000-7000-8000-000000000001");
    assert_eq!(o["metadata"]["sequence"], 7);
    assert_eq!(o["unmapped"]["chain_hash"], "ab".repeat(32));
    assert_eq!(o["actor"]["user"]["uid_alt"], "person-1");
    assert_eq!(o["src_endpoint"]["ip"], "203.0.113.9");
    let refused = ocsf(&entry("refused"));
    assert_eq!(refused["status_id"], 2);
    assert_eq!(refused["severity_id"], 3);
}

#[test]
fn json_keeps_the_record_and_adds_the_hash() {
    let line = render(Format::Json, &entry("done"));
    assert!(!line.contains('\n'));
    let v: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(v["seq"], 7);
    assert_eq!(v["schema"], 3);
    assert_eq!(v["chain_hash"], "ab".repeat(32));
}

#[test]
fn cef_escapes_its_header_and_extension() {
    let line = cef(&entry("refused"));
    assert!(
        line.starts_with(
            "CEF:0|Constructor|Studio|1|project_share.revoked|project_share.revoked|6|"
        )
    );
    assert!(line.contains("cs4=share|1\\=2"), "{line}");
    assert!(line.contains("cn1=7"));
    assert!(line.contains("externalId=0190f0a0-0000-7000-8000-000000000001"));
    assert!(!line.contains('\n'));
}

#[test]
fn hmac_matches_rfc_4231() {
    // Test case 2 of RFC 4231.
    assert_eq!(
        sign(b"Jefe", b"what do ya want for nothing?"),
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
    );
    // A key longer than the block is hashed first (test case 6).
    assert_eq!(
        sign(
            &[0xaa; 131],
            b"Test Using Larger Than Block-Size Key - Hash Key First"
        ),
        "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
    );
}

#[test]
fn a_status_says_whether_to_retry_or_set_aside() {
    assert_eq!(classify(204), Ok(()));
    assert!(matches!(classify(400), Err(SendError::Rejected(_))));
    assert!(matches!(classify(413), Err(SendError::Rejected(_))));
    assert!(matches!(classify(401), Err(SendError::Transient(_))));
    assert!(matches!(classify(429), Err(SendError::Transient(_))));
    assert!(matches!(classify(503), Err(SendError::Transient(_))));
    assert!(matches!(classify(404), Err(SendError::Transient(_))));
}

#[test]
fn splunk_wraps_each_line_as_an_hec_event() {
    let body = webhook_body(WebhookAuth::Splunk, &[(1_000, r#"{"a":1}"#.into())]);
    let v: Value = serde_json::from_str(body.trim_end()).unwrap();
    assert_eq!(v["event"]["a"], 1);
    assert_eq!(v["time"], 1.0);
    assert_eq!(v["sourcetype"], "cf:studio:audit");
    let plain = webhook_body(WebhookAuth::Bearer, &[(1, "x".into()), (2, "y".into())]);
    assert_eq!(plain, "x\ny\n");
}

#[test]
fn a_syslog_frame_is_octet_counted_rfc_5424() {
    let frame = syslog_frame(&entry("refused"), "payload");
    let (len, message) = frame.split_once(' ').unwrap();
    assert_eq!(len.parse::<usize>().unwrap(), message.len());
    assert!(message.starts_with("<108>1 2026-12-24T10:00:00Z cf-studio studio-audit - project_share.revoked - \u{feff}payload"));
}

#[test]
fn a_connection_s_format_is_one_its_provider_writes() {
    let mut options = BTreeMap::new();
    assert_eq!(format_of(WEBHOOK, &options).unwrap(), Format::Ocsf);
    assert_eq!(format_of(SYSLOG, &options).unwrap(), Format::Cef);
    options.insert(FORMAT_OPTION.into(), "cef".into());
    assert!(format_of(WEBHOOK, &options).is_err());
    assert_eq!(format_of(SYSLOG, &options).unwrap(), Format::Cef);
    options.insert(FORMAT_OPTION.into(), "json".into());
    assert_eq!(format_of(WEBHOOK, &options).unwrap(), Format::Json);
}

#[test]
fn a_syslog_address_gives_its_host_and_port() {
    assert_eq!(
        syslog_target("https://siem.example.com").unwrap(),
        ("siem.example.com".into(), SYSLOG_TLS_PORT)
    );
    assert_eq!(
        syslog_target("https://siem.example.com:7514").unwrap(),
        ("siem.example.com".into(), 7514)
    );
    assert!(syslog_target("http://siem.example.com").is_err());
}
