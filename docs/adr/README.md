# Architecture decision records

Every ADR of this repository, in one sequence. Each record follows the MADR
shape of Studio's built-in ADR template (`studio-backend/src/documents/templates/adr.md`):
front matter with `type: adr`, `status` and `date`; an `**ID**` built from the file
name, e.g. `cpt-studio-adr-theia-sessions` for ADR-0003 (ADR-0010 keeps the id it already had,
`cpt-studiofrontend-adr-projects-as-am-tenants`); then Context and Problem
Statement, Considered Options where the record weighed any, Decision Outcome
with its Consequences and, where the record has one, its Confirmation; More
Information for the record's phases, follow-ups and notes; and Traceability to
the [PRD](../prd/constructor-studio.md) and [DESIGN](../design/constructor-studio.md)
ids it bears on. The status in the table is the one each record declares; a
later ADR that retires or amends an earlier one says so under its title.

| ADR | Title | Status | Date |
|---|---|---|---|
| [0001](0001-identity-mapping.md) | Identity mapping for external systems — Studio domain gear, not an IdP plugin | proposed | 2026-07-28 |
| [0002](0002-projects-as-resource-groups.md) | Projects — Resource Group-backed in v0.1, domain gear later | accepted | 2026-07-28 |
| [0003](0003-theia-sessions.md) | Per-workspace Theia IDE sessions in containers | accepted | 2026-07-30 |
| [0004](0004-users-onboarding-roles.md) | User onboarding, provisioning, and roles | accepted | 2026-08-03 |
| [0005](0005-projects-domain-gear.md) | Projects — a domain gear (supersedes the v0.1 decision in ADR-0002) | superseded by [0010](0010-projects-are-am-tenants.md) | 2026-08-07 |
| [0006](0006-frontend-rebuild-on-frontx.md) | Rebuild the portal frontend on FrontX | accepted | 2026-08-11 |
| [0007](0007-shell-tokens-as-whole-colours.md) | Shell theme tokens hold whole colours | accepted | 2026-08-18 |
| [0008](0008-simplified-navigation-shell.md) | Simplified navigation shell — overlay drawer, top bar, context slot | accepted | 2026-08-18 |
| [0009](0009-roles-over-tenant.md) | Role-based access is layered over the tenant model | accepted | 2026-08-19 |
| [0010](0010-projects-are-am-tenants.md) | A project is an AM tenant — the client mirrors the retired gear's rules | accepted | 2026-08-23 |
| [0011](0011-authentication-does-not-grant-organization-membership.md) | Authentication does not grant organization membership | accepted | 2026-08-27 |
| [0012](0012-self-service-identity-resolution.md) | Attributing an external identity is self-service, and only a proof of control binds | proposed | 2026-09-07 |
| [0013](0013-types-registry-catalogs-meaning-graph-storage-contracts-storage.md) | The types-registry catalogs meaning, graph-storage contracts storage | proposed | 2026-09-08 |
| [0014](0014-document-types-are-components.md) | A document type is a component, not a GTS type | proposed | 2026-09-08 |
| [0015](0015-a-brokered-login-is-a-proof-of-control.md) | A brokered login is a proof of control, and Keycloak only tells you if you ask | proposed | 2026-09-10 |
| [0016](0016-membership-is-recorded-where-assignment-happens.md) | Membership is recorded where assignment happens, and read where access is decided | proposed | 2026-09-10 |
| [0018](0018-an-identity-proves-it-is-you-and-decides-nothing-else.md) | An identity proves it is you; the person decides everything else | proposed | 2026-09-11 |
| [0019](0019-a-role-narrows-what-a-member-may-do.md) | A role narrows what a member may do, and nothing else | proposed | 2026-09-14 |
| [0020](0020-one-contract-with-the-frontend.md) | One contract with the frontend, enforced rather than agreed | proposed | 2026-09-14 |
| [0021](0021-an-mfe-entry-may-be-a-frame.md) | An MFE entry may be a frame, and its address arrives at runtime | accepted | 2026-09-22 |
| [0022](0022-theia-backend-bridge.md) | Backend-to-backend bridge between studio-backend and the Theia IDE | proposed | 2026-08-24 |
| [0023](0023-canonical-user-and-identity-mapper.md) | A canonical Studio user, its sign-in methods, and the identity mapper | proposed | 2026-09-04 |
| [0024](0024-domain-model-in-graph-storage.md) | The Studio domain model lives in Graph Storage and the type registry | proposed | 2026-09-08 |
| [0025](0025-the-person-is-the-key-not-the-login.md) | The person is the key on the request path, not the login | proposed | 2026-09-10 |
| [0026](0026-studio-events-push-channel.md) | One push channel to the portal, and it is not anyone's protocol | accepted | 2026-09-11 |
| [0027](0027-a-desktop-session-keeps-the-secrets-on-the-server.md) | A desktop Studio is a session on the member's machine, and the secrets stay on the server | accepted | 2026-09-24 |
| [0028](0028-the-address-decides-where-the-shell-is.md) | The address decides where the shell is, and the shell alone writes it | accepted | 2026-09-24 |
| [0029](0029-end-to-end-tests-are-few-and-do-not-know-where-they-run.md) | End-to-end tests are few, and they do not know where they run | accepted | 2026-09-25 |
| [0030](0030-a-shared-session-is-many-people-each-as-themselves.md) | A shared IDE session is many people, each acting as themselves | proposed | 2026-09-25 |
| [0031](0031-the-portal-is-developed-against-a-shared-stand.md) | The portal is developed against a shared stand, and the stack on the machine is one switch away | accepted | 2026-09-25 |
| [0032](0032-the-desktop-gets-its-tools-as-extensions.md) | The desktop gets its tools as extensions, from the Extensions view, and Theia is extended rather than patched | accepted | 2026-09-29 |
| [0033](0033-a-report-is-a-definition-over-a-source.md) | A report is a definition over a source, and reports are their own gear | accepted | 2026-10-01 |
| [0034](0034-the-shell-takes-its-tokens-from-the-kit.md) | The shell takes its tokens from the kit | proposed | 2026-10-05 |
| [0035](0035-domain-objects-are-authorized-through-the-pdp.md) | Domain objects are authorized through the PDP, and the model by its administrators | accepted | 2026-10-07 |
| [0036](0036-every-member-sees-who-else-is-in-the-organization.md) | Every member sees who else is in the organization | proposed | 2026-10-07 |
| [0037](0037-one-model-for-a-project.md) | One model for a project: every fact has one owner, and the graph holds the links | proposed | 2026-10-08 |
| [0038](0038-one-story-for-async-work.md) | One story for async work: a run does the work, an event says it happened | proposed | 2026-10-08 |
| [0039](0039-one-way-out-to-llm-providers.md) | One way out to the model providers | accepted | 2026-10-08 |
| [0040](0040-one-owner-for-people-and-membership.md) | One owner for people and membership | proposed | 2026-10-08 |
| [0041](0041-an-organization-registry-of-its-components.md) | An organization keeps a registry of the components its projects build | proposed | 2026-10-09 |
| [0042](0042-platform-and-organization-component-tiers.md) | Components come in two tiers, the platform's and the organization's | proposed | 2026-10-09 |
| [0043](0043-an-organization-deploys-products-to-its-environments.md) | An organization's products run in its environments | proposed | 2026-10-13 |
| [0044](0044-a-gear-leaves-its-project.md) | A gear leaves its project, serves the organization's projects, and can be given to another organization | proposed | 2026-10-14 |
| [0045](0045-a-project-keeps-a-record-of-its-builds.md) | A project keeps a record of its product's builds; the portal manages them and does not build | proposed | 2026-10-14 |
| [0046](0046-gears-come-from-connected-gear-repositories.md) | Gears come from gear repositories, connected like any other connection, several per tier | proposed | 2026-10-15 |
| [0047](0047-a-change-is-the-unit-that-walks-the-delivery-stages.md) | A change is the unit that walks the delivery stages, and every object it rests on comes through a connection | proposed | 2026-10-22 |
| [0048](0048-a-product-ships-as-images-and-a-chart-in-the-organizations-registry.md) | A product ships as images and a chart in the organization's registry, built by CI or the desktop and deployed from either | proposed | 2026-10-23 |
| [0049](0049-constructor-research-runs-a-product-as-one-of-its-applications.md) | Constructor Research builds and runs a product as one of its applications, reached through a connection and Research's public API | proposed | 2026-10-23 |
| [0050](0050-a-products-frontend-is-composed-from-frontx-micro-frontends.md) | A product's frontend is composed from FrontX micro-frontends, the way its backend is composed from gears | proposed | 2026-10-23 |
| [0051](0051-an-owner-asks-for-an-organization-and-an-administrator-approves-it.md) | Anybody with a verified identity may sign in; an owner asks for an organization, and a platform administrator approves the organization, not the person | proposed | 2026-10-28 |
| [0053](0053-a-products-description-is-kept-by-studio-and-built-with-the-code-of-a-chosen-branch.md) | A product's description is kept by Studio, versioned, and built with the code of a branch the build chooses; publishing it to the repository is optional | proposed | 2026-10-29 |
| [0054](0054-a-project-keeps-environments-of-its-own-on-places-the-organization-opens.md) | A project keeps environments of its own, on places the organization opens to it | proposed | 2026-10-29 |
| [0055](0055-a-build-is-previewed-in-a-namespace-of-its-own-that-expires.md) | A build is previewed in a namespace of its own that expires | proposed | 2026-10-30 |
| [0056](0056-places-environments-and-releases-are-laid-out-the-way-an-organization-runs-them.md) | Places, environments and releases are laid out the way an organization runs them | proposed | 2026-11-03 |
| [0057](0057-a-profile-is-chosen-per-environment-and-checked-per-profile.md) | A profile is chosen per environment and checked per profile | proposed | 2026-11-03 |
| [0058](0058-the-process-comes-from-the-specs-and-the-domain-model.md) | The process comes from the specs and the domain model, not a hand-edited catalogue | proposed | 2026-11-04 |
| [0059](0059-a-build-or-deploy-names-its-cause-before-it-starts.md) | A build or a deploy names its cause before it starts | proposed | 2026-11-04 |
| [0060](0060-a-project-is-one-list-of-sources-and-a-revision-pins-each.md) | A project is one list of source repositories, and each description revision pins the commit of every source it uses | proposed | 2026-11-04 |
| [0061](0061-components-are-found-by-their-passports-in-a-two-level-catalogue.md) | Components are found by their passports, in a catalogue with an organization level and a project level | proposed | 2026-11-04 |
| [0062](0062-a-projects-build-and-its-images-are-its-own-not-the-platforms.md) | A project's build, its images and its namespaces are its own, not the platform's | proposed | 2026-11-04 |
| [0063](0063-what-a-product-is-comes-from-its-specs-and-a-project-starts-from-an-optional-template.md) | What a product is comes from its specs, and a project starts from an optional template | proposed | 2026-11-04 |
| [0064](0064-a-products-infra-services-are-catalogue-components-deployed-with-it.md) | A product's infra services are catalogue components, deployed with it | proposed | 2026-11-04 |
| [0065](0065-a-products-infra-services-are-said-by-its-description-and-placed-by-the-environment.md) | A product's infra services are said by its description and placed by the environment | proposed | 2026-11-05 |
| [0066](0066-domain-objects-are-read-from-a-postgres-mirror-of-the-graph.md) | Domain objects are read from a Postgres mirror of the graph, and the domain query compiles to SQL over it | proposed | 2026-10-26 |
| [0067](0067-a-domain-object-says-what-happened-to-it-and-kits-bring-the-rest.md) | A domain object says what happened to it, workflows react to that, and a kit brings the rest | proposed | 2026-10-27 |
| [0068](0068-studio-is-a-shell-and-everything-inside-it-comes-from-kits.md) | Studio is a shell, and everything inside it comes from kits | accepted | 2026-11-06 |
| [0069](0069-the-portal-shell-is-the-frontx-app-grown-to-the-prototypes-features-as-kits.md) | The portal's shell is the FrontX app, grown to the prototype's features as kits | proposed | 2026-11-06 |
| [0070](0070-studio-keeps-a-core-model-and-each-kit-brings-the-types-its-screens-show.md) | Studio keeps a core model, and each kit brings the types its screens show | accepted | 2026-11-10 |
| [0071](0071-a-kit-claims-its-gear-types-and-the-built-in-kits-are-cut-by-function.md) | A kit claims the gear types, tools and routes it stands for, and the built-in kits are cut by what they do | accepted | 2026-11-12 |
| [0072](0072-gears-matcher-is-a-kit-and-a-product-is-assembled-by-a-strategy.md) | The gears matcher is a kit of its own, and a product is assembled by a strategy | proposed | 2026-11-18 |
| [0073](0073-a-project-type-is-a-kits-subtype-of-project.md) | A project type is a kit's subtype of Project | accepted | 2026-11-19 |
| [0074](0074-spec-mapping-is-a-kit-and-strategies-come-from-kits.md) | Spec mapping is a kit too, and the assembly strategies come from the installed kits | proposed | 2026-11-19 |
| [0075](0075-one-platform-release-pins-gears-rust-and-gearbox.md) | One platform release pins gears-rust and Gearbox | proposed | 2026-11-23 |
| [0076](0076-the-gears-matcher-runs-as-a-python-service-beside-the-backend.md) | The gears-matcher runs as a Python service beside the backend, built and deployed with it | proposed | 2026-11-10 |
| [0077](0077-a-kit-gear-runs-beside-studio-and-joins-it-through-the-directory.md) | A kit's gear runs beside Studio and joins it through the directory; an organization's kit code runs as its own service | accepted | 2026-11-23 |
| [0078](0078-gears-are-published-packages-and-a-platform-release-is-a-bom-version.md) | Gears are published packages; a platform release is a BOM version | proposed | 2026-11-23 |
| [0079](0079-core-knows-no-kit-kits-contribute-through-core-ports.md) | The core knows no kit, and kits contribute to it through the core's ports | accepted | 2026-11-25 |
| [0080](0080-the-ide-is-a-kit-behind-a-core-port-theia-or-vs-code.md) | The IDE is a kit behind a core port, so a deployment runs Theia or VS Code | proposed | 2026-11-27 |
| [0081](0081-platform-roles-grants-to-an-organization-and-accepted-terms.md) | The platform has roles of its own, grants resources to an organization, and asks people to accept its terms | proposed | 2026-11-27 |
| [0082](0082-an-agent-outside-studio-asks-the-ide-agent.md) | An agent outside Studio asks the coding agent in a project's IDE session | proposed | 2026-12-03 |
| [0085](0085-an-organization-runs-within-limits-the-platform-sets.md) | An organization runs within limits the platform sets, counted by quota-enforcement, and BSS becomes their source later | proposed | 2026-12-07 |
| [0086](0086-a-vendor-shares-a-project-with-a-company-as-versions-of-copied-parts.md) | A vendor shares a project with a company, as versions of the parts it chose, each copied when published | proposed | 2026-12-15 |
| [0087](0087-an-organization-asks-for-a-git-space-and-studio-provisions-it.md) | An organization asks for a Git space in the installation Git, and Studio provisions it once a platform administrator approves | proposed | 2026-12-15 |
| [0088](0088-a-projects-dependency-map-is-a-kit-read-from-its-own-repositories.md) | A project's dependency map is a kit of its own, read from the project's repositories and documents | proposed | 2026-12-15 |
| [0089](0089-a-projects-build-is-derived-from-its-repositories.md) | A project's build is derived from its repositories: the plan is read, the build configuration is chosen | proposed | 2026-12-16 |
| [0090](0090-gitea-is-a-kit-and-an-organization-chooses-its-ci.md) | Gitea is a kit, and an organization chooses its CI: Gitea Actions or Studio's own | proposed | 2026-12-16 |
| [0091](0091-testing-is-a-kit-and-tests-run-on-ci-or-in-studios-pods.md) | Testing is a kit, and tests run on CI or in Studio's pods | proposed | 2026-12-16 |
| [0092](0092-the-core-guarantees-the-audit-and-the-audit-kit-keeps-it.md) | The core guarantees the audit, and the `audit` kit keeps, reads and exports it | accepted | 2026-12-17 |
| [0093](0093-the-ide-is-a-micro-frontend-in-the-portals-document-not-a-frame.md) | The IDE is a micro-frontend in the portal's document, not a frame | proposed | 2026-12-18 |
| [0094](0094-an-outside-client-drives-the-sessions-agent-through-studio.md) | An outside client drives the session's coding agent through Studio: ADR-0082's agent runs, extended to OpenCode, conversations, a stream and approvals, Construct Browser's chat first | proposed | 2026-12-18 |
| [0095](0095-a-kit-market-is-a-service-of-its-own-and-a-source-of-shelves.md) | A kit market is a service of its own, and a Studio installation reads it as one more source of shelves | proposed | 2026-12-21 |
| [0096](0096-a-session-can-run-in-a-virtual-machine-on-openstack-or-in-the-cluster-through-kubevirt.md) | A Studio session can run in a virtual machine, on OpenStack or in the cluster through KubeVirt | proposed | 2026-12-21 |
| [0097](0097-pull-requests-and-ci-cd-on-gitea.md) | Pull requests and CI/CD on Gitea | proposed | 2026-12-21 |

