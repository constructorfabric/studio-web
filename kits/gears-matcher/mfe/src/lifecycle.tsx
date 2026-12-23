/**
 * The Gears matcher kit's one entry (ADR-0072): Project › Gear match and
 * Organization › Gears matcher, switched on the shell's section. Shown only
 * where the kit is installed. It was the Project product kit's MFE's second
 * entry until the kit got its own MFE.
 *
 * The ui-kit theme travels inside this bundle (`?inline`) and is re-anchored
 * `:root`→`:host`, because a ShadowRoot is a DocumentFragment that `:root`
 * can never reach.
 */

import React from 'react';
import type { ChildMfeBridge } from '@gears-frontx/react';
import { anchorKitThemeOnShadowHost, StudioMfeLifecycle } from '@constructor-studio/mfe-shared';
import kitTheme from '@gears-frontx/ui-kit/theme.css?inline';
import { mfeApp } from './init';
import { GearsMatcherRoot } from './GearsMatcherRoot';

const KIT_THEME_ON_HOST = anchorKitThemeOnShadowHost(kitTheme);

class GearsMatcherLifecycle extends StudioMfeLifecycle {
  constructor() {
    super(mfeApp, KIT_THEME_ON_HOST);
  }

  protected renderContent(bridge: ChildMfeBridge): React.ReactNode {
    return <GearsMatcherRoot bridge={bridge} />;
  }
}

export default new GearsMatcherLifecycle();
