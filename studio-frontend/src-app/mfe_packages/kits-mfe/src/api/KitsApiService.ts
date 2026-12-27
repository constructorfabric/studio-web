/**
 * The kit library and the installer (ADR-0068 §4–5, ADR-0069 §4), over the
 * `studio-kits` gear: the catalogue, what an organization has installed, and
 * installing a kit as a base kit (the platform, for every organization) or
 * for one organization.
 */

import { BaseApiService, RestEndpointProtocol, RestProtocol } from '@gears-frontx/react';
import { domainTypes, type DomainTypesResponse, type ScreenPreview } from '@constructor-studio/mfe-shared';
import type { KitInstallation, ProjectRepository } from '../model/ideKits';

export const KITS_API_BASE_URL = '/cf/studio-kits/v1';

/** One kit in the catalogue (`KitDto`). */
export interface CatalogKit {
  slug: string;
  name: string;
  description: string;
  publisher: string;
  visibility: string;
  source: string;
  repository_url: string;
  default_version: string;
  manifest_path: string;
  /** `builtin` (in Studio's image), `official`, or `organization`. */
  shelf?: string;
  /** The levels the kit places screens on. */
  levels?: string[];
  /** The kit's icon (#1081): `lucide:<name>`, or an SVG in its bundle (`mfe/<package>/<file>.svg`). */
  icon?: string | null;
  /** Where a bundled `icon` is served (the kit bundle route); null for a lucide one. */
  icon_url?: string | null;
  /**
   * The library's section the kit files itself under (`kit.json` `category`): `planning`, `product`,
   * `delivery`, `research`, `reporting` or `studio`. Null or absent: `other`.
   */
  category?: string | null;
  /**
   * The kit's type, computed by the server from what it brings: `runtime` (its own code runs in
   * Studio), `gears` (built on Studio's gears), `model` (types and rules only) or `material`
   * (files for a checkout only). Absent from a backend before it.
   */
  kind?: KitKind;
  /** Every tier it brings, strongest first. */
  brings?: KitKind[];
  /**
   * Whether this deployment runs the kit (ADR-0079 §5): `false` for a kit linked into Studio that
   * the deployment's composition switched off. Such a kit cannot be installed or used here. Absent
   * from a backend before it: it runs.
   */
  available_in_deployment?: boolean;
  /**
   * The edition this deployment runs, when it cannot run without the kit (#1222): such a kit is
   * not removed (`KIT_REQUIRED_BY_EDITION`). Null or absent for every other kit.
   */
  required_by_edition?: string | null;
}

/** The kit types, strongest first. */
export const KIT_KINDS = ['runtime', 'gears', 'model', 'material'] as const;
export type KitKind = (typeof KIT_KINDS)[number];

/** What a kit claims of one gear (ADR-0071 §2). */
export interface KitGearClaim {
  gear: string;
  types: string[];
  mcp_tools: string[];
  /** Write routes, `METHOD /path`. */
  routes: string[];
  sync_only_with_kit: boolean;
  note?: string | null;
}

export interface CatalogPage {
  items: CatalogKit[];
  total: number;
  /** With `include=contents`: each listed kit with what it brings, in the order of `items`. */
  details?: KitDetail[] | null;
}

/** One installation (`InstalledKitDto`). */
export interface InstalledKit {
  kit_slug: string;
  version: string;
  shelf: string;
  /** `base` (the platform's, for every organization), `organization`, or `project`. */
  kind: 'base' | 'organization' | 'project';
  installed_by?: string | null;
  installed_at?: string | null;
  /** A built-in kit nobody removed: installed by default. */
  by_default?: boolean;
  /** A base kit an organization administrator may uninstall for that organization alone (ADR-0074). */
  removable_by_organization?: boolean;
  /** Whether this deployment runs the kit (ADR-0079 §5), as `CatalogKit.available_in_deployment`. */
  available_in_deployment?: boolean;
  /** As `CatalogKit.required_by_edition`: the edition that cannot run without the kit. */
  required_by_edition?: string | null;
}

