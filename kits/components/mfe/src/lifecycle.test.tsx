import { describe, expect, it, vi } from 'vitest';
import { OrganizationProvider } from '@constructor-studio/mfe-shared';
import { expectLifecycleApp, lifecycleContent } from '@constructor-studio/shell-sdk/testing';

vi.mock('./init', () => ({ mfeApp: { id: 'components-mfe-app' } }));
vi.mock('./screens/components/ComponentsScreen', () => ({ ComponentsScreen: () => null }));
vi.mock('./screens/object-types/ObjectTypes', () => ({ ObjectTypes: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) =>
  (await import('@constructor-studio/shell-sdk/testing')).withFakeStudioMfeLifecycle(await importOriginal<object>())
);

import { ComponentsScreen } from './screens/components/ComponentsScreen';
import { ObjectTypes } from './screens/object-types/ObjectTypes';
import components from './lifecycle';
import objectTypes from './objectTypesLifecycle';

describe('components-mfe lifecycles', () => {
  it('bind the kit app to each entry the shell mounts: Components and the Objects screen’s slot', () => {
    expectLifecycleApp([components, objectTypes], 'components-mfe-app');
  });

  it('draw their own screen, Components under the organization in scope with the bridge', () => {
    const bridge = { id: 'bridge' };
    expect(lifecycleContent(components, bridge)).toEqual({
      types: [OrganizationProvider, ComponentsScreen],
      props: { bridge },
    });
    expect(lifecycleContent(objectTypes).types).toEqual([ObjectTypes]);
  });
});
