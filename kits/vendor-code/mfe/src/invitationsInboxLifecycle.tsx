/**
 * The fourth entry of this MFE: "Invitations from vendors" in the Inbox,
 * above its list (the shell's `organization.inbox.content` slot, ADR-0086
 * Amendment 4). The header's Inbox button opens the Inbox, and the
 * invitation's item there says to answer it here: no workspace is needed.
 */

import { ShareInvitationsLifecycle } from './shareInvitationsLifecycle';

export default new ShareInvitationsLifecycle('organization');
