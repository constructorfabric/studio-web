/**
 * This MFE's one entry: the Gitea kit's section of Admin › Git spaces (the
 * shell's `admin.git-spaces.content` slot), the runners organizations' Gitea
 * Actions run on. A slot contribution, not a screen: the shell mounts it into
 * the anchor the screen draws below the installation Git's settings, and shows
 * it only where the kit is installed.
 */

import React from 'react';
import { anchorKitThemeOnShadowHost, StudioMfeLifecycle } from '@constructor-studio/mfe-shared';
import kitTheme from '@gears-frontx/ui-kit/theme.css?inline';
import { mfeApp } from './init';
import { Runners } from './screens/runners/Runners';

/**
 * The ui-kit theme travels inside this bundle (`?inline`; the kit is
 * deliberately absent from sharedDeps — externalizing it would strand its CSS)
 * and is re-anchored `:root`→`:host`, because a ShadowRoot is a
 * DocumentFragment that `:root` can never reach. Rewritten once at module load
 * rather than per mount.
 */
const KIT_THEME_ON_HOST = anchorKitThemeOnShadowHost(kitTheme);

class RunnersLifecycle extends StudioMfeLifecycle {
  constructor() {
    super(mfeApp, KIT_THEME_ON_HOST);
  }

  protected renderContent(): React.ReactNode {
    return <Runners />;
  }
}

/**
 * Module Federation expects a default export; the handler calls
 * moduleFactory() which returns this module, then validates it has mount and
 * unmount methods.
 */
export default new RunnersLifecycle();