/** An edition's level for a kit (#1222): `required` (always on, not removed), `default` (a base kit of
 *  every organization) or `optional` (installed only where somebody asks for it). */
export type KitEditionLevel = 'required' | 'default' | 'optional';

/** One kit of the deployment's edition (`KitEditionKitDto`). */
export interface KitEditionKit {
  slug: string;
  name: string;
  level: KitEditionLevel;
  /** For a required kit: why the edition cannot run without it. */
  reason?: string | null;
  version_range?: string | null;
  version?: string | null;
  /** Whether this deployment runs it (a default or optional kit may be switched off). */
  runs: boolean;
}

/** The deployment's edition and its kit set (`GET /studio-kits/v1/edition`, #1222). */
export interface KitEdition {
  edition: string;
  levels: KitEditionLevel[];
  kits: KitEditionKit[];
  total: number;
}

export interface InstalledKits {
  organization_id: string;
  /** Set when the read named a project. */
  project_id?: string | null;
  base: InstalledKit[];
  organization: InstalledKit[];
  /** What the project installed for itself; empty for an organization's read. */
  project?: InstalledKit[];
  effective: InstalledKit[];
}

/** Whose installations a read is about: an organization, or a project in it. */
export interface InstalledScope {
  organizationId?: string;
  projectId?: string;
}

function scopeQuery({ organizationId, projectId }: InstalledScope): string {
  const q = new URLSearchParams();
  if (projectId) q.set('project_id', projectId);
  else if (organizationId) q.set('organization_id', organizationId);
  return q.toString();
}

/** A field of a kit's model (#1099). */
export interface KitField {
  /** The type it is on, by its model id; null for one listed under its type. */
  on?: string | null;
  name: string;
  type: string;
  description: string | null;
  required: boolean;
  /** `kit` (the kit declares it) or `core` (moved out of Studio's core into the kit). */
  origin: string;
}

/** A relation of a kit's model, between two types by their model ids. */
export interface KitRelation {
  on: string;
  name: string;
  target: string;
  label: string | null;
  verb: string | null;
  origin: string;
}

/** A tab a kit's model shows on a level (a `shows` relation). */
export interface KitModelTab {
  level: string;
  name: string;
  label: string;
  target: string;
}

/** A type a kit brings. `id`, `adopts` and `fields` are absent from a backend before #1099. */
export interface KitTypeInfo {
  gts: string;
  name: string;
  description: string | null;
  /** Its id in the model: `<slug>-<name>`, or the id it declares. */
  id?: string;
  /** Declared by an id Studio's core has: an organization's own (or dormant) one becomes this kit's. */
  adopts?: boolean;
  fields?: KitField[];
}

/** A screen a kit brings. */
export interface KitScreen {
  kind: 'tab' | 'section';
  level: string;
  label: string;
  route: string | null;
  slot: string | null;
  needs?: string[];
}

/** What a kit brings, by the sections of its manifest (ADR-0068 §3, §8). */
export interface KitContents {
  screens: KitScreen[];
  types: KitTypeInfo[];
  rules: { name: string; description: string | null }[];
  functions: { name: string; runtime: 'wasm' | 'agent'; description: string | null }[];
  services: { name: string; description: string | null }[];
  inbox: { id: string; label: string }[];
  mcp_tools: { name: string; description: string | null }[];
  /** What it claims of the gears it stands for; absent from a backend before ADR-0071. */
  gears?: KitGearClaim[];
  permissions: { reads: string[]; writes: string[]; listens: string[] };
  material: { path: string; description: string | null }[];
  kinds: string[];
  docs: string[];
  /** What its model adds beside its own types; absent from a backend before #1099. */
  model?: { fields: KitField[]; relations: KitRelation[]; tabs: KitModelTab[] };
}

