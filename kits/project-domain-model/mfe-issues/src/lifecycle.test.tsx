import { describe, expect, it, vi } from 'vitest';
import { OrganizationProvider } from '@constructor-studio/mfe-shared';
import { expectLifecycleApp, lifecycleContent } from '@constructor-studio/shell-sdk/testing';

vi.mock('./init', () => ({ mfeApp: { id: 'issues-mfe-app' } }));
vi.mock('./screens/issues/IssuesScreen', () => ({ IssuesScreen: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) =>
  (await import('@constructor-studio/shell-sdk/testing')).withFakeStudioMfeLifecycle(await importOriginal<object>())
);

import { IssuesScreen } from './screens/issues/IssuesScreen';
import lifecycle from './lifecycle';

describe('issues-mfe lifecycle', () => {
  it('binds the kit app to the lifecycle the shell mounts', () => {
    expectLifecycleApp(lifecycle, 'issues-mfe-app');
  });

  it('draws its own screen under the organization in scope with the bridge', () => {
    const bridge = { id: 'bridge' };
    expect(lifecycleContent(lifecycle, bridge)).toEqual({ types: [OrganizationProvider, IssuesScreen], props: { bridge } });
  });
});
