# The audit to the company's SIEM, and alerts for its reviewers

What a company running Glasshouse gets from the `audit` kit beyond the trail
itself (issues #1309, #1310; ADR-0092 D13 as built and D18). Both work per
organization and are set up by the organization's administrators; nothing
here leaves the organization's own events.

## Send the trail to a SIEM

1. **Make a SIEM connection** (Admin › Integrations › Security monitoring, or
   the MCP tool `connection_create`):
   - `siem-webhook`: an `https://` URL, a token (kept in the credstore), `auth`
     `bearer` or `splunk` (for a Splunk HTTP Event Collector), `format` `ocsf`
     (default) or `json`. Each batch is JSON lines, signed with
     `x-studio-signature: sha256=<HMAC-SHA256 of the body under the token>`.
   - `siem-syslog`: `https://host:port`, the TLS receiver's host and port (6514 by default), with no credential, `format` `ocsf`,
     `json` or `cef`; RFC 5424 frames over TLS (RFC 5425).
   Testing the connection sends one synthetic `audit_export.tested` event.
2. **Start the export**: `audit_export_create` (`POST
   /studio-audit/v1/exports`) with the connection and `from: now` or `start`.
   Needs `audit.export`.
3. **Watch it**: `audit_export_status` shows each export's position, `lag`,
   `failures`, `last_error` and `dead_letters` (events the receiver refused on
   their own and that were set aside, with the latest five).

Delivery runs as a core task (`audit.siem_export`) on the organization's own
schedule, every minute, kept when the export is made: a run delivers the
organization's due exports on the core's proof of the organization, so the
deployment needs the task scheduler (`studio-tasks`) running.

Delivery is at least once and in the chain's order; deduplicate by the event's
`id`. Every event carries its chain `seq` and hash, so a copy in the SIEM can
be checked against Studio's chain. A SIEM that prefers to poll reads
`audit_export_read` (`GET /studio-audit/v1/export?after=<seq>`). Transcripts
are never exported.

## Alerts

Rules watch the organization's trail and raise an alert for its reviewers
(holders of `audit.read`), who see the open ones in their Inbox and in
`audit_alerts`, and mark each reviewed with a note (`audit_alert_resolve`).
The defaults:

| Rule | Fires on | Default |
|---|---|---|
| `bulk_reads` | file reads and listings by one person | 200 in 10 minutes |
| `repeated_downloads` | downloads, exports and transfers by one person | 20 in an hour |
| `repeated_refusals` | refused actions of one person (model guard, agent, PDP) | 10 in 10 minutes |
| `agent_overreach` | an agent session's actions | 300 in 30 minutes |
| `off_hours` | any activity outside 07:00–21:00 in the organization's offset | off |
| `new_client` | a client a person has not used in 30 days | off |

An organization changes them with `audit_alert_rules_set` (`audit.settings`):
thresholds, windows, action patterns, its working day and UTC offset. Raising,
resolving and changing the rules are themselves audit events.

Not yet: a message to a notification connection (e-mail, chat) for each
alert, and a screen for the exports and alerts; both are follow-ups.
