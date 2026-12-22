# gitea-mfe — the Gitea kit

The Gitea kit's part of the portal, in the kit's own folder (`kits/gitea/mfe`):
it imports only the shell SDK's packages and builds and tests with the shell
SDK's helpers, as a kit in its own repository would.

It has no screen of its own. Its one entry is the kit's section of
Admin › Git spaces (the shell's `admin.git-spaces.content` slot), the runners
an organization's Gitea Actions run on (ADR-0090 §5), for platform
administrators:

- the runner settings: the cluster's API address and CA, whether the deployer
  token is kept (never the token itself) and a field to replace it, the runner
  and job images pinned by digest, and where provisioning reads them now —
  stored here, which wins, or the deployment's environment variables;
- each organization with a ready Git space and its runner's state.

- `src/api/GiteaApiService.ts` — `studio-gitea`'s runner settings
  (`GET`, `PUT`, `DELETE /studio-gitea/v1/runner-settings`) and runners
  (`GET /studio-gitea/v1/runners`), and studio-connector's ready Git spaces.
- `src/model/runners.ts` — the form, the checks the gear makes on save, and
  the runners' rows, with no IO.
- `src/screens/runners/Runners.tsx` — the section.
