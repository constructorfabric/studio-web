import { describe, expect, it, vi } from 'vitest';
import { expectLifecycleApp, lifecycleContent } from '@constructor-studio/shell-sdk/testing';

vi.mock('./init', () => ({ mfeApp: { id: 'people-mfe-app' } }));
vi.mock('./screens/people/PeopleScreen', () => ({ PeopleScreen: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) =>
  (await import('@constructor-studio/shell-sdk/testing')).withFakeStudioMfeLifecycle(await importOriginal<object>())
);

import { PeopleScreen } from './screens/people/PeopleScreen';
import lifecycle from './lifecycle';

describe('people-mfe lifecycle', () => {
  it('binds the People app to the lifecycle the shell mounts, and draws the People screen with the bridge', () => {
    expectLifecycleApp(lifecycle, 'people-mfe-app');
    const bridge = { id: 'bridge' };
    expect(lifecycleContent(lifecycle, bridge)).toEqual({ types: [PeopleScreen], props: { bridge } });
  });
});
