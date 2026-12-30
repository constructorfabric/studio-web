// @vitest-environment node
import { afterEach, describe, expect, it, vi } from 'vitest';

const build = vi.fn();
const use = vi.fn();
const createFrontX = vi.fn(() => ({
  use,
}));
const registerSlice = vi.fn();
const register = vi.fn();
const initialize = vi.fn();
const effects = vi.fn(() => 'effects-plugin');
const queryCacheShared = vi.fn(() => 'query-cache-shared-plugin');
const authShared = vi.fn(() => 'auth-shared-plugin');
const i18n = vi.fn(() => 'i18n-plugin');

vi.mock('@gears-frontx/react', () => ({
  createFrontX,
  registerSlice,
  apiRegistry: {
    register,
    initialize,
  },
  effects,
  i18n,
  queryCacheShared,
}));

vi.mock('./api/ProjectStatusApiService', () => ({
  ProjectStatusApiService: class ProjectStatusApiService {},
}));

vi.mock('./api/ProjectSettingsApiService', () => ({
  ProjectSettingsApiService: class ProjectSettingsApiService {},
}));

// These gears' clients are shared with the other MFEs now; `init.ts` imports
// them from the package, and nothing else in this test's graph pulls the
// package at runtime (the wire types are type-only imports and erase).
vi.mock('@constructor-studio/mfe-shared', () => ({
  AccountsApiService: class AccountsApiService {},
  ConnectorsApiService: class ConnectorsApiService {},
  StudioTasksApiService: class StudioTasksApiService {},
  StudioEventsApiService: class StudioEventsApiService {},
  DomainModelApiService: class DomainModelApiService {},
  TenantRemovalApiService: class TenantRemovalApiService {},
  authShared,
}));

vi.mock('./slices/navSlice', () => ({
  NAV_SLICE_KEY: 'projects/nav',
  navSlice: { name: 'projects/nav' },
}));

vi.mock('./slices/createSlice', () => ({
  createWizardSlice: { name: 'projects/create' },
}));

vi.mock('./slices/workspaceSlice', () => ({
  workspaceCreateSlice: { name: 'projects/workspace-create' },
}));

vi.mock('./slices/sourcesConnectSlice', () => ({
  sourcesConnectSlice: { name: 'projects/sources-connect' },
}));

vi.mock('./effects/wizardEffects', () => ({
  initWizardEffects: vi.fn(),
}));

vi.mock('./effects/workspaceEffects', () => ({
  initWorkspaceEffects: vi.fn(),
}));


vi.mock('./effects/sourcesConnectEffects', () => ({
  initSourcesConnectEffects: vi.fn(),
}));

describe('projects-mfe init', () => {
  afterEach(() => {
    vi.clearAllMocks();
    vi.resetModules();
    use.mockImplementation(() => ({ use, build }));
    build.mockReturnValue({ id: 'projects-mfe-app' });
  });

  it('registers every api service before build and every slice after it', async () => {
    use.mockImplementation(() => ({ use, build }));
    const expectedApp = { id: 'projects-mfe-app' };
    build.mockReturnValue(expectedApp);

    const { initWorkspaceEffects } = await import('./effects/workspaceEffects');
    const module = await import('./init');

    // account-management, studio-connector, studio-tasks and studio-events
    // (the runs mfe-shared's readers follow), studio-organizations (the
    // project status Overview draws), studio-domain-model (a next step waiting
    // on a project field), studio-organizations again for deleting the
    // project, and Project › Settings' own reads and writes. Nothing of a
    // kit's: the sources' sync and the documents are the kits' contributions.
    expect(register).toHaveBeenCalledTimes(8);
    expect(initialize).toHaveBeenCalledTimes(1);
    expect(createFrontX).toHaveBeenCalledTimes(1);
    expect(effects).toHaveBeenCalledTimes(1);
    expect(queryCacheShared).toHaveBeenCalledTimes(1);
    expect(authShared).toHaveBeenCalledTimes(1);
    expect(i18n).toHaveBeenCalledTimes(1);
    expect(use.mock.calls).toEqual(
      expect.arrayContaining([
        ['effects-plugin'],
        ['i18n-plugin'],
        ['query-cache-shared-plugin'],
        ['auth-shared-plugin'],
      ])
    );
    expect(build).toHaveBeenCalledTimes(1);
    // No effects initializer: this MFE has no local intents left to turn into
    // `projects/nav` — the shell's properties are what write it.
    expect(registerSlice).toHaveBeenCalledWith({ name: 'projects/nav' });
    // The wizard's slice must exist before the overlay entry mounts, and that
    // entry does not run this module a second time. Its effect carries the two
    // writes, so it is registered on the same schedule. It is wrapped, because
    // it takes the app as well as the dispatch.
    expect(registerSlice).toHaveBeenCalledWith(
      { name: 'projects/create' },
      expect.any(Function)
    );
    // Same schedule, same reason: the workspace overlay is a third entry that
    // does not re-run this module, and its effect carries the write.
    expect(registerSlice).toHaveBeenCalledWith(
      { name: 'projects/workspace-create' },
      initWorkspaceEffects
    );
    // Connect source's slice, for the fourth entry; its effect writes the config.
    expect(registerSlice).toHaveBeenCalledWith(
      { name: 'projects/sources-connect' },
      expect.any(Function)
    );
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
    expect(module.mfeApp).toBe(expectedApp);
  });
});
