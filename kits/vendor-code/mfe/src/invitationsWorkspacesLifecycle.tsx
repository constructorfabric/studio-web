/**
 * The fifth entry of this MFE: "Invitations from vendors" on Organization ›
 * Workspaces, above the list (the shell's `organization.workspaces.content`
 * slot, ADR-0086 Amendment 4). Projects leads there while the organization has
 * no workspace, which is when a company first gets a vendor's invitation.
 */

import { ShareInvitationsLifecycle } from './shareInvitationsLifecycle';

export default new ShareInvitationsLifecycle('organization');
