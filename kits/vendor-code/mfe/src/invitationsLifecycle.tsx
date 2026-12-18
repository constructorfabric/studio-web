/**
 * The third entry of this MFE: "Invitations from vendors", the company's
 * block above a workspace's project list (the shell's
 * `workspace.projects.content` slot, ADR-0086 §5). A slot contribution, not a
 * screen: the shell mounts it into the anchor the Projects screen draws, and
 * shows it only where this kit is installed. One lifecycle singleton holds
 * one root, so it is an entry of its own.
 */

import React from 'react';
import {
  anchorKitThemeOnShadowHost,
  OrganizationProvider,
  StudioMfeLifecycle,
  WorkspaceProvider,
} from '@constructor-studio/mfe-shared';
import kitTheme from '@gears-frontx/ui-kit/theme.css?inline';
import { mfeApp } from './init';
import { ShareInvitations } from './screens/share-invitations/ShareInvitations';

const KIT_THEME_ON_HOST = anchorKitThemeOnShadowHost(kitTheme);

class ShareInvitationsLifecycle extends StudioMfeLifecycle {
  constructor() {
    super(mfeApp, KIT_THEME_ON_HOST);
  }

  protected renderContent(): React.ReactNode {
    // The organization and the workspace in scope are the shell's shared properties.
    return (
      <OrganizationProvider>
        <WorkspaceProvider>
          <ShareInvitations />
        </WorkspaceProvider>
      </OrganizationProvider>
    );
  }
}

export default new ShareInvitationsLifecycle();
