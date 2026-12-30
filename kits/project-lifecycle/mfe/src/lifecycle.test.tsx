import { describe, expect, it, vi } from 'vitest';
import { OrganizationProvider, WorkspaceProvider } from '@constructor-studio/mfe-shared';
import { expectLifecycleApp, lifecycleContent } from '@constructor-studio/shell-sdk/testing';

vi.mock('./init', () => ({ mfeApp: { id: 'project-templates-mfe-app' } }));
vi.mock('./screens/project-templates/ProjectTemplatesScreen', () => ({ ProjectTemplatesScreen: () => null }));
vi.mock('./TimelineRoot', () => ({ TimelineRoot: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) =>
  (await import('@constructor-studio/shell-sdk/testing')).withFakeStudioMfeLifecycle(await importOriginal<object>())
);

import { ProjectTemplatesScreen } from './screens/project-templates/ProjectTemplatesScreen';
import { TimelineRoot } from './TimelineRoot';
import templates from './lifecycle';
import timeline from './timelineLifecycle';

describe('project-templates-mfe lifecycles', () => {
  it('bind the kit app to each entry the shell mounts: Project templates and Timeline', () => {
    expectLifecycleApp([templates, timeline], 'project-templates-mfe-app');
  });

  it('draw their own screen, Project templates under the organization and workspace in scope', () => {
    expect(lifecycleContent(templates).types).toEqual([OrganizationProvider, WorkspaceProvider, ProjectTemplatesScreen]);
    expect(lifecycleContent(timeline).types).toEqual([TimelineRoot]);
  });
});
