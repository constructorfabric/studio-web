---
type: adr
status: accepted
date: 2026-11-19
---

# ADR-0073: A project type is a kit's subtype of Project

**ID**: `cpt-studio-adr-project-type-subtype`

Status: **accepted** (2026-12-16, Amendment 5) · Date: 2026-11-19 · Builds on ADR-0070 (a kit brings the types its screens show, as an overlay on the organization's model), ADR-0071 (a kit claims its gear types; `requires`) · **Amends** ADR-0071 (how a kit is a project type) · Feature: [`docs/feature/project-create.md`](../feature/project-create.md)

## Table of Contents

<!-- toc -->

- [Context and Problem Statement](#context-and-problem-statement)
- [Considered Options](#considered-options)
- [Decision Outcome](#decision-outcome)
  - [1. The subtype](#1-the-subtype)
  - [2. A project type is found, not flagged](#2-a-project-type-is-found-not-flagged)
  - [3. Its model is every organization's](#3-its-model-is-every-organizations)
  - [4. What a creation of the type does](#4-what-a-creation-of-the-type-does)
  - [5. What comes next](#5-what-comes-next)
  - [6. What a project records](#6-what-a-project-records)
- [Amendment 1: the project's object is its subtype](#amendment-1-the-projects-object-is-its-subtype)
- [Amendment 2: an organization's own project types](#amendment-2-an-organizations-own-project-types)
- [Amendment 3: a kit may declare several project types](#amendment-3-a-kit-may-declare-several-project-types)
- [Amendment 4: a vendor is an organization, not a project type](#amendment-4-a-vendor-is-an-organization-not-a-project-type)
- [Amendment 5: accepted, with the kit decisions of 2026-12-15](#amendment-5-accepted-with-the-kit-decisions-of-2026-12-15)
- [Consequences](#consequences)
- [Confirmation](#confirmation)
- [Open questions](#open-questions)

<!-- /toc -->

## Context and Problem Statement

The New project wizard offered a project type (Gears, Constructor Research: built-in
kits marked `project_type: true`) and, beside it, a starting point: Start from scratch or
Import existing work, the latter a second step that picked repositories. The two
questions overlapped. The type already says what the project is for and so what it needs
first; Import existing work was one of those needs (connecting repositories), and the
project's Sources section does it better (connect, Change branch) once the project
exists. A third type is coming (`mna`, studio-web#1024), so whatever a type decides has
to be data its kit carries, not wizard code (ADR-0068: everything outside the shell is a
kit; nothing is hardcoded per project).

A kit already extends the organization's domain model with its own types (ADR-0070
overlays). A project's type is the most natural such type: a kind of Project with
attributes of its own.

## Considered Options

- **Keep the flag, add the creation rules beside it.** Smallest change, but the type stays
  a word in `project.config` that the model does not know, and a kit is a project type
  because it says so.
- **The type is a subtype of Project in the kit's overlay** (chosen). The model knows each
  type, its attributes are fields, and "is a project type" follows from the model.
- **Put the creation rules on the overlay's type.** The overlay is the domain model's format
  (`deny_unknown_fields`, read by studio-domain-model); creation steps and screens to open
  are not the model's business. They go in the kit manifest, beside the overlay, as other
  kit sections (`inbox`, `screens`) do.

## Decision Outcome

### 1. The subtype

A project-type kit declares, in its `model.types`, one type of its own that
`extends: "project"` (the core Project type, `gts.cf.studio.domain.project.v1~`). The
overlay installer already resolves `extends` against the organization's model; the new
entity is `<slug>-project` and inherits Project's fields, adding its own. Its GTS id is
chained onto Project's: `gts.cf.studio.domain.project.v1~cf.studio.kit_<slug>.project.v1~`
(`OverlayType::gts_in`; any kit-own type that `extends` another is catalogued this way).
The subtype is the kit's own type, so it needs no claim (ADR-0071 claims are for a gear's
types).

### 2. A project type is found, not flagged

A kit is a project type when its overlay derives ~~exactly one~~ a type from `project`
(`KitManifest::project_subtype`). `project_type: true` may still be written, as a cache: a
manifest that says it without the subtype is refused~~, and two subtypes in one kit are
refused~~ (since Amendment 3 a kit may declare several, each a project type). A project type names the `project` level. `GET
/studio-organizations/v1/project-creation-types` lists the built-in project types: each
type's id, its kit's slug, the type's name and description, and §4 and §5.

### 3. Its model is every organization's

A kit that brings a model is not installed for one project only (the model is the
organization's, ADR-0067 §6, `MODEL_KIT_NOT_FOR_PROJECT`). A
project type is installed for one project by definition, so the built-in project types are
the exception: their overlays are carried by every organization's model (the
reconciliation keeps and syncs them like base kits'), and installing one in a project
applies its overlay first when the organization's model lacks it.

### 4. What a creation of the type does

The manifest's `project_creation` section (only on a project type) says:

- `mode` — `greenfield` (default) or `modernize`, what `project.config` `mode` starts with;
- `steps` — which optional creation steps it takes, of `repository`, `sources`, `scaffold`,
  `prd` (`scaffold` needs `repository`). Absent section: all of them, as before.

`POST project-creations` with `project_type_kit` takes the type's mode when the request
sends none, refuses a request for a step the type does not take (`sources`, `repository`,
`starter_gear`, `prd: true`), and writes a PRD from the brief only when the type takes
`prd`. The wizard asks for a name, the type, a goal and shows the owner; nothing else.

### 5. What comes next

`project_creation.next_steps` lists, in order, what the person does once the project
exists: `id`, `label`, `description`, `route` (the shell screen where it is done) and,
optionally, `done_when`, a step of the project's path (`GET project-status`
`path[].step`) whose being done makes this one done. The project's Overview shows the
steps that are neither done nor dismissed; a dismissal is kept in `project.config`
`next_steps_dismissed`, for the whole team. Gears: connect the repositories (Sources, done
with `repos`), compose the product (Product, done with `product`). Constructor Research:
connect a Research project (Constructor Research, dismissed), build and run it there
(Releases, done with `build`).

### 6. What a project records

`project.config` gets `project_type_id` (the subtype's GTS id) beside `project_type_kit`
(the kit's slug, which existing readers know). The creation's last step, `model`, gives
the project's object in the model (`project`, keyed `self`, written as
studio-domain-model's tenant sweep writes it) `project_type_id` and `project_type` (the
subtype's entity), keeping whatever else is on it. Projects created before this keep no
type and stay plain Projects; nothing is migrated.

## Amendment 1: the project's object is its subtype

Date: 2026-11-19 · studio-web#1118 · Supersedes §6's "keeps the storage type
`project`" and Open question 1.

- **The id is a valid GTS segment.** A derived kit type's id is chained as
  `cf.studio.kit_<slug>.<name>.v1~` (vendor `cf`, package `studio`, namespace
  `kit_<slug>`), not `cf.studio.kit.<slug>.<name>.v1~`: six tokens are refused by
  the GTS parser, and the subtype is now registered with graph-storage
  (`derived_type_gts`). A kit's own type that extends nothing keeps
  `gts.cf.studio.kit.<slug>.<name>.v1~`, which is only catalogued.
- **One is-a check.** `Ontology::is_project` ("is type X a Project"): the type is
  `project`, its `extends` chain reaches `project`, or its GTS id starts with
  Project's (`is_project_type_id`). Readers ask `Ontology::type_ids_of("project")`,
  Project's id plus every subtype's chained id, and never compare to the string
  `project`: the tenant sweep, `POST /query` (and MCP `domain_query`, the inbox,
  the kits' phase reads), `GET /objects` and the port's `list`/`list_in`, the
  objects graph, search, the type counts, a kit's "still inhabited" check and a
  field rename's migration. A row reports the subtype as its `entity`.
- **The object is stored as the subtype.** A Project subtype is stored under its
  chained id (`Ontology::type_id_of`; every other type keeps the flat id its
  entity gives). Its registered schema derives from Project's and declares the
  subtype's own fields, so graph-storage validates them on every write across the
  derivation chain; Project's own payload stays open. The chain is four segments
  (node / owned_node / project / subtype), so Studio's graph-storage runs with
  `ontology_max_chain_depth: 4`.
- **Writes find it.** A write to `project` keyed like a stored subtype object
  (`self` in the project's scope: the attributes cards, the kits' phase) lands on
  that object; no plain one is made beside it.
- **Retyping.** graph-storage never changes a node's type and an object's id is
  derived from its type, so `retype_object` writes the subtype object, moves the
  plain one's relations to it and marks the plain one deleted. The creation's
  `model` step stores the project's object this way; the tenant sweep retypes an
  existing plain `project` object that names its type (`project_type`, else
  `project_type_id`) and that the organization's model knows. Both are
  idempotent. `project_type_id` and `project_type` stay on the object for one
  release.

## Amendment 2: an organization's own project types

Date: 2026-11-19 · studio-web#1119 · Answers Open question 2.

- **Per organization.** An organization's project types are the built-in ones plus the
  kits it installed from its own shelf whose overlay derives a subtype of Project.
  Installing the kit is the administrator's trust decision; a kit only on the shelf is no
  type. `GET project-creation-types?organization_id=` lists them (built-in first, then the
  organization's by slug) with `shelf` and the `version` a project gets; `POST
  project-creations` accepts only one of them.
- **No code of its own.** Its `project_creation.steps` come from Studio's fixed vocabulary
  (`repository`, `sources`, `scaffold`, `prd`), checked when the manifest is read and again
  at install.
- **Next steps open real screens.** Each `next_steps[].route` must be one of the shell's
  sections, a built-in kit's screen or the kit's own; otherwise the organization install
  is refused with the route and the screens it may use.
- **The organization's version.** The creation's `kits` step installs the kit in the new
  project at the version the organization installed, not the shelf's latest commit (the
  manifest kept for that installation after a refresh is used).

## Amendment 3: a kit may declare several project types

Date: 2026-12-14 · studio-web#1193 · Replaces the "two subtypes in one kit are refused"
rule of §2.

**Why.** Glasshouse's Vendor code kit has two sides of one piece of work: the company's
project on its vendor's code ("Work on vendor code") and the vendor's product shared with
companies ("Vendor product"). They share the kit's gear (studio-vendor-code), its MFE and
its snapshots; splitting them into two kits only to satisfy the rule duplicated the kit's
plumbing (a second gear binding, a `requires` allow-list exception) and made "a vendor" a
kit install. *(Amendment 4 takes sharing out of the kit's types: a vendor is an
organization. Vendor code keeps a second type, "Existing product", offered to every
organization.)*

- **Several subtypes.** Each type of a kit's overlay that `extends` `project` is a project
  type (`KitManifest::project_subtypes`, in the overlay's order), catalogued as §1 says
  under `gts.cf.studio.domain.project.v1~cf.studio.kit_<slug>.<name>.v1~`. A kit with one
  is unchanged.
- **Each its own creation.** `project_types` in the manifest holds, per type by its
  name, its own `project_creation` (§4, §5, checked the same way, its `field:` steps
  against that type's fields); a type without an entry takes the kit's
  `project_creation`.
- ~~**Granted types.**~~ *Removed by Amendment 4.* An entry may say `granted: true`: the type is offered only to an
  organization a platform administrator granted it
  (`PUT /studio-kits/v1/organization-project-types/{kit}/{type}`, MCP
  `kit_organization_project_type_grant`; `DELETE` / `..._revoke` takes it back). The
  grant is kept on the organization's installed-kits document (`granted_types`, the
  types' GTS ids). Vendor code's `vendor-product` is one: the grant is what makes the
  organization a vendor. Nothing else about the kit changes: it is installed, and
  `requires`, as before (`requires` stays the kit's, not a type's).
- **Choosing one.** `GET project-creation-types` lists each type on its own (`type_id`);
  `POST project-creations` takes `project_type_id` beside `project_type_kit` (the kit's
  first offered type when absent, as for a kit with one), and the creation run installs
  the kit for that type (`install_for_created_project` checks that type is offered).
  `project.config` records `project_type_id`, which the wizard and the Overview read
  first.
- **A tab of one type.** A project-level screen may name the project types it is for
  (`presentation.projectTypes`, GTS ids): the shell shows it only in a project whose
  `project_type_id` is one of them. *(Vendor code's Shared with no longer is one:
  Amendment 4.)*

## Amendment 4: a vendor is an organization, not a project type

Date: 2026-12-15 · Replaces Amendment 3's granted types and Vendor code's "Vendor
product" type.

**Why.** Sharing code with companies is something a vendor organization does, not a kind
of project. Tying it to a project type meant a vendor could share only projects created as
that type, and that a project of any other type (one made before, or of a kit added later)
could never be shared. The grant per organization and type also put a fact about the
organization on its installed kits.

- **The flag.** An organization has a `vendor` flag, false until set. It is one
  account-management metadata row on the organization
  (`gts.cf.core.am.tenant_metadata.v1~cf.studio.organization.vendor.v1~`, not
  inherited), written only by studio-organizations (gear-held: the PDP refuses anybody
  else's write) once it checked the caller is a platform administrator:
  `PUT /studio-organizations/v1/vendor?organization_id=` (`{ "vendor": bool }`; 403
  `PLATFORM_ADMIN_REQUIRED` otherwise), MCP `organization_vendor_set`. Whoever reaches
  the organization reads it: `GET /studio-organizations/v1/vendor?organization_id=`, MCP
  `organization_vendor`. A kit's gear asks through `studio_kit_ports::org::
  OrganizationVendors` (the organization a project hangs under, and whether it is a
  vendor). Admin › Organizations marks a vendor on its row, and a platform administrator
  sets it on the organization's card and when creating one.
- **Any project of a vendor shares.** Vendor code's Shared with is a tab of every project
  in a vendor organization (`presentation.vendorOnly`: the shell shows the tab only where
  the organization in scope is a vendor, and not while that is unknown), whatever the
  project's type. `POST /studio-vendor-code/v1/snapshots` with `project_id` publishes the
  project's code only when the project is the source organization's and that
  organization is a vendor: 403 `NOT_A_VENDOR` for one that is not, 404 for a project the
  caller does not reach, 400 for another organization's project.
  *(ADR-0086 replaces this repository snapshot with a share of the project: versions of the
  parts the vendor chose, accepted by the company.)*
- **Project types are everyone's.** Every project type is offered to every organization
  again; the flag filters none. Vendor code declares two (Amendment 3): "Work on vendor
  code", and **"Existing product"** (`existing-product` in its model,
  `…kit_vendor_code.existing_product.v1~`), a project on the organization's existing
  repositories: their code, specs and domain model. Existing product is a plain create (no
  creation step: the dialog asks for the name, goal and owner); its next steps connect the
  product's repositories (Sources, done with `repos`), check the specs, build the domain
  model and open the IDE. A vendor organization shares it, as any of its projects, from
  Shared with; the type grants nothing.
- **Removed.** The "Vendor product" type (`vendor-product` in Vendor code's model, its
  `project_types` entry and its `default_ref` field), `granted` in `project_types`, the
  organization's `granted_types`, `PUT`/`DELETE
  /studio-kits/v1/organization-project-types/{kit}/{type}` and the MCP tools
  `kit_organization_project_type_grant` / `_revoke`. Nothing had been granted.

## Amendment 5: accepted, with the kit decisions of 2026-12-15

Date: 2026-12-16 · Epic #1197 (wave 0) · Accepts this record with Amendments 1–4.

- **Built.** Amendments 1–4 are implemented: the project's object is its subtype
  (#1118), an organization's own project types (#1119), several project types in one
  kit (#1193, #1194), and the vendor flag (#1196).
- **An organization's project type is within the platform-only scope** (decision 1,
  ADR-0077 Amendment 1). Amendment 2's project type is a manifest and a model overlay
  with no backend of its own, which is what an organization's kit may ship.
- **The Studio range** (decision 2). A shelf kit outside its `kit.json` `studio` range
  offers no project type (`KIT_STUDIO_INCOMPATIBLE`); built.
- **The subtype is in the kit's layer** (decision 3, ADR-0070 Amendment 1). A kit's
  subtypes of Project belong to that kit's layer of the organization's model: an upgrade
  of the kit replaces them there and nowhere else, and once the kit is uninstalled a
  subtype that still has projects is dormant, not removed. Pending with the layered
  model (#1203).

## Consequences

- A kit with only a manifest and an overlay becomes a project type; `mna` needs no code in
  the wizard, the run or the Overview.
- Every organization's model gains the built-in project types' subtypes on its next
  reconciliation.
- ~~The project's object keeps the storage type `project`.~~ Since Amendment 1 it is
  stored as its subtype, and every reader of `project` finds it by the is-a check; the
  subtype's own fields are validated by graph-storage.

## Confirmation

- `kit_registry/manifest_tests.rs`: a kit is a project type by its subtype; the creation
  section is checked.
- `domain_model/kit_overlay_tests.rs`: the subtype inherits Project and is catalogued
  under Project's GTS id.
- `organizations/project_create_tests.rs`, `project_create_rest.rs`: the `model` step and
  the type's answer.
- projects-mfe: the wizard has one step and sends no mode; the Overview's Next steps.

- Amendment 1: `domain_model/project_subtype_tests.rs` (each reader finds a subtype as a
  Project; a write to `project` lands on the subtype object; the retype is idempotent and
  keeps relations), `domain_model/store_graph_tests.rs` (graph-storage refuses an
  invalid subtype field value), `domain_model/mirror_tests.rs` (both readers and the
  counts).

- Amendment 3: `kit_registry/manifest_tests.rs` (two types validate, each its own
  creation; `project_types` is checked), `kit_registry/project_types_tests.rs` (both types
  of an organization's kit are offered and a project is created as the second; Vendor
  product is offered only where a platform administrator granted it), the shell's
  `useProjectType.test.ts` and `LevelTabs.test.tsx` (a tab of one type), projects-mfe's
  wizard and `nextSteps` tests (a type picked by its id).

- Amendment 4: `kits/vendor-code/backend` `rest.rs` (a vendor's project is shared, a
  company's is refused with `NOT_A_VENDOR`, another organization's or an unreached one is
  not), `kit_registry/project_types_tests.rs` and `manifest_tests.rs` (Vendor code's two
  types, Existing product among them, offered to every organization and created by id;
  `granted` is no field), `composition_tests.rs` (Glasshouse's New project list is Work on
  vendor code and Existing product), `project_create_rest.rs` (Existing product takes no
  creation step, its repositories connected first after), the `studio_authz_plugin`
  gear-held test (the flag is the gear's to write), the shell's `useOrganizationVendor`
  and `LevelTabs` tests (a vendor-only tab), admin-mfe's `sections.test.tsx` (the Vendor
  mark, the switch and the create's box, for a platform administrator alone).

## Open questions

1. ~~Should the project's object be stored as the subtype itself?~~ Yes: Amendment 1.
2. ~~A project type on an organization's own shelf.~~ Amendment 2.
