/**
 * The third entry of this MFE: "Invitations from vendors", the company's
 * block above a workspace's project list (the shell's
 * `workspace.projects.content` slot, ADR-0086 §5). The same block is drawn
 * outside a workspace by the entries `./invitationsInboxLifecycle` and
 * `./invitationsWorkspacesLifecycle` (`shareInvitationsLifecycle.tsx`).
 */

import { ShareInvitationsLifecycle } from './shareInvitationsLifecycle';

export default new ShareInvitationsLifecycle('workspace');
