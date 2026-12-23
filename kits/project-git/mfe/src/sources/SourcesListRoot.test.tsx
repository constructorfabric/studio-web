import React from 'react';
import { cleanup, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

/** Project › Sources' list: the table for the frame's project, in its organization and workspace. */

const { org, workspace, refusals, app } = vi.hoisted(() => ({
  org: { current: { org: { id: 'org-1' } as { id: string } | null, loading: false } },
  workspace: { current: { workspace: { id: 'ws-1' } as { id: string } | null, loading: false } },
  refusals: vi.fn(),
  app: { id: 'sources-app' },
}));

vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  useOrganization: () => org.current,
  useWorkspace: () => workspace.current,
}));
vi.mock('./SourcesContribution', () => ({
  SourcesContribution: ({ children }: { children: (projectId: string) => React.ReactNode }) => <>{children('p-1')}</>,
}));
vi.mock('./hooks/useSyncRefusals', () => ({ useSyncRefusals: refusals }));
vi.mock('./sourcesInit', () => ({ mfeApp: app }));
vi.mock('../screens/artifacts/SectionStates', () => ({ SectionSkeleton: () => <p>loading</p> }));
vi.mock('./screens/SourcesTable', () => ({
  SourcesTable: (props: { projectId: string; orgId: string; workspaceId: string | null; app: unknown }) => (
    <p>
      table {props.projectId} {props.orgId} {String(props.workspaceId)} {props.app === app ? 'app' : 'other'}
    </p>
  ),
}));

import { SourcesListRoot } from './SourcesListRoot';

beforeEach(() => {
  org.current = { org: { id: 'org-1' }, loading: false };
  workspace.current = { workspace: { id: 'ws-1' }, loading: false };
  refusals.mockClear();
});

afterEach(cleanup);

describe('SourcesListRoot', () => {
  it("draws the project's table in its organization and workspace, and listens for refused syncs", () => {
    render(<SourcesListRoot />);
    expect(screen.getByText('table p-1 org-1 ws-1 app')).toBeTruthy();
    expect(refusals).toHaveBeenCalledWith('p-1');
  });

  it('draws the table with no workspace where the project has none', () => {
    workspace.current = { workspace: null, loading: false };
    render(<SourcesListRoot />);
    expect(screen.getByText('table p-1 org-1 null app')).toBeTruthy();
  });

  it('waits for the organization and the workspace', () => {
    org.current = { org: null, loading: true };
    render(<SourcesListRoot />);
    expect(screen.getByText('loading')).toBeTruthy();
    cleanup();

    org.current = { org: { id: 'org-1' }, loading: false };
    workspace.current = { workspace: null, loading: true };
    render(<SourcesListRoot />);
    expect(screen.getByText('loading')).toBeTruthy();
  });

  it('draws nothing without an organization: the frame says so', () => {
    org.current = { org: null, loading: false };
    const { container } = render(<SourcesListRoot />);
    expect(container.textContent).toBe('');
  });
});
