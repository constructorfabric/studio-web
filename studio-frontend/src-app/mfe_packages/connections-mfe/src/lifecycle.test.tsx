import { describe, expect, it, vi } from 'vitest';
import { anchorKitThemeOnShadowHost } from '@constructor-studio/mfe-shared';
import { expectLifecycleApp, lifecycleContent } from '@constructor-studio/shell-sdk/testing';
import kitTheme from '@gears-frontx/ui-kit/theme.css?inline';

// What the list draws is ConnectionsRoot.test.tsx's subject; here the root and
// the dialog stand in for what each entry mounts.
vi.mock('./init', () => ({ mfeApp: { id: 'connections-mfe-app' } }));
vi.mock('./ConnectionsRoot', () => ({ ConnectionsRoot: () => null }));
vi.mock('./screens/connect-source/ConnectSourceDialog', () => ({ ConnectSourceDialog: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) =>
  (await import('@constructor-studio/shell-sdk/testing')).withFakeStudioMfeLifecycle(await importOriginal<object>())
);

import { ConnectionsRoot } from './ConnectionsRoot';
import { ConnectSourceDialog } from './screens/connect-source/ConnectSourceDialog';
import screenset from './lifecycle';
import overlay from './overlayLifecycle';

describe('connections-mfe lifecycles', () => {
  it('bind the connections app to the screen and to the Connect source overlay, each its own instance', () => {
    expectLifecycleApp([screenset, overlay], 'connections-mfe-app');
  });

  // The overlay entry has to hand the re-anchored ui-kit theme to the base class
  // exactly the way the screenset entry does, and the sibling overlay in projects-mfe.
  it('hand both the re-anchored kit theme', () => {
    const theme = anchorKitThemeOnShadowHost(kitTheme);
    expect(Reflect.get(screenset, 'theme')).toBe(theme);
    expect(Reflect.get(overlay, 'theme')).toBe(theme);
  });

  it('draw the connections root on the screen and the Connect source form in the overlay', () => {
    expect(lifecycleContent(screenset).types).toEqual([ConnectionsRoot]);
    expect(lifecycleContent(overlay).types).toEqual([ConnectSourceDialog]);
  });
});
