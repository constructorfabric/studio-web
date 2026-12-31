import { describe, expect, it, vi } from 'vitest';
import { anchorKitThemeOnShadowHost } from '@constructor-studio/mfe-shared';
import { expectLifecycleApp, lifecycleContent } from '@constructor-studio/shell-sdk/testing';
import kitTheme from '@gears-frontx/ui-kit/theme.css?inline';

// Which screen a section opens is OrganizationRoot.test.tsx's subject; here the root stands in for what the lifecycle draws.
vi.mock('./init', () => ({ mfeApp: { id: 'organization-mfe-app' } }));
vi.mock('./OrganizationRoot', () => ({ OrganizationRoot: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) =>
  (await import('@constructor-studio/shell-sdk/testing')).withFakeStudioMfeLifecycle(await importOriginal<object>())
);

import { OrganizationRoot } from './OrganizationRoot';
import lifecycle from './lifecycle';

describe('organization-mfe lifecycle', () => {
  it('binds the organization app to the lifecycle the shell mounts, with the kit theme on its host', () => {
    expectLifecycleApp(lifecycle, 'organization-mfe-app');
    expect(Reflect.get(lifecycle, 'theme')).toBe(anchorKitThemeOnShadowHost(kitTheme));
  });

  it('draws the organization root with the bridge the shell hands it', () => {
    const bridge = { id: 'bridge' };
    expect(lifecycleContent(lifecycle, bridge)).toEqual({ types: [OrganizationRoot], props: { bridge } });
  });
});
