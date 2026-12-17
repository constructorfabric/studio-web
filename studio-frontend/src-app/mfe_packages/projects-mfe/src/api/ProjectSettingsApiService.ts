/**
 * What Project › Settings reads and changes, each through the route the
 * matching studio-mcp tool calls, so the screen shows what an agent reads:
 *
 * - the project's own settings (`project_settings`, `project_settings_set`:
 *   `/studio-organizations/v1/project-settings`).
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

  saveSettings(projectId: string) {
    return this.rest.mutation<ProjectSettings, ProjectSettingsChange>(
      'PUT',
      `/studio-organizations/v1/project-settings?${project(projectId)}`
    );
  }
}
