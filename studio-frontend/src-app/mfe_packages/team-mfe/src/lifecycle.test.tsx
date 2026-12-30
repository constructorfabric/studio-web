import { describe, expect, it, vi } from 'vitest';
import { expectLifecycleApp, lifecycleContent } from '@constructor-studio/shell-sdk/testing';

vi.mock('./init', () => ({ mfeApp: { id: 'team-mfe-app' } }));
vi.mock('./screens/team/TeamScreen', () => ({ TeamScreen: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) =>
  (await import('@constructor-studio/shell-sdk/testing')).withFakeStudioMfeLifecycle(await importOriginal<object>())
);

import { TeamScreen } from './screens/team/TeamScreen';
import lifecycle from './lifecycle';

describe('team-mfe lifecycle', () => {
  it('binds the Team app to the lifecycle the shell mounts, and draws the Team screen with the bridge', () => {
    expectLifecycleApp(lifecycle, 'team-mfe-app');
    const bridge = { id: 'bridge' };
    expect(lifecycleContent(lifecycle, bridge)).toEqual({ types: [TeamScreen], props: { bridge } });
  });
});
