import React from 'react';
import { anchorKitThemeOnShadowHost, StudioMfeLifecycle } from '@constructor-studio/mfe-shared';
import kitTheme from '@gears-frontx/ui-kit/theme.css?inline';
import { mfeApp } from './init';
import { DependencyMapScreen } from './screens/dependency-map/DependencyMapScreen';

/**
 * The ui-kit theme travels inside this bundle (`?inline`) and is re-anchored
 * `:root`→`:host`, because a ShadowRoot is a DocumentFragment that `:root`
 * can never reach. Rewritten once at module load rather than per mount.
 */
const KIT_THEME_ON_HOST = anchorKitThemeOnShadowHost(kitTheme);

class ScreensetLifecycle extends StudioMfeLifecycle {
  constructor() {
    super(mfeApp, KIT_THEME_ON_HOST);
  }

  protected renderContent(): React.ReactNode {
    // The project is the shell's shared property, read in the screen.
    return <DependencyMapScreen />;
  }
}

/** Module Federation expects a default export: the lifecycle singleton. */
export default new ScreensetLifecycle();
