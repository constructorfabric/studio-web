import { describe, expect, it, vi } from 'vitest';
import { OrganizationProvider, WorkspaceProvider } from '@constructor-studio/mfe-shared';
import { expectLifecycleApp, lifecycleContent } from '@constructor-studio/shell-sdk/testing';

vi.mock('./init', () => ({ mfeApp: { id: 'vendor-code-mfe-app' } }));
vi.mock('./screens/vendor-snapshots/VendorSnapshotsScreen', () => ({ VendorSnapshotsScreen: () => null }));
vi.mock('./screens/shared-with/SharedWithScreen', () => ({ SharedWithScreen: () => null }));
vi.mock('./screens/share-invitations/ShareInvitations', () => ({ ShareInvitations: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) =>
  (await import('@constructor-studio/shell-sdk/testing')).withFakeStudioMfeLifecycle(await importOriginal<object>())
);

import { VendorSnapshotsScreen } from './screens/vendor-snapshots/VendorSnapshotsScreen';
import { SharedWithScreen } from './screens/shared-with/SharedWithScreen';
import { ShareInvitations } from './screens/share-invitations/ShareInvitations';
import snapshots from './lifecycle';
import sharedWith from './sharedWithLifecycle';
import inWorkspace from './invitationsLifecycle';
import inInbox from './invitationsInboxLifecycle';
import inWorkspaces from './invitationsWorkspacesLifecycle';

describe('vendor-code-mfe lifecycles', () => {
  it('bind the same kit app to each entry the shell mounts: one instance, one root, per entry and per place', () => {
    expectLifecycleApp([snapshots, sharedWith, inWorkspace, inInbox, inWorkspaces], 'vendor-code-mfe-app');
  });

  it('draw Vendor snapshots and Shared with under the organization in scope', () => {
    expect(lifecycleContent(snapshots).types).toEqual([OrganizationProvider, VendorSnapshotsScreen]);
    expect(lifecycleContent(sharedWith).types).toEqual([OrganizationProvider, SharedWithScreen]);
  });

  it('tell the Invitations from vendors block the workspace on screen above its project list', () => {
    expect(lifecycleContent(inWorkspace).types).toEqual([OrganizationProvider, WorkspaceProvider, ShareInvitations]);
  });

  it('tell it no workspace in the Inbox and on Organization › Workspaces', () => {
    expect(lifecycleContent(inInbox).types).toEqual([OrganizationProvider, ShareInvitations]);
    expect(lifecycleContent(inWorkspaces).types).toEqual([OrganizationProvider, ShareInvitations]);
  });
});
