import { describe, expect, it, vi } from 'vitest';

vi.mock('./sourcesInit', () => ({ mfeApp: { id: 'activity-mfe-sources-app' } }));
vi.mock('./SourcesListRoot', () => ({ SourcesListRoot: () => null }));
vi.mock('./RepositoriesRoot', () => ({ RepositoriesRoot: () => null }));
vi.mock('./OverviewRepositoriesRoot', () => ({ OverviewRepositoriesRoot: () => null }));
vi.mock('./SourcesWatchRoot', () => ({ SourcesWatchRoot: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  StudioMfeLifecycle: class StudioMfeLifecycle {
    constructor(public readonly app: unknown) {}
  },
}));

import list from './sourcesListLifecycle';
import repositories from './repositoriesLifecycle';
import overview from './overviewRepositoriesLifecycle';
import watch from './sourcesWatchLifecycle';

describe("activity-mfe's parts of the project frame", () => {
  it('bind their own app to each contribution the shell mounts', () => {
    for (const lifecycle of [list, repositories, overview, watch]) {
      expect((lifecycle as unknown as { app: unknown }).app).toEqual({ id: 'activity-mfe-sources-app' });
    }
  });
});
