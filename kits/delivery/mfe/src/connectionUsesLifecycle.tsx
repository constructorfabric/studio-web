/**
 * The third entry of this MFE: which environments deploy with each of the
 * organization's clusters and registries, the delivery kit's section of
 * Admin › Connections (the shell's `admin.connections.content` slot). A slot
 * contribution, not a screen: the shell mounts it into the anchor the screen
 * draws below its list, and shows it only where the kit is installed. One
 * lifecycle singleton holds one root, so it is an entry of its own.
 */

import React from 'react';
import { anchorKitThemeOnShadowHost, StudioMfeLifecycle } from '@constructor-studio/mfe-shared';
import kitTheme from '@gears-frontx/ui-kit/theme.css?inline';
import { mfeApp } from './init';
import { ConnectionUses } from './screens/connection-uses/ConnectionUses';

const KIT_THEME_ON_HOST = anchorKitThemeOnShadowHost(kitTheme);

class ConnectionUsesLifecycle extends StudioMfeLifecycle {
  constructor() {
    super(mfeApp, KIT_THEME_ON_HOST);
  }

  protected renderContent(): React.ReactNode {
    return <ConnectionUses />;
  }
}

export default new ConnectionUsesLifecycle();
