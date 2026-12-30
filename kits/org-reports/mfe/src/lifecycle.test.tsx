import { describe, expect, it, vi } from 'vitest';
import { OrganizationProvider } from '@constructor-studio/mfe-shared';
import { expectLifecycleApp, lifecycleContent } from '@constructor-studio/shell-sdk/testing';

vi.mock('./init', () => ({ mfeApp: { id: 'reports-mfe-app' } }));
vi.mock('./screens/reports/ReportsScreen', () => ({ ReportsScreen: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) =>
  (await import('@constructor-studio/shell-sdk/testing')).withFakeStudioMfeLifecycle(await importOriginal<object>())
);

import { ReportsScreen } from './screens/reports/ReportsScreen';
import lifecycle from './lifecycle';

describe('reports-mfe lifecycle', () => {
  it('binds the kit app to the lifecycle the shell mounts', () => {
    expectLifecycleApp(lifecycle, 'reports-mfe-app');
  });

  it('draws its own screen under the organization in scope', () => {
    expect(lifecycleContent(lifecycle).types).toEqual([OrganizationProvider, ReportsScreen]);
  });
});
