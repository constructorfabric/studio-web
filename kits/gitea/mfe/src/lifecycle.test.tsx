import { describe, expect, it, vi } from 'vitest';
import { expectLifecycleApp, lifecycleContent } from '@constructor-studio/shell-sdk/testing';

vi.mock('./init', () => ({ mfeApp: { id: 'gitea-mfe-app' } }));
vi.mock('./screens/runners/Runners', () => ({ Runners: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) =>
  (await import('@constructor-studio/shell-sdk/testing')).withFakeStudioMfeLifecycle(await importOriginal<object>())
);

import { Runners } from './screens/runners/Runners';
import lifecycle from './lifecycle';

describe('gitea-mfe lifecycle', () => {
  it('binds the kit app to the lifecycle the shell mounts', () => {
    expectLifecycleApp(lifecycle, 'gitea-mfe-app');
  });

  it('draws its own screen', () => {
    expect(lifecycleContent(lifecycle).types).toEqual([Runners]);
  });
});
