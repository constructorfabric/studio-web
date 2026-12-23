import type React from 'react';
import { describe, expect, it, vi } from 'vitest';

vi.mock('./init', () => ({ mfeApp: { id: 'vendor-code-mfe-app' } }));
vi.mock('./screens/share-invitations/ShareInvitations', () => ({ ShareInvitations: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  StudioMfeLifecycle: class StudioMfeLifecycle {
    constructor(public readonly app: unknown) {}
  },
}));

import { OrganizationProvider, WorkspaceProvider } from '@constructor-studio/mfe-shared';
import { ShareInvitations } from './screens/share-invitations/ShareInvitations';
import inWorkspace from './invitationsLifecycle';
import inInbox from './invitationsInboxLifecycle';
import inWorkspaces from './invitationsWorkspacesLifecycle';

type Element = React.ReactElement<{ children?: React.ReactNode }>;

/** What the lifecycle draws, from the organization down to the block. */
function tree(lifecycle: unknown): unknown[] {
  const types: unknown[] = [];
  let node = (lifecycle as { renderContent(): React.ReactNode }).renderContent() as Element | undefined;
  while (node) {
    types.push(node.type);
    node = node.props.children as Element | undefined;
  }
  return types;
}

describe('vendor-code-mfe Invitations from vendors lifecycles', () => {
  it('bind the same kit app to each entry the shell mounts: one instance, one root, per place', () => {
    for (const lifecycle of [inWorkspace, inInbox, inWorkspaces]) {
      expect((lifecycle as unknown as { app: unknown }).app).toEqual({ id: 'vendor-code-mfe-app' });
    }
    expect(new Set([inWorkspace, inInbox, inWorkspaces]).size).toBe(3);
  });

  it('tell the block the workspace on screen above its project list', () => {
    expect(tree(inWorkspace)).toEqual([OrganizationProvider, WorkspaceProvider, ShareInvitations]);
  });

  it('tell it no workspace in the Inbox and on Organization › Workspaces', () => {
    expect(tree(inInbox)).toEqual([OrganizationProvider, ShareInvitations]);
    expect(tree(inWorkspaces)).toEqual([OrganizationProvider, ShareInvitations]);
  });
});
