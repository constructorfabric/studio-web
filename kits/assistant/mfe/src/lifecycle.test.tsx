import { describe, expect, it, vi } from 'vitest';
import { expectLifecycleApp, lifecycleContent } from '@constructor-studio/shell-sdk/testing';

vi.mock('./init', () => ({ mfeApp: { id: 'assistant-mfe-app' } }));
vi.mock('./screens/panel/AssistantPanel', () => ({ AssistantPanel: () => null }));
vi.mock('./screens/profile-keys/ProfileKeys', () => ({ ProfileKeys: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) =>
  (await import('@constructor-studio/shell-sdk/testing')).withFakeStudioMfeLifecycle(await importOriginal<object>())
);

import { AssistantPanel } from './screens/panel/AssistantPanel';
import { ProfileKeys } from './screens/profile-keys/ProfileKeys';
import panel from './lifecycle';
import profileKeys from './profileKeysLifecycle';

describe('assistant-mfe lifecycles', () => {
  it('bind the kit app to each entry the shell mounts: the panel and the profile’s keys slot', () => {
    expectLifecycleApp([panel, profileKeys], 'assistant-mfe-app');
  });

  it('draw their own screen, the panel with the bridge', () => {
    const bridge = { id: 'bridge' };
    expect(lifecycleContent(panel, bridge)).toEqual({ types: [AssistantPanel], props: { bridge } });
    expect(lifecycleContent(profileKeys).types).toEqual([ProfileKeys]);
  });
});
