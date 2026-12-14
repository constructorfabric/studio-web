# admin-mfe — Administration

The prototype's Admin level, carried over (ADR-0069). The shell's own screens
(ADR-0068 §1: people, rights, settings), so no `kit`: one entry, one extension
per section on level `admin`, switched by the `section` property
(`src/AdminRoot.tsx`). The organization is the one the path bar has picked.

One extension is on the organization level: Organization › Connections
(`/connections`, section `connections`) renders the Integrations section, as
the prototype rendered `ConnectorsView` with the organization for both. Since
ADR-0071 step 6 that organization extension is the shell's, like the admin
sections: no kit (`org-connections` is an alias of the shell for one
release).

| Section | From the prototype (00828880) | Gears |
|---|---|---|
| Organizations | `OrganizationsTable` (`org-admin.tsx`), `OrganizationsView` (`App.tsx`) | account-management, studio-user, studio-organizations (logo) |
| Members (section `people`) | `OrgMembersView` (`org-admin.tsx`), `MemberDirectoryForm` (`people-profile.tsx`) | studio-user, studio-identity |
| Access | `AccessView` (`App.tsx`), `access.ts` | account-management (metadata), studio-organizations (catalogue), studio-user, resource-group |
| Connections (section `integrations`; and Organization › Connections) | `ConnectorsView`, `AddConnector`, `ConnectionList`, `EditConnection`, `RepoBrowser` (`App.tsx`), `connector-logos.tsx`, `kubeconfig-field.tsx` | studio-connector, studio-environments, account-management (project config), studio-components-catalog (sync) |
| Secrets | `SecretsView` (`App.tsx`) | credstore, account-management, studio-connector |
| Studio domain model | `DomainModelAdmin` (`domain-model-admin.tsx`), `domain-origin.ts`, the pure part of `domain-runtime.ts` (studio-frontend-poc/) | studio-domain-model |
| Objects | `ObjectTypes` (`object-types.tsx`) | studio-components-catalog, types-registry |
| Views | `ViewsScreen`, `ViewTable`, `ViewGraph`, `ViewEditor` (`views.tsx`), `views-model.ts` | studio-domain-model (`/types`, `/query`, `/mutate`) |
| All identities | `IdentityDirectory` (`identity-directory.tsx`) | studio-identity, account-management |
| Workspace tenants | `WorkspacesView` (`App.tsx`) | account-management |

Admin is the platform administrator's alone: the shell offers the level to
nobody else and sends anybody else who types its address to their
organization. What of it is an organization owner's own is on the organization
level instead, out of the tabs under `/manage/…` (`MANAGE_SECTIONS`): Members,
Access, Secrets, Studio domain model, Objects and Views. Organization ›
Settings leads to each, Team leads to Access and the model screens to the
Studio domain model. Admin keeps Organizations, Connections (all of them), All
identities, Workspace tenants and System.

Admin › Organizations' list: a row's name shows that organization below the
list, a row's Open switches the shell to it (the shell's place-open action),
which is how a platform administrator reaches an organization they are not a
member of.

- `src/model/access.ts` — the prototype's `access.ts`, unchanged, with its tests.
- `src/model/kubeconfig.ts` — the prototype's, unchanged, with its tests.
- `src/model/connections.ts` — the connectors constants of `App.tsx` and the
  pure parts of `project-sources.ts` and `environments.ts`, with tests.
- `src/model/members.ts`, `secrets.ts`, `objects.ts` — the pure helpers the
  prototype kept inside its screens, lifted out and tested.
- `src/model/domain-origin.ts` — the prototype's, with its tests, plus the `kit` origin
  (`meta.origin = "kit"`, `meta.kit`, ADR-0067 §6); `domain-runtime.ts` — the pure part
  of the prototype's (no seed, no global loader); `domain-admin.ts` — the screen's
  grouping, counts and form rules, lifted out and tested.
- `src/screens/admin/domain-model/DomainModelGraph.tsx` — the POC canvas graph,
  reading the administered organization's type or object graph, with search,
  inheritance and relation filters, bucket toggles and a selection panel.
- `DomainModelTools.tsx` — model history, a confirmed revert, JSON export and
  confirmed import. Readers can view and export; writes follow `can_edit_model`.
  An import without an inverse blocks reverting through that revision.
- `src/model/views-model.ts` — the prototype's, with its tests, reading the
  administered organization's model (passed in, no global loader) and
  returning the editor's problems as message keys; `domain-runtime.ts` carries
  the prototype's `relationsOfModel` for it.
- `src/screens/admin/views/` — saved views: the list of live `view` objects,
  a view run as a server-paged table (search, sort and page in the address
  under `view.`, the shared `useListState`) or drawn on `DomainModelGraph`,
  and the editor with a preview of the real query.
- `src/api/AdminApiService.ts` — every route the sections call.