/** Where an organization's own kit came from (`KitOriginDto`). */
export interface KitOrigin {
  connection_id: string;
  provider: string;
  /** `owner/name`. */
  repository: string;
  /** The kit's directory; empty for the repository's root. */
  path: string;
  git_ref: string | null;
  /** The commit it is pinned to. */
  commit: string;
  manifest_file: string;
  added_by: string;
  added_at: string;
  refreshed_at: string | null;
}

/** One kit with what is inside it (GET /studio-kits/v1/catalog/{slug}). */
export interface KitDetail {
  kit: CatalogKit;
  contents: KitContents;
  /** Where the description came from: built-in, kit.json, .cf-studio-kit.toml, kit.gdl — or unknown. */
  manifest: string | null;
  /** Set for a kit of an organization's own shelf. */
  origin?: KitOrigin | null;
  /** What its `kit.gdl` is rendered from; null when the kit has an authored one. Absent before the route. */
  gdl_rendered_from?: string | null;
  /** The source manifest `GET /catalog/{slug}/manifest` serves (`kit.json`, `.cf-studio-kit.toml`, `kit.gdl`). */
  source_manifest?: string | null;
}

/** Where a kit is, for the organization's shelf (`ShelfSourceDto`). */
export interface ShelfSource {
  connection_id: string;
  repository: string;
  path?: string;
  ref?: string;
  slug?: string;
}

/** A connection of the organization (studio-connector), as the picker needs it. */
export interface Connection {
  id: string;
  owner_tenant_id: string;
  provider: string;
  label: string;
  account?: string;
  /** personal | workspace | organization */
  scope: string;
}

/** A provider as studio-connector lists it: whether a repository's files can be read through it. */
export interface ConnectionProvider {
  provider: string;
  reads_files: boolean;
}

/**
 * Connections an organization's kit may be read through: its own, shared ones whose provider reads a repository's
 * files (`fileReaders`, from the provider list).
 */
export function shelfConnections(all: Connection[], organizationId: string, fileReaders: ReadonlySet<string>): Connection[] {
  return all.filter((c) => c.owner_tenant_id === organizationId && c.scope !== 'personal' && fileReaders.has(c.provider));
}

/** The providers a repository's files can be read through. */
export function fileReaders(providers: ConnectionProvider[]): Set<string> {
  return new Set(providers.filter((p) => p.reads_files).map((p) => p.provider));
}

const org = (organizationId: string) => new URLSearchParams({ organization_id: organizationId }).toString();

/** The platform root tenant: who holds the platform's connections and its shelf (#1156). */
export const PLATFORM_ROOT_TENANT_ID = '00000000-0000-0000-0000-000000000001';

/**
 * A shelf's route: an organization's own (`organizationId`), or the
 * platform's (`null`, #1156), offered to every organization.
 */
function shelfRoute(organizationId: string | null, rest = ''): string {
  return organizationId ? `/organization-shelf${rest}?${org(organizationId)}` : `/platform-shelf${rest}`;
}

/** The organization's connections (studio-connector), for the "from a repository" picker. */
export class ConnectionsApiService extends BaseApiService {
  constructor() {
    const restProtocol = new RestProtocol({ timeout: 30000 });
    const restEndpoints = new RestEndpointProtocol(restProtocol);
    super({ baseURL: '/cf/studio-connector/v1' }, restProtocol, restEndpoints);
  }

  readonly connections = this.protocol(RestEndpointProtocol).queryWith<{ items: Connection[] }, { organizationId: string }>(
    ({ organizationId }) => `/connections?tenant=${encodeURIComponent(organizationId)}`
  );

  /** The providers this deployment connects to, and what each can do. */
  readonly providers = this.protocol(RestEndpointProtocol).query<{ items: ConnectionProvider[] }>('/providers');
}

