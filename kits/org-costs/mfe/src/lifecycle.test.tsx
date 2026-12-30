import { describe, expect, it, vi } from 'vitest';
import { OrganizationProvider } from '@constructor-studio/mfe-shared';
import { expectLifecycleApp, lifecycleContent } from '@constructor-studio/shell-sdk/testing';

vi.mock('./init', () => ({ mfeApp: { id: 'costs-mfe-app' } }));
vi.mock('./screens/costs/CostsScreen', () => ({ CostsScreen: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) =>
  (await import('@constructor-studio/shell-sdk/testing')).withFakeStudioMfeLifecycle(await importOriginal<object>())
);

import { CostsScreen } from './screens/costs/CostsScreen';
import lifecycle from './lifecycle';

describe('costs-mfe lifecycle', () => {
  it('binds the kit app to the lifecycle the shell mounts', () => {
    expectLifecycleApp(lifecycle, 'costs-mfe-app');
  });

  it('draws its own screen under the organization in scope', () => {
    expect(lifecycleContent(lifecycle).types).toEqual([OrganizationProvider, CostsScreen]);
  });
});
