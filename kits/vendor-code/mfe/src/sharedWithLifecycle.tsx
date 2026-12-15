/**
 * The second entry of this MFE: Project › Shared with, a tab of every project
 * of a vendor organization (ADR-0073 Amendment 4). Its own entry, not a
 * section of Vendor snapshots: the shell shows it only where the organization
 * is a vendor (`presentation.vendorOnly`), and one lifecycle singleton holds
 * one root.
 */

import React from 'react';
import { anchorKitThemeOnShadowHost, OrganizationProvider, StudioMfeLifecycle } from '@constructor-studio/mfe-shared';
import kitTheme from '@gears-frontx/ui-kit/theme.css?inline';
import { mfeApp } from './init';
import { SharedWithScreen } from './screens/shared-with/SharedWithScreen';

const KIT_THEME_ON_HOST = anchorKitThemeOnShadowHost(kitTheme);

class SharedWithLifecycle extends StudioMfeLifecycle {
  constructor() {
    super(mfeApp, KIT_THEME_ON_HOST);
  }

  protected renderContent(): React.ReactNode {
    // The organization in scope is the shell's shared property; the project is read in the screen.
    return (
      <OrganizationProvider>
        <SharedWithScreen />
      </OrganizationProvider>
    );
  }
}

export default new SharedWithLifecycle();
