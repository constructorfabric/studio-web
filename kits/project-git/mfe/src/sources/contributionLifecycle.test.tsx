import { describe, expect, it, vi } from 'vitest';
import { expectLifecycleApp, lifecycleContent } from '@constructor-studio/shell-sdk/testing';

vi.mock('./sourcesInit', () => ({ mfeApp: { id: 'activity-mfe-sources-app' } }));
vi.mock('./SourcesListRoot', () => ({ SourcesListRoot: () => null }));
vi.mock('./RepositoriesRoot', () => ({ RepositoriesRoot: () => null }));
vi.mock('./OverviewRepositoriesRoot', () => ({ OverviewRepositoriesRoot: () => null }));
vi.mock('./SourcesWatchRoot', () => ({ SourcesWatchRoot: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) =>
  (await import('@constructor-studio/shell-sdk/testing')).withFakeStudioMfeLifecycle(await importOriginal<object>())
);

import { SourcesListRoot } from './SourcesListRoot';
import { RepositoriesRoot } from './RepositoriesRoot';
import { OverviewRepositoriesRoot } from './OverviewRepositoriesRoot';
import { SourcesWatchRoot } from './SourcesWatchRoot';
import list from './sourcesListLifecycle';
import repositories from './repositoriesLifecycle';
import overview from './overviewRepositoriesLifecycle';
import watch from './sourcesWatchLifecycle';

describe("activity-mfe's parts of the project frame", () => {
  it('bind their own app to each contribution the shell mounts', () => {
    expectLifecycleApp([list, repositories, overview, watch], 'activity-mfe-sources-app');
  });

  it('each draw the root they were made for', () => {
    expect(lifecycleContent(list).types).toEqual([SourcesListRoot]);
    expect(lifecycleContent(repositories).types).toEqual([RepositoriesRoot]);
    expect(lifecycleContent(overview).types).toEqual([OverviewRepositoriesRoot]);
    expect(lifecycleContent(watch).types).toEqual([SourcesWatchRoot]);
  });
});
