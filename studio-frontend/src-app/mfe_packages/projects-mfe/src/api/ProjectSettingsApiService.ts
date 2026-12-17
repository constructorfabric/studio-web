/**
 * What Project › Settings reads and changes, each through the route the
 * matching studio-mcp tool calls, so the screen shows what an agent reads:
 *
 * - the project's own settings (`project_settings`, `project_settings_set`:
 *   `/studio-organizations/v1/project-settings`);
 * - where its builds run: the organization's CI (`organization_ci`,
 *   ADR-0090) and the project's build configuration (`build_setup`,
 *   `build_setup_configure`, ADR-0089; the Delivery kit's studio-environments);
 * - the kits that apply to it (`kits_installed`, `kits_catalog`,
 *   `kit_project_install`, `kit_project_uninstall`: studio-kits).
 */

import { BaseApiService, RestEndpointProtocol, RestProtocol } from '@gears-frontx/react';

/** A project's own settings (`ProjectSettingsDto`). */
export interface ProjectSettings {
  project_id: string;
  name: string;
  /** What the project is for; null when nobody wrote one. */
  description: string | null;
  /** Both null when no icon was chosen. */
  icon_glyph: string | null;
  icon_color: string | null;
  /** Every glyph and colour an icon may take. */
  glyphs: string[];
  colors: string[];
  /**
   * Archived: read only, every write that names it refused with
   * `PROJECT_ARCHIVED` until it is restored. Absent from a server before
   * archiving.
   */
  archived?: boolean;
}

/** `PUT /studio-organizations/v1/project-archive`'s answer. */
export interface ProjectArchive {
  project_id: string;
  archived: boolean;
  changed_at: string | null;
  changed_by: string | null;
}

/** A change of the settings: each field left out stays as it is. */
export interface ProjectSettingsChange {
  name?: string;
  /** Empty clears it. */
  description?: string;
  /** With `icon_color`; both empty clear the icon. */
  icon_glyph?: string;
  icon_color?: string;
}

/** One CI an organization may choose (`OrganizationCiOptionDto`). */
export interface OrganizationCiOption {
  ci: string;
  requires_kit?: string | null;
  available: boolean;
}

/** Where an organization's builds run (`OrganizationCiDto`, ADR-0090 §3). */
export interface OrganizationCi {
  /** What was chosen: `studio` or `gitea-actions`. */
  ci: string;
  /** What is in force: `studio` while a kit the choice needs does not apply. */
  effective_ci: string;
  /** The `build_on` kind a project that chose none builds on: `environment` or `ci`. */
  build_on: string;
  options: OrganizationCiOption[];
}

/** Where a build runs or publishes (ADR-0089). */
export interface BuildPlace {
  kind: 'environment' | 'ci';
  environment_id?: string | null;
}

/** The chosen half of a project's build; everything else in it is sent back as read. */
export interface BuildConfiguration {
  build_on?: BuildPlace | null;
  publish_to?: BuildPlace | null;
  parts?: unknown[];
}

/** What Settings reads of `GET /studio-environments/v1/build-setup`. */
export interface BuildSetup {
  parts: { id: string }[];
  configuration: BuildConfiguration;
  /** The `build_on` kind the project builds on while it chose none (the organization's CI). */
  build_on_default?: string;
}

/** One installation (`InstalledKitDto`), as Settings reads it. */
export interface InstalledKit {
  kit_slug: string;
  version: string;
  /** `base` (the platform's), `organization`, or `project` (this project's own). */
  kind: 'base' | 'organization' | 'project';
  /**
   * A kit the organization's edition requires: never turned off. Absent from a
   * server before editions' required kits (#1222).
   */
  required?: boolean;
  available_in_deployment?: boolean;
}

/** `GET /studio-kits/v1/installed-kits?project_id=`. */
export interface InstalledKits {
  base: InstalledKit[];
  organization: InstalledKit[];
  project?: InstalledKit[];
  effective: InstalledKit[];
}

/** A screen a kit brings. */
export interface KitScreen {
  kind: 'tab' | 'section';
  level: string;
  label: string;
}

/** What Settings reads of a catalogue entry: its name, where it may be installed, the tabs it adds. */
export interface CatalogKit {
  slug: string;
  name: string;
  /** The levels the kit places screens on; `project` among them makes it installable for one project. */
  levels?: string[];
  available_in_deployment?: boolean;
}

export interface CatalogPage {
  items: CatalogKit[];
  details?: { kit: CatalogKit; contents: { screens: KitScreen[]; model?: { tabs: { level: string; label: string }[] } } }[] | null;
}

const project = (projectId: string) => new URLSearchParams({ project_id: projectId }).toString();

export class ProjectSettingsApiService extends BaseApiService {
  constructor() {
    const restProtocol = new RestProtocol({ timeout: 30000 });
    const restEndpoints = new RestEndpointProtocol(restProtocol);
    super({ baseURL: '/cf' }, restProtocol, restEndpoints);
  }

  private get rest() {
    return this.protocol(RestEndpointProtocol);
  }

  readonly settings = this.protocol(RestEndpointProtocol).queryWith<ProjectSettings, { projectId: string }>(
    ({ projectId }) => `/studio-organizations/v1/project-settings?${project(projectId)}`
  );

  readonly organizationCi = this.protocol(RestEndpointProtocol).queryWith<OrganizationCi, { organizationId: string }>(
    ({ organizationId }) => `/studio-organizations/v1/ci?${new URLSearchParams({ organization_id: organizationId })}`
  );

  readonly buildSetup = this.protocol(RestEndpointProtocol).queryWith<BuildSetup, { projectId: string }>(
    ({ projectId }) => `/studio-environments/v1/build-setup?${project(projectId)}`
  );

  /** The WHOLE configuration replaces the kept one, as `build_setup_configure` does. */
  configureBuild(projectId: string) {
    return this.rest.mutation<BuildSetup, BuildConfiguration>(
      'PUT',
      `/studio-environments/v1/build-setup/configuration?${project(projectId)}`
    );
  }

  readonly installedKits = this.protocol(RestEndpointProtocol).queryWith<InstalledKits, { projectId: string }>(
    ({ projectId }) => `/studio-kits/v1/installed-kits?${project(projectId)}`
  );

  /** The whole catalogue with what each kit brings: the gear pages at 200, and holds far fewer. */
  readonly kitCatalog = this.protocol(RestEndpointProtocol).query<CatalogPage>('/studio-kits/v1/catalog?limit=200&include=contents');

  installKit(slug: string, projectId: string) {
    return this.rest.mutation<InstalledKit, Record<string, never>>(
      'PUT',
      `/studio-kits/v1/project-kits/${encodeURIComponent(slug)}?${project(projectId)}`
    );
  }

  removeKit(slug: string, projectId: string) {
    return this.rest.mutation<void, void>(
      'DELETE',
      `/studio-kits/v1/project-kits/${encodeURIComponent(slug)}?${project(projectId)}`
    );
  }

  /** Archive the project or restore it (`project_archive_set`). */
  setArchived(projectId: string) {
    return this.rest.mutation<ProjectArchive, { archived: boolean }>(
      'PUT',
      `/studio-organizations/v1/project-archive?${project(projectId)}`
    );
  }

  saveSettings(projectId: string) {
    return this.rest.mutation<ProjectSettings, ProjectSettingsChange>(
      'PUT',
      `/studio-organizations/v1/project-settings?${project(projectId)}`
    );
  }
}
