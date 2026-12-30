// @vitest-environment node
import { describe, expect, it, vi } from 'vitest';
import { expectMfeInit } from '@constructor-studio/shell-sdk/testing';

const frontx = await vi.hoisted(async () =>
  (await import('@constructor-studio/shell-sdk/testing')).frontxInitDouble('projects-mfe-app')
);
const { services, slices, initWorkspaceEffects } = vi.hoisted(() => ({
  services: {
    AccountsApiService: class AccountsApiService {},
    ConnectorsApiService: class ConnectorsApiService {},
    ProjectSettingsApiService: class ProjectSettingsApiService {},
    ProjectStatusApiService: class ProjectStatusApiService {},
    StudioTasksApiService: class StudioTasksApiService {},
    StudioEventsApiService: class StudioEventsApiService {},
    DomainModelApiService: class DomainModelApiService {},
    TenantRemovalApiService: class TenantRemovalApiService {},
  },
  slices: {
    nav: { name: 'projects/nav' },
    create: { name: 'projects/create' },
    workspace: { name: 'projects/workspace-create' },
    sources: { name: 'projects/sources-connect' },
  },
  initWorkspaceEffects: vi.fn(),
}));

vi.mock('@gears-frontx/react', () => frontx.module);
vi.mock('./api/ProjectStatusApiService', () => ({ ProjectStatusApiService: services.ProjectStatusApiService }));
vi.mock('./api/ProjectSettingsApiService', () => ({ ProjectSettingsApiService: services.ProjectSettingsApiService }));
// These gears' clients are shared with the other MFEs; `init.ts` imports them from the package.
vi.mock('@constructor-studio/mfe-shared', () => ({
  AccountsApiService: services.AccountsApiService,
  ConnectorsApiService: services.ConnectorsApiService,
  StudioTasksApiService: services.StudioTasksApiService,
  StudioEventsApiService: services.StudioEventsApiService,
  DomainModelApiService: services.DomainModelApiService,
  TenantRemovalApiService: services.TenantRemovalApiService,
  authShared: frontx.authShared,
}));
vi.mock('./slices/navSlice', () => ({ NAV_SLICE_KEY: 'projects/nav', navSlice: slices.nav }));
vi.mock('./slices/createSlice', () => ({ createWizardSlice: slices.create }));
vi.mock('./slices/workspaceSlice', () => ({ workspaceCreateSlice: slices.workspace }));
vi.mock('./slices/sourcesConnectSlice', () => ({ sourcesConnectSlice: slices.sources }));
vi.mock('./effects/wizardEffects', () => ({ initWizardEffects: vi.fn() }));
vi.mock('./effects/workspaceEffects', () => ({ initWorkspaceEffects }));
vi.mock('./effects/sourcesConnectEffects', () => ({ initSourcesConnectEffects: vi.fn() }));

describe('projects-mfe init', () => {
  it('registers every api service before build and every slice after it', async () => {
    // account-management, studio-connector, Project › Settings' own reads and
    // writes, studio-organizations (the project status Overview draws),
    // studio-tasks and studio-events (the runs mfe-shared's readers follow),
    // studio-domain-model (a next step waiting on a project field) and
    // studio-organizations again for deleting the project. Nothing of a kit's:
    // the sources' sync and the documents are the kits' contributions.
    await expectMfeInit(frontx, () => import('./init'), {
      services: [
        services.AccountsApiService,
        services.ConnectorsApiService,
        services.ProjectSettingsApiService,
        services.ProjectStatusApiService,
        services.StudioTasksApiService,
        services.StudioEventsApiService,
        services.DomainModelApiService,
        services.TenantRemovalApiService,
      ],
      plugins: ['effects', 'i18n', 'query-cache-shared', 'auth-shared'],
    });
    const { registerSlice, build } = frontx;
    expect(build.mock.invocationCallOrder[0]).toBeLessThan(Math.min(...registerSlice.mock.invocationCallOrder));
    // No effects initializer: this MFE has no local intents left to turn into
    // `projects/nav` — the shell's properties are what write it.
    expect(registerSlice).toHaveBeenCalledWith(slices.nav);
    // The wizard's slice must exist before the overlay entry mounts, and that
    // entry does not run this module a second time. Its effect carries the two
    // writes, so it is registered on the same schedule. It is wrapped, because
    // it takes the app as well as the dispatch.
    expect(registerSlice).toHaveBeenCalledWith(slices.create, expect.any(Function));
    // Same schedule, same reason: the workspace overlay is a third entry that
    // does not re-run this module, and its effect carries the write.
    expect(registerSlice).toHaveBeenCalledWith(slices.workspace, initWorkspaceEffects);
    // Connect source's slice, for the fourth entry; its effect writes the config.
    expect(registerSlice).toHaveBeenCalledWith(slices.sources, expect.any(Function));
    // The repository sync and a source's Changes are the Git kit's, in its own realm.
    // Specs' slices are the project-specs kit's MFE's (kits/project-specs/mfe).
    const names = registerSlice.mock.calls.map(([slice]) => (slice as { name: string }).name);
    expect(names).not.toEqual(
      expect.arrayContaining([expect.stringMatching(/^projects\/(specsFilter|specsCheck|typeDecision)$/)])
    );
    // Upload documents is the project-specs kit's contribution to Sources, in its own realm.
    expect(names).not.toContain('documents/upload');
    expect(names).not.toContain('artifacts/sync');
    expect(names).not.toContain('projects/sourceShare');
  });
});
