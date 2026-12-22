---
type: design
status: proposed
owner: studio-team
---

# Technical Design — pull requests and CI/CD on Gitea

- [ ] `p2` - **ID**: `cpt-studio-design-gitea-pull-requests-ci-cd`

[ADR-0097](../adr/0097-pull-requests-and-ci-cd-on-gitea.md) gives the
rollout and owner questions. The defaults below are recommendations.

## A. From a branch to Sources

Implement the contract in `studio-backend/src/connectors/driver.rs` through
the kit port. Use the connection's credential on the server. Paths below
are relative to `/api/v1/repos/{owner}/{repo}`.

| Operation | Gitea request |
|---|---|
| Sync requests | GET `/pulls` across states, sorted by most recently updated |
| Load detail | GET `/pulls/{index}/files`, `/pulls/{index}/reviews` and `/issues/{index}/comments` |
| Share | GET `/pulls` for open candidates, compare source repository, head and base, then POST `/pulls` if absent |
| Sync or create issues | GET `/issues` with issue type only, POST `/issues` |

Share with the team in PR mode, Declare and the vendor snapshot
(`vendor` into `main`) reuse the same lookup. Repeat it after a creation
conflict. Never merge a snapshot on import.

Keep author, requested reviewers, review decisions, head SHA, updated
time and merge time. A closed request may be unmerged. Page to the
driver cap or the previous updated cursor. Include ties and upsert by
repository, kind and host ID. Advance the cursor only after successful
ingestion. Resume a capped backlog before advancing past it.
Keep GitHub metadata on the mirror path and repository content on the
Git proxy path as specified in #1095.

## B. Review one revision

Resolve project reach and repository membership before using a connection.
The screen and MCP use the same service. Extend each driver with checks
by SHA, review submission, comment and merge. Report unsupported operations
explicitly. Map GitLab merge requests to the same contract.

| Tool | Result or effect |
|---|---|
| `pull_request_get` | Head, base, checks for this SHA, reviews, comments and host link |
| `pull_request_diff` | Files and bounded patches with a truncation flag and link |
| `pull_request_review` | Approve, request changes or comment against the expected head |
| `pull_request_comment` | Post a discussion comment as the caller |
| `pull_request_merge` | Submit the expected SHA and a supported merge, squash or rebase style |

Show pending, failed and missing checks separately. Link to the host for
inline review. Agents may open, comment and review within their rights.
Read `pull_request_policy` for all three scopes. Administrators replace a
scope with `pull_request_policy_set` using `scope` and a `rules` array.
Each rule has a principal, an allow or deny effect and optional conditions.
For example, `{"principal":"person","effect":"allow","conditions":{"target_branches":["release/*"],"min_approvals":2,"checks_green":true,"author_is_not_merger":true}}`.
A matching deny at any scope wins. Missing evidence or unknown conditions
fail closed. Only authenticated personal callers can match today. For one
release the `merge_through_studio` and `agents_may_merge` aliases toggle
unconditional project grants for person and studio-agent respectively.
Recheck the head and use the
host's conditional merge without an administrator override. Return the
host's refusal. Record the actor, revision, style and result.

## C. Event delivery