/** One picture a build took of a micro-frontend screen: the shared shape (mfe-shared `screenPreviews`). */
export type { ScreenPreview };

const orgParam = (organizationId: string | null) =>
  organizationId ? `organization_id=${encodeURIComponent(organizationId)}` : '';

/**
 * What a kit's page reads beside the kit library (#1099): the pictures a build
 * took of a micro-frontend's screens (the core's previews port, which asks the
 * kits that keep them), and the
 * organization's Studio domain model, for the tabs its model adds to a level.
 */
export class KitPageApiService extends BaseApiService {
  constructor() {
    const restProtocol = new RestProtocol({ timeout: 30000 });
    const restEndpoints = new RestEndpointProtocol(restProtocol);
    super({ baseURL: '/cf' }, restProtocol, restEndpoints);
  }

  readonly screenPreviews = this.protocol(RestEndpointProtocol).queryWith<
    { items: ScreenPreview[]; total: number; providers: string[]; unread: string[] },
    { component: string; organizationId: string | null }
  >(({ component, organizationId }) =>
    [`/studio-user/v1/me/screen-previews?component=${encodeURIComponent(component)}`, orgParam(organizationId)]
      .filter(Boolean)
      .join('&')
  );

  /** The organization's model: the shared data layer's one cached read of it. */
  readonly modelTypes = ({ organizationId }: { organizationId: string }) =>
    domainTypes<DomainTypesResponse>(organizationId);
}

export class KitsApiService extends BaseApiService {
  constructor() {
    const restProtocol = new RestProtocol({ timeout: 30000 });
    const restEndpoints = new RestEndpointProtocol(restProtocol);
    super({ baseURL: KITS_API_BASE_URL }, restProtocol, restEndpoints);
  }

  /** The whole catalogue: the gear pages at 200, and holds far fewer. */
  readonly catalog = this.protocol(RestEndpointProtocol).query<CatalogPage>('/catalog?limit=200&include=contents');

  readonly describe = this.protocol(RestEndpointProtocol).queryWith<KitDetail, { slug: string }>(
    ({ slug }) => `/catalog/${encodeURIComponent(slug)}`
  );

  /** The deployment's edition and each of its kits' level (#1222). */
  readonly edition = this.protocol(RestEndpointProtocol).query<KitEdition>('/edition');

  readonly installed = this.protocol(RestEndpointProtocol).queryWith<InstalledKits, InstalledScope>(
    (scope) => `/installed-kits?${scopeQuery(scope)}`
  );

  installBase(slug: string) {
    return this.protocol(RestEndpointProtocol).mutation<InstalledKit, Record<string, never>>(
      'PUT',
      `/base-kits/${encodeURIComponent(slug)}`
    );
  }

  removeBase(slug: string) {
    return this.protocol(RestEndpointProtocol).mutation<void, void>('DELETE', `/base-kits/${encodeURIComponent(slug)}`);
  }

  installForOrganization(slug: string, organizationId: string) {
    return this.protocol(RestEndpointProtocol).mutation<InstalledKit, Record<string, never>>(
      'PUT',
      `/organization-kits/${encodeURIComponent(slug)}?${org(organizationId)}`
    );
  }

  installForProject(slug: string, projectId: string) {
    return this.protocol(RestEndpointProtocol).mutation<InstalledKit, Record<string, never>>(
      'PUT',
      `/project-kits/${encodeURIComponent(slug)}?${new URLSearchParams({ project_id: projectId })}`
    );
  }

  removeFromProject(slug: string, projectId: string) {
    return this.protocol(RestEndpointProtocol).mutation<void, void>(
      'DELETE',
      `/project-kits/${encodeURIComponent(slug)}?${new URLSearchParams({ project_id: projectId })}`
    );
  }

  /** The organization's own kits, each with its origin. */
  readonly shelf = this.protocol(RestEndpointProtocol).queryWith<{ items: KitDetail[]; total: number }, { organizationId: string }>(
    ({ organizationId }) => `/organization-shelf?limit=200&${org(organizationId)}`
  );

