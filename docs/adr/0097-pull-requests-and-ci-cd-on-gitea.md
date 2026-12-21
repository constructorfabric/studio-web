---
type: adr
status: proposed
date: 2026-12-21
---

# ADR-0097: Pull requests and CI/CD on Gitea

**ID**: `cpt-studio-adr-gitea-pull-requests-ci-cd`

Status: **proposed** · Date: 2026-12-21 · Builds on ADR-0087 §4, ADR-0089 §7, ADR-0090 and ADR-0091 · Amends ADR-0090 §10 by moving metering to a later phase · [Design](../design/gitea-pull-requests-ci-cd.md)

## Table of Contents

- [Context and Problem Statement](#context-and-problem-statement)
- [Decision Drivers](#decision-drivers)
- [Considered Options](#considered-options)
- [Decision Outcome](#decision-outcome)
- [Consequences](#consequences)
- [Confirmation](#confirmation)
- [Open questions for the owner](#open-questions-for-the-owner)
- [Traceability](#traceability)

## Context and Problem Statement

A contributor can push a branch to a Git space. Sources then shows no
pull request activity (#1136). The Gitea driver returns empty lists for
issues and pull requests. It can dispatch a workflow, but only logs the
run ID. Delivery still generates a GitHub workflow and cannot start a
CI build from the project's choice of `build_on`.

[ADR-0090](0090-gitea-is-a-kit-and-an-organization-chooses-its-ci.md)
sets the organization default. How does a reviewer know that the change
on screen passed CI and that the same change reached Test?

## Decision Drivers

- Review, checks, images and previews must refer to the same commit.
- A direct Git client must face the same restrictions as Studio.
- Every step must be available through [studio-mcp](../mcp.md) with the caller's rights.

## Considered Options

- Keep only Studio's BuildKit Job. This serves the default but skips the
  organization's existing Actions tests and checks.
- Give workflows cluster credentials. Reject this because a repository
  change could bypass environment approvals and rollback history.
- Poll alone. Keep it for recovery. A queued job needs a prompt signal
  when no runner is alive.
- Build a full diff reviewer first. Defer inline threads and line mapping.
  The host already shows them against the exact revision.

## Decision Outcome

**A. Complete the Gitea driver.** Sync issues, pull requests, comments and
reviews. Read changed files. Create issues and open or reuse pull requests.
This can ship independently.

**B. Review across hosts.** GitHub, GitLab and Gitea expose checks, reviews,
comments and protected merges through one contract. Show files and head
status in Studio. Start with a link for full diff review. For safety, `merge_through_studio` defaults to false for everyone.
A project administrator may enable it through REST or
`pull_request_policy_set`. While disabled, return
`MERGE_THROUGH_STUDIO_DISABLED` and the host URL. Merge there under the
host's login and branch protection. When enabled, pass the expected SHA
and surface the host's refusal.

A personal bearer token represents its owner whether used in the portal
or through MCP. ADR-0092 D3 forbids using channel headers as proof.
The connector has no separate authenticated session-agent identity.
Add a second opt-in only when the server can attest such an identity.

**C. Wake sync on events.** Register a signed organization hook when Studio
provisions the Git space. Keep the poller for missed or unavailable events.

**D. Run CI.** Provision the organization's runners and generate the Git
space workflow in `.gitea/workflows`. Track one run through lint, tests,
image build and manifest ingestion. Keep ADR-0090 §6's build choices.

**E. Deploy in Studio.** Delivery consumes the manifest. It owns previews,
promotion and rollback. No cluster credential enters Gitea secrets.

**F. Protect restricted projects.** At registration require reviewed changes
and a passing Studio build on the default branch. Verify protection at the host.

**G. Meter jobs.** Charge elapsed runner time to the organization. Defer
enforcement of CI minute limits under ADR-0085.

## Consequences

A reviewer can act on a stale screen. Refuse a merge if the head moved.
Adding a Gitea workflow can hide GitHub workflows on Gitea. Show that
change before writing the file. Hook delivery and polling can overlap,
so every consumer must tolerate a replay.

## Confirmation

| Phase | Delivery | Check |
|---|---|---|
| 1 · A | Gitea sources and sharing | Open twice from one branch. See one request, its files and a new review after incremental sync. Create and sync an issue. |
| 2 · C and B | Signed events and review through Studio and MCP | Replay a delivery, drop another and let polling catch up. On each host reject a stale merge and an unauthorized agent. |
| 3 · D | Runners and CI builds | Dispatch twice on one ref. Match logs, JUnit and manifest to each run. Verify the GitHub mirror stays idle for the generated file. |
| 4 · E and F | Delivery, previews and protection | Update then close a preview. Reject a direct push and a merge without checks. Roll Test back to the previous digest. |
| 5 · G | Organization usage | Replay two overlapping jobs. Count both durations once and exclude queue time. |

## Open questions for the owner

1. Keep the safety default of host-only merges? Should a future distinct agent identity also require `agents_may_merge`?
2. For the first review screen, link to the host for full diffs as recommended?
3. Use the recommended Gitea-only workflow path even when it shadows GitHub workflows?
4. Keep deployment with Studio as recommended?
5. Should the kit adopt the deployment's 28.4.0 pin and require all six event families in the design?
6. Do previews consume ordinary environment limits or a separate ADR-0085 allowance?
7. Who may change a restricted project's branch protection?

## Traceability

- [Project sources](../feature/project-sources.md), `cpt-studio-component-artifact-ingest`, #1136 and #1095.
- [Design](../design/gitea-pull-requests-ci-cd.md), #1056 (previews), #1057 (history), #1106 (review).