The image in `deploy/glasshouse/gitea/gitea.template.yaml` pins 28.4.0-rootless.
The kit requires the same version and all six event families. Compare the [webhook guide](https://docs.gitea.com/usage/repository/webhooks/)
with the [28.4.0 event definitions](https://github.com/go-gitea/gitea/blob/v28.4.0/modules/webhook/type.go).

| Family available in 28.4.0 | Work to wake |
|---|---|
| `push` | Refresh the ref |
| `pull_request` including synchronization | Refresh request and reconcile preview |
| `pull_request_review` including approved, rejected and comment variants | Refresh reviews |
| `status` | Refresh commit checks |
| `workflow_run` | Refresh run and artifacts |
| `workflow_job` | Refresh jobs and reconcile ephemeral runner demand |

Configure `STUDIO_GIT_HOOK_BASE_URL` with the public HTTPS API prefix
reachable by Gitea. Without it, keep polling. The receiver appends
`/studio-connector/v1/git-space/events?organization_id={organization_id}` to that prefix.
At Git space provisioning (ADR-0087 §4), reconcile one organization hook
via `/api/v1/orgs/{org}/hooks`. Keep its secret in credstore. Verify
`X-Gitea-Signature` over the raw body with HMAC-SHA256 and constant-time
comparison. Bind the hook to the organization before trusting repository
IDs. Deduplicate each project by the signed body. Acknowledge after queuing the
same refresh as polling. Fetch current state so reordered events cannot
revive a closed preview. Test actual deliveries on upgrade. Poll for any
missing family and periodically reconcile all active runs.

## D. One CI run per build

The organization already exposes GET and PUT at
`/studio-organizations/v1/ci` and `organization_ci` and `organization_ci_set`.
Delivery's `build_on_default` supplies the project default (ADR-0090 §4).

1. Exchange an organization registration token from Gitea for runner
   registration. Keep the token in credstore. Platform administrators
   use `ci_runner_provision` and `ci_runner_remove`. Organization
   administrators inspect `ci_runner_status`. Run one job per pod with
   `kubernetes://` in the organization's namespace. Grant no Docker socket,
   Docker-in-Docker or deployment rights. Reconcile queued jobs by ID.
   Remove spent runners and revoke registrations on teardown.
2. Extend `kits/delivery/backend/src/workflow.rs` to propose
   `.gitea/workflows/studio-build-<product>.yml` for Git spaces.
   GitHub ignores this path. Gitea's [default order](https://github.com/go-gitea/gitea/blob/v28.4.0/modules/setting/actions.go)
   and [directory lookup](https://github.com/go-gitea/gitea/blob/v28.4.0/modules/actions/workflows.go)
   select the first existing directory, Gitea before GitHub. Inventory
   displaced workflows before enabling it. Mirror pinned actions and set
   `DEFAULT_ACTIONS_URL=self`.
3. For `build_on: ci`, resolve the SHA and persist a build before calling
   `dispatch_workflow`. Change its unit return to retain the returned
   run ID. If absent, correlate by a unique build input in
   `list_workflow_runs`. Never guess from the latest run. Check the SHA.
   Watch `list_workflow_jobs` and stream `workflow_job_log` into
   `build_log` with a saved offset per job attempt.
4. Run lint and ADR-0091 tests. Treat JUnit as untrusted data. A signed
   workflow event wakes the watcher. Poll the host when events are missing.
   Use Studio's Gitea credential to check the run's repository, head SHA,
   conclusion and exact workflow path. Match the workflow blob at that
   SHA to Studio's recorded proposal. A modified workflow proves nothing.
   Reject fork heads by default, including for previews.
5. On success Studio starts the existing BuildKit Job. Read the product
   description at the proven commit. Use Studio's build setup and publish
   destination. Workflow inputs and uploaded files cannot select them.
   No workflow calls Studio or receives a Studio token.

### Runner deployment

Runners are needed only for organizations that chose `gitea-actions` as
their CI. An organization on Studio's own CI (`studio`) builds without one.

A cluster administrator prepares the cluster once. They apply the bootstrap
policy (`deploy/k8s/studio-environments/bootstrap.yaml`) and give the
`deployer` account's token, the cluster's HTTPS API server and its CA.
Studio never makes that account and never asks for more rights.

A platform administrator then stores the runner settings in Studio: Admin ›
Git spaces › Runners, `ci_runner_settings_set` or
`PUT /studio-gitea/v1/runner-settings`. There are five settings:

| Setting | Kept in | Checked on write |
|---|---|---|
| Cluster URL | the Git space ledger | `https://`, a host, no credentials, query or fragment |
| Cluster CA | the Git space ledger | one or more parseable PEM certificates |
| Deployer token | credstore, `studio-ci-runner-cluster-token` on the platform's root | printable, no spaces |
| Runner image | the Git space ledger | `<image>@sha256:<64 hex digits>` |
| Job image | the Git space ledger | the same |

The token is write-only. `ci_runner_settings` and
`GET /studio-gitea/v1/runner-settings` answer `token_set`, never the value.
A write without a token keeps the kept one. The first write needs one.
`ci_runner_settings_clear` (`DELETE`) removes the stored settings and the
token. Every change is a gated audit event of `studio-gitea` on the
platform's root: `ci_runner_settings.changed` or `ci_runner_settings.cleared`.

Stored settings win over the deployment's variables, as a whole. While
nothing is stored, provisioning reads `STUDIO_RUNNER_CLUSTER_URL`,
`STUDIO_RUNNER_CLUSTER_CA_FILE`, `STUDIO_RUNNER_CLUSTER_TOKEN_FILE`,
`STUDIO_RUNNER_IMAGE` and `STUDIO_RUNNER_JOB_IMAGE`, as it did before
settings could be stored. Stored settings never borrow a variable. Without
a kept token they refuse to provision. The deployment's token therefore
never goes to an address typed in Studio. The Helm chart sets none of these
variables. The answer's `source` says which applies: `stored`,
`environment` or `none`. Each provisioning call reads the settings again.
A runner provisioned before a change keeps running until it is provisioned
again (`ci_runner_provision`).

The settings are the kit's own, not a reference to a cluster connection.
A Kubernetes connection belongs to one organization and comes from the
delivery kit. The Git space catalogue reaches only the platform's Gitea
connections. Runners for every organization need the platform's own
credential.

Use a Kubernetes job-pod runner and a job image containing the project's
lint and test tools. Reserve the actions organization on the installation
for the platform's mirrors. Provisioning verifies the checkout and artifact
upload revisions, creating missing mirrors there. Removing a runner leaves
its managed namespace because bootstrap permits deletion only for previews.

### Trust boundary for runner builds

Only platform administrators can enable rootless runner builds. To opt in,
mount a file named after the organization UUID with a `.json` extension
under `STUDIO_CI_ROBOTS_DIR`. Set `prefix` to the registry host and
organization path, and `username` and `token` to that namespace's robot
login. Reprovision to rotate or remove the two Studio registry secrets.
Use a non-root job image with rootless BuildKit, Gearbox, Helm and jq.
If the runtime cannot start rootless BuildKit under baseline admission,
keep Studio builds enabled and omit the robot file. No runner
pod is privileged. Provision a registry robot restricted to pushing into
the organization's namespace. In Gitea 28.4 a same-repository branch can
read organization Actions secrets. A branch writer can therefore push
images into that namespace. Forks receive no secrets. Never expose a
cluster credential or the installation signing secret. Require the run's
`studio-build.json` to match the head SHA and verify each digest against
the registry manifest for the SHA tag before deploying by digest.

## E. Delivery and previews

Use the same manifest as the GitHub workflow. Delivery records the actor,
target, tests and immutable digests per deployment (#1057). Promotion to
Test uses the approved build. Rollback selects a recorded digest without
rebuilding. Cluster credentials remain in Studio.

On open or update, build the head SHA. Before deploying, check that the
request is still open at that SHA. Reserve capacity under ADR-0085 and
upsert one isolated Dev preview per repository and request (#1056).
Publish its URL in a separate commit status and update one comment.
On close or merge cancel pending work, remove the preview and release
capacity. Retry cleanup after failures.

## F. Restricted projects

Force PR sharing and refuse gateway pushes to the default branch (#1106).
At registration reconcile Gitea's `/branch_protections` for that branch.
Disable direct and force pushes. Require N approvals and the exact
`studio/build` context from trusted builds. Read back the rules and show
actual protection in Studio. Flag drift and block Studio merges while
protection is incomplete. Audit changes and verify rejection through Git.

## G. Usage

Read jobs from the organization's Actions runs. Upsert elapsed execution
seconds by repository, run, job and attempt. Sum before converting to CI
minutes. Count parallel jobs separately and cancelled jobs until they stop.
Exclude waiting time. Reconcile missing end times before closing the period.


## Operating review environments

Set `required_approvals` (1–100) on `project_create` to register a
restricted project with repositories in the organization's Git space.
Studio applies and reads back the default branch rule before registering
the sources. In Pull requests → Settings an organization or platform
administrator can reapply the protection. Use `pull_request_policy` with
`project_id` and `source` to inspect it, or `pull_request_policy_set` with
those fields and `required_approvals` to change it. These use the existing
GET policy and POST policy-set routes. A protection update is separate
from editing merge rules. Rotate older Git space service tokens to include
`write:issue` for PR comments.

The home source needs a recorded CI proposal, CI builds and a publication
environment with a binding. For automatic previews use an unprotected
environment with a preview domain, wildcard DNS and TLS. Signed PR events
queue work by project, repository and PR. Each attempt reads the PR again.
A changed head schedules removal before replacement. Closing the request
stops preview deployment even if a build finishes later. Preview admission
uses `studio.previews.running` independently from sessions. The sweep returns
the allocation after removing the namespace. Without an active resolver
the same operations run without a limit.