  /** The platform's shelf (#1156): kits added from repositories for every organization. */
  readonly platformShelf = this.protocol(RestEndpointProtocol).query<{ items: KitDetail[]; total: number }>(
    '/platform-shelf?limit=200'
  );

  /** `organizationId` null: the platform's shelf (platform administrators). */
  previewShelfKit(organizationId: string | null) {
    return this.protocol(RestEndpointProtocol).mutation<KitDetail, ShelfSource>('POST', shelfRoute(organizationId, '/preview'));
  }

  addShelfKit(organizationId: string | null) {
    return this.protocol(RestEndpointProtocol).mutation<KitDetail, ShelfSource>('POST', shelfRoute(organizationId));
  }

  refreshShelfKit(slug: string, organizationId: string | null) {
    return this.protocol(RestEndpointProtocol).mutation<KitDetail, Record<string, never>>(
      'POST',
      shelfRoute(organizationId, `/${encodeURIComponent(slug)}/refresh`)
    );
  }

  removeShelfKit(slug: string, organizationId: string | null) {
    return this.protocol(RestEndpointProtocol).mutation<void, void>(
      'DELETE',
      shelfRoute(organizationId, `/${encodeURIComponent(slug)}`)
    );
  }

  /* ── The project's IDE (the installer `cfs` runs in its session) ── */

  /** The kits `cfs` can install: the official shelf only (the IDE allow-lists them). */
  readonly ideCatalog = this.protocol(RestEndpointProtocol).query<CatalogPage>('/catalog?shelf=official&limit=200');

  readonly ideInstallations = this.protocol(RestEndpointProtocol).queryWith<
    { items: KitInstallation[]; total: number },
    { projectId: string }
  >(({ projectId }) => `/projects/${encodeURIComponent(projectId)}/installations?limit=200`);

  /** 503 while the project has no running IDE session. */
  readonly ideRepositories = this.protocol(RestEndpointProtocol).queryWith<
    { items: ProjectRepository[]; total: number },
    { projectId: string }
  >(({ projectId }) => `/projects/${encodeURIComponent(projectId)}/repositories?limit=200`);

  requestIdeInstallation(projectId: string) {
    return this.protocol(RestEndpointProtocol).mutation<
      KitInstallation,
      { kit_slug: string; version: string; install_mode: 'copy'; scope: 'project' | 'all-repositories' }
    >('POST', `/projects/${encodeURIComponent(projectId)}/installations`);
  }

  /** Writes the kit into one repository through the running IDE. */
  materializeIdeInstallation(projectId: string, slug: string) {
    return this.protocol(RestEndpointProtocol).mutation<KitInstallation, { repository_id?: string }>(
      'POST',
      `/projects/${encodeURIComponent(projectId)}/installations/${encodeURIComponent(slug)}/materialize`
    );
  }

  /** Writes the kit wherever its scope says; repositories already at the version are skipped. 503 without a session. */
  reconcileIdeInstallation(projectId: string, slug: string) {
    return this.protocol(RestEndpointProtocol).mutation<KitInstallation, Record<string, never>>(
      'POST',
      `/projects/${encodeURIComponent(projectId)}/installations/${encodeURIComponent(slug)}/reconcile`
    );
  }

  removeIdeInstallation(projectId: string, slug: string) {
    return this.protocol(RestEndpointProtocol).mutation<void, void>(
      'DELETE',
      `/projects/${encodeURIComponent(projectId)}/installations/${encodeURIComponent(slug)}`
    );
  }

  removeFromOrganization(slug: string, organizationId: string) {
    return this.protocol(RestEndpointProtocol).mutation<void, void>(
      'DELETE',
      `/organization-kits/${encodeURIComponent(slug)}?${org(organizationId)}`
    );
  }
}
