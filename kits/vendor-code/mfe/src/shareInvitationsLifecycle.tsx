/**
 * The lifecycle of "Invitations from vendors" (ADR-0086 §5, Amendments 2 and
 * 4), a slot contribution, not a screen: the shell mounts it into an anchor a
 * screen draws, and shows it in every organization while the deployment
 * runs this kit, installed there or not (`presentation.everyOrganization`: a
 * company that receives a share has seldom installed the kit). The block is
 * drawn in three places, each its own entry with its own instance of this
 * class, since one lifecycle holds one root:
 *
 * - `./invitationsLifecycle`: above a workspace's project list
 *   (`workspace.projects.content`), told the workspace on screen;
 * - `./invitationsInboxLifecycle`: the Inbox, above its list
 *   (`organization.inbox.content`), where the header's Inbox button and the
 *   invitation's Inbox item lead;
 * - `./invitationsWorkspacesLifecycle`: Organization › Workspaces, above the
 *   list (`organization.workspaces.content`), where Projects leads while the
 *   organization has no workspace.
 *
 * Outside a workspace the block is told no workspace (no `WorkspaceProvider`,
 * and its entry asks for no workspace property): accepting assumes none.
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

/** Where the block is drawn: in a workspace (its project list), or in the organization outside any. */
export type InvitationsPlace = 'workspace' | 'organization';

export class ShareInvitationsLifecycle extends StudioMfeLifecycle {
  readonly place: InvitationsPlace;

  constructor(place: InvitationsPlace) {
    super(mfeApp, KIT_THEME_ON_HOST);
    this.place = place;
  }

  protected renderContent(): React.ReactNode {
    // The organization, and in a workspace the workspace in scope, are the shell's shared properties.
    return (
      <OrganizationProvider>
        {this.place === 'workspace' ? (
          <WorkspaceProvider>
            <ShareInvitations />
          </WorkspaceProvider>
        ) : (
          <ShareInvitations />
        )}
      </OrganizationProvider>
    );
  }
}
