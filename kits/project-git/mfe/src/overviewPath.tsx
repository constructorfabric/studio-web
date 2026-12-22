/**
 * The project's path on its Overview -- sources to running product -- as the
 * Git kit's contribution to the `project.overview.lead` slot (the top of the
 * main column). It was the Overview's own; a Studio with no kits has no path to walk, so the kit that
 * brings the repositories brings it (2026-12-01).
 *
 * The stages are the server's (`GET /studio-organizations/v1/project-status`,
 * `project_path.rs`): each with its number, its tab and its kit, as the kit
 * that brings it declares them. A status with no stages has no path to draw.
 */

import React from 'react';
import { apiRegistry, useApiQuery, useSharedProperty } from '@gears-frontx/react';
import {
  anchorKitThemeOnShadowHost,
  isRunEndingFor,
  STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT,
  StudioMfeLifecycle,
  useStudioEventRefresh,
} from '@constructor-studio/mfe-shared';
import { ProjectPath, stagesOf } from '@constructor-studio/mfe-shared/path';
import kitTheme from '@gears-frontx/ui-kit/theme.css?inline';
import { ProjectPathApiService } from './api/ProjectPathApiService';
import { mfeApp } from './init';

/** As the Overview reads the status: a minute, unless a run ends. */
const STATUS_FRESH_MS = 60_000;

export function OverviewPath({ projectId }: { projectId: string }) {
  const read = useApiQuery(apiRegistry.getService(ProjectPathApiService).status({ projectId }), {
    staleTime: STATUS_FRESH_MS,
  });
  useStudioEventRefresh(isRunEndingFor(projectId), () => void read.refetch());
  if (!read.data) return null;
  const stages = stagesOf(read.data.stages);
  if (!stages) return null;
  return (
    <div data-overview-path>
      <ProjectPath stages={stages} />
    </div>
  );
}

function ProjectOverviewPath() {
  const project = useSharedProperty(STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT);
  if (typeof project !== 'string' || !project) return null;
  return <OverviewPath key={project} projectId={project} />;
}

class OverviewPathLifecycle extends StudioMfeLifecycle {
  constructor() {
    super(mfeApp, anchorKitThemeOnShadowHost(kitTheme));
  }

  protected renderContent(): React.ReactNode {
    return <ProjectOverviewPath />;
  }
}

export default new OverviewPathLifecycle();