ADR-0017 is not on `main`. It is "We own the settings gear for now", written on
the unmerged branch `AndrejK666/settings-follow-the-person`, and ADR-0018 cites
it; the number stays reserved for that record.

## Renumbered records

Until 2026-09-24 ADRs lived in two trees, `docs/adr/` (product and shell
decisions) and `studio-backend/docs/adr/` (backend-domain decisions), and five
numbers were used twice. The two trees are now this one directory. Every number
that was unique across both kept it; in each collision the earlier record kept
the number and the later one moved to the next free number, in date order.
Cross-references in the repository's Markdown were updated to the new numbers.

| Old | New | Record | Was in | Kept the old number |
|---|---|---|---|---|
| ADR-0010 | ADR-0022 | Backend-to-backend bridge between studio-backend and the Theia IDE (2026-08-24) | `docs/adr/` | ADR-0010, a project is an AM tenant (2026-08-23) |
| ADR-0006 | ADR-0023 | A canonical Studio user, its sign-in methods, and the identity mapper (2026-09-04) | `studio-backend/docs/adr/` | ADR-0006, rebuild the portal on FrontX (2026-08-11) |
| ADR-0012 | ADR-0024 | The Studio domain model lives in Graph Storage and the type registry (2026-09-08) | `docs/adr/` | ADR-0012, self-service identity resolution (2026-09-07) |
| ADR-0014 | ADR-0025 | The person is the key on the request path, not the login (2026-09-10) | `studio-backend/docs/adr/` | ADR-0014, a document type is a component (2026-09-08) |
| ADR-0013 | ADR-0026 | One push channel to the portal, and it is not anyone's protocol (2026-09-11) | `docs/adr/` | ADR-0013, the types-registry / graph-storage split (2026-09-08) |

These records moved from `studio-backend/docs/adr/` without a new number:
0001, 0002, 0003, 0005, 0012, 0013, 0014, 0015 and 0016.

On 2026-10-06 source comments in code and configuration were updated the same
way: a citation that meant a renumbered record now carries its new number
(ADR-0022 for the Theia bridge, ADR-0023 for the canonical user, ADR-0025 for
the person resolver, ADR-0026 for the push channel). An `ADR-0006`, `ADR-0010`,
`ADR-0012`, `ADR-0013` or `ADR-0014` left in the code means the record that
kept the number. Citations that matched neither record were pointed at the ADR
that makes the claim, or dropped. The Gearbox Studio views (`kits/ide/theia/gearbox-studio/`)
cite Gearbox's own ADRs, and do so by their `cpt-gearbox-adr-…` ids.
