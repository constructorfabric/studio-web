import { describe, expect, it, vi } from 'vitest';
import { anchorKitThemeOnShadowHost } from '@constructor-studio/mfe-shared';
import { expectLifecycleApp, lifecycleContent } from '@constructor-studio/shell-sdk/testing';
import kitTheme from '@gears-frontx/ui-kit/theme.css?inline';

// The screen is HomeScreen.test.tsx's subject; here it stands in for what the lifecycle draws.
vi.mock('./init', () => ({ mfeApp: { id: 'kits-mfe-app' } }));
vi.mock('./screens/home/HomeScreen', () => ({ HomeScreen: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) =>
  (await import('@constructor-studio/shell-sdk/testing')).withFakeStudioMfeLifecycle(await importOriginal<object>())
);

import { HomeScreen } from './screens/home/HomeScreen';
import lifecycle from './lifecycle';

describe('kits-mfe lifecycle', () => {
  it('binds the kit library app to the lifecycle the shell mounts, with the kit theme on its host', () => {
    expectLifecycleApp(lifecycle, 'kits-mfe-app');
    expect(Reflect.get(lifecycle, 'theme')).toBe(anchorKitThemeOnShadowHost(kitTheme));
  });

  it('draws the home screen with the bridge the shell hands it', () => {
    const bridge = { id: 'bridge' };
    expect(lifecycleContent(lifecycle, bridge)).toEqual({ types: [HomeScreen], props: { bridge } });
  });
});
