/**
 * This MFE's one entry: the IDE kit's "Downloads to review" block in the
 * Inbox, above its list (the shell's `organization.inbox.content` slot,
 * #1305). A slot contribution, not a screen: the shell mounts it into the
 * anchor the Inbox draws, and shows it only where the kit is installed. The
 * organization on screen is the shell's shared property.
 */

import React from 'react';
import { anchorKitThemeOnShadowHost, OrganizationProvider, StudioMfeLifecycle } from '@constructor-studio/mfe-shared';
import kitTheme from '@gears-frontx/ui-kit/theme.css?inline';
import { mfeApp } from './init';
import { Downloads } from './screens/downloads/Downloads';

/**
 * The ui-kit theme travels inside this bundle (`?inline`) and is re-anchored
 * `:root`→`:host`, because a ShadowRoot is a DocumentFragment that `:root`
 * can never reach. Rewritten once at module load rather than per mount.
 */
const KIT_THEME_ON_HOST = anchorKitThemeOnShadowHost(kitTheme);

class DownloadsLifecycle extends StudioMfeLifecycle {
  constructor() {
    super(mfeApp, KIT_THEME_ON_HOST);
  }

  protected renderContent(): React.ReactNode {
    return (
      <OrganizationProvider>
        <Downloads />
      </OrganizationProvider>
    );
  }
}

/**
 * Module Federation expects a default export; the handler calls
 * moduleFactory() which returns this module, then validates it has mount and
 * unmount methods.
 */
export default new DownloadsLifecycle();
