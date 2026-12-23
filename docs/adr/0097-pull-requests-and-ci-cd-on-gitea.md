---
type: adr
status: accepted
date: 2026-12-21
---

# ADR-0097: Pull requests and CI/CD on Gitea

**ID**: `cpt-studio-adr-gitea-pull-requests-ci-cd`

Status: **accepted** · Date: 2026-12-21 · Builds on ADR-0087 §4, ADR-0089 §7, ADR-0090 and ADR-0091 · Amends ADR-0090 §10 by moving metering to a later phase · [Design](../design/gitea-pull-requests-ci-cd.md)

## Table of Contents

- [Context and Problem Statement](#context-and-problem-statement)
- [Decision Drivers](#decision-drivers)
- [Considered Options](#considered-options)
- [Decision Outcome](#decision-outcome)
- [Consequences](#consequences)
- [Confirmation](#confirmation)
- [Decided 2026-12-21](#decided-2026-12-21)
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
status in Studio. Start with a link for full diff review. Merging stays on the host unless a rule allows it.
Evaluate platform, organization and project rules against fresh evidence.
Any matching deny wins. Unknown conditions refuse the merge. Pass the
expected SHA to the host and respect branch protection. REST and MCP use
the same decision. A personal bearer represents its owner in either channel.
Reserve `studio-agent` and `service` for server-attested identities.

**C. Wake sync on events.** Register a signed organization hook when Studio
provisions the Git space. Keep the poller for missed or unavailable events.

**D. Run CI.** Pin Gitea 28.4.0 and use all six webhook families. Generate
tests and lint under `.gitea/workflows`. Studio reads the completed run
using its own connection after a signed event or poll. Require success,
the expected repository, head SHA, workflow path and the recorded workflow
blob at that SHA. Reject forks by default. Studio starts its own BuildKit
Job from that commit and its stored configuration. The workflow receives
no Studio token and never calls Studio. JUnit is data only.

A platform administrator may instead permit rootless builds on runners.
Use an organization-only registry robot. Anyone who can push a branch in
the same repository can use that robot through a workflow. Forks receive
no secrets. Verify the manifest SHA and digest against the registry's SHA
tag, and deploy only the verified digest.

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

## Decided 2026-12-21

1. Use extensible merge rules. Default to the host when no rule allows a merge.
2. Link to the full diff on the host. Defer inline review.
3. Write workflows under `.gitea/workflows` even when they shadow GitHub workflows.
4. Studio deploys from the CI manifest. Workflows have no deployment credentials.
5. Pin Gitea 28.4.0 and require all six event families in the design.
6. Charge previews against a separate `studio.previews.running` allowance under ADR-0085.
7. Only organization and platform administrators may change restricted branch protection.

## Traceability

- [Project sources](../feature/project-sources.md), `cpt-studio-component-artifact-ingest`, #1136 and #1095.
- [Design](../design/gitea-pull-requests-ci-cd.md), #1056 (previews), #1057 (history), #1106 (review).
