import { describe, expect, it, vi } from 'vitest';
import { anchorKitThemeOnShadowHost } from '@constructor-studio/mfe-shared';
import { expectLifecycleApp, lifecycleContent } from '@constructor-studio/shell-sdk/testing';
import kitTheme from '@gears-frontx/ui-kit/theme.css?inline';

// What each draws is its own test's subject (ProjectsRoot.test.tsx and the
// screens'); here they stand in for what each entry mounts.
vi.mock('./init', () => ({ mfeApp: { id: 'projects-mfe-app' } }));
vi.mock('./ProjectsRoot', () => ({ ProjectsRoot: () => null }));
vi.mock('./screens/project-create/NewProjectWizard', () => ({ NewProjectWizard: () => null }));
vi.mock('./screens/workspace-create/NewWorkspaceForm', () => ({ NewWorkspaceForm: () => null }));
vi.mock('./screens/sources-connect/SourcesConnectDialog', () => ({ SourcesConnectDialog: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) =>
  (await import('@constructor-studio/shell-sdk/testing')).withFakeStudioMfeLifecycle(await importOriginal<object>())
);

import { ProjectsRoot } from './ProjectsRoot';
import { NewProjectWizard } from './screens/project-create/NewProjectWizard';
import { NewWorkspaceForm } from './screens/workspace-create/NewWorkspaceForm';
import { SourcesConnectDialog } from './screens/sources-connect/SourcesConnectDialog';
import screenset from './lifecycle';
import projectOverlay from './overlayLifecycle';
import workspaceOverlay from './workspaceOverlayLifecycle';
import sourcesConnect from './sourcesConnectLifecycle';

const entries = [screenset, projectOverlay, workspaceOverlay, sourcesConnect];

describe('projects-mfe lifecycles', () => {
  it('bind the projects app to the screen and to each overlay, each its own instance, with the kit theme', () => {
    expectLifecycleApp(entries, 'projects-mfe-app');
    const theme = anchorKitThemeOnShadowHost(kitTheme);
    for (const entry of entries) expect(Reflect.get(entry, 'theme')).toBe(theme);
  });

  it('draw the projects root, the New project wizard, the New workspace form and Connect source', () => {
    expect(entries.map((entry) => lifecycleContent(entry).types)).toEqual([
      [ProjectsRoot],
      [NewProjectWizard],
      [NewWorkspaceForm],
      [SourcesConnectDialog],
    ]);
  });
});
