import { act, cleanup, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

type TableProps = {
  workspaces: { id: string; name: string }[];
  onRename: (row: unknown) => void;
  onDelete: (row: unknown) => void;
  health: (row: { id: string }) => unknown;
  stuckDays: number;
};

const { tableProps, queryResult, overviewResult, org, rename, remove, dialogs } = vi.hoisted(() => ({
  tableProps: { current: null as TableProps | null },
  queryResult: { current: {} as Record<string, unknown> },
  overviewResult: { current: {} as Record<string, unknown> },
  org: { current: { id: 'org-1', name: 'Fabric' } as { id: string; name: string } | null },
  rename: vi.fn(),
  remove: vi.fn(),
  dialogs: {
    name: null as null | { open: boolean; onSave: (n: string) => Promise<unknown> },
    confirm: null as null | {
      open: boolean;
      name: string;
      body: React.ReactNode;
      onConfirm: () => Promise<unknown>;
    },
  },
}));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: {
    getService: () => ({
      getWorkspaces: vi.fn(() => ({ kind: 'workspaces' })),
      overview: vi.fn(() => ({ kind: 'overview' })),
      renameTenant: (id: string) => ({ fetch: (body: unknown) => rename(id, body) }),
      deleteWorkspace: (id: string, cascade: boolean) => ({ fetch: () => remove(id, cascade) }),
    }),
  },
  useApiQuery: (descriptor: { kind: string }) =>
    descriptor.kind === 'overview' ? overviewResult.current : queryResult.current,
  useMfeBridge: () => null,
  useSharedProperty: () => null,
}));

vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<Record<string, unknown>>()),
  useOrganization: () => ({ org: org.current, loading: false }),
}));

vi.mock('../../i18n', () => {
  const t = (key: string) => key;
  t.count = (key: string, count: number) => `${key} ${count}`;
  return {
    useWorkspacesScreenTranslations: () => ({ isLoaded: true, error: null }),
    useWorkspacesText: () => t,
  };
});

vi.mock('@constructor-studio/mfe-shared/page', () => ({
  DeleteTenantDialog: (props: NonNullable<typeof dialogs.confirm>) => {
    dialogs.confirm = props;
    return null;
  },
}));

vi.mock('./components/WorkspacesToolbar', () => ({
  WorkspacesToolbar: ({ total, projectTotal }: { total?: number; projectTotal?: number }) => (
    <p data-testid="totals">{`${total ?? '-'} / ${projectTotal ?? '-'}`}</p>
  ),
}));

vi.mock('../../components/dialogs', () => ({
  NameDialog: (props: { open: boolean; onSave: (n: string) => Promise<unknown> }) => {
    dialogs.name = props;
    return null;
  },
}));

// Stubbed to read what the screen hands it: search, filters and cells are the
// grid's business and are covered in WorkspacesGrid.test.tsx.
vi.mock('./components/WorkspacesGrid', () => ({
  WorkspacesGrid: (props: TableProps) => {
    tableProps.current = props;
    return <div data-testid="table" />;
  },
}));

import { WorkspacesScreen } from './WorkspacesScreen';

const rows = (count: number) =>
  Array.from({ length: count }, (_, index) => ({
    id: `w${index}`,
    name: index === 0 ? 'Platform' : `Workspace ${index}`,
    child_count: 1,
    self_managed: index === 1,
  }));

describe('WorkspacesScreen', () => {
  beforeEach(() => {
    org.current = { id: 'org-1', name: 'Fabric' };
    queryResult.current = {
      data: { items: rows(10) },
      isLoading: false,
      isError: false,
      refetch: vi.fn(() => Promise.resolve()),
    };
    overviewResult.current = {};
    tableProps.current = null;
    dialogs.name = null;
    dialogs.confirm = null;
  });

  afterEach(() => {
    cleanup();
    vi.clearAllMocks();
  });

  it('hands the grid every workspace, and the toolbar the counts', () => {
    render(<WorkspacesScreen />);
    expect(tableProps.current?.workspaces).toHaveLength(10);
    expect(screen.getByTestId('totals').textContent).toBe('10 / 10');
  });

  it('a failed read with no rows shows the error and retry, not an empty grid', () => {
    queryResult.current = { ...queryResult.current, data: undefined, isError: true };
    render(<WorkspacesScreen />);
    expect(screen.getByText('error_title')).toBeTruthy();
    expect(screen.getByText('retry')).toBeTruthy();
    expect(screen.queryByTestId('table')).toBeNull();
  });

  it("joins the overview's health to each workspace by id, and its stuck threshold", () => {
    overviewResult.current = { data: { stuck_days: 5, workspaces: [{ id: 'w2', projects: [] }] } };
    render(<WorkspacesScreen />);
    expect(tableProps.current?.health({ id: 'w2' })).toEqual({ id: 'w2', projects: [] });
    expect(tableProps.current?.health({ id: 'w3' })).toBeUndefined();
    expect(tableProps.current?.stuckDays).toBe(5);
  });

  it('without the overview the health is unknown, not zero', () => {
    render(<WorkspacesScreen />);
    expect(tableProps.current?.health({ id: 'w2' })).toBeUndefined();
    expect(tableProps.current?.stuckDays).toBe(7);
  });

  it('renames a workspace through the account system and reads the list again', async () => {
    render(<WorkspacesScreen />);
    act(() => tableProps.current?.onRename({ id: 'w3', name: 'Workspace 3' }));
    expect(dialogs.name?.open).toBe(true);
    await act(async () => {
      await dialogs.name?.onSave('Renamed');
    });
    expect(rename).toHaveBeenCalledWith('w3', { name: 'Renamed' });
    expect(queryResult.current.refetch).toHaveBeenCalled();
  });

  it('deletes a workspace with its projects only after the confirmation names them, and passes a refusal on', async () => {
    remove.mockRejectedValueOnce(new Error('not an administrator'));
    render(<WorkspacesScreen />);
    expect(dialogs.confirm?.open).toBe(false);
    act(() => tableProps.current?.onDelete({ id: 'w4', name: 'Workspace 4', child_count: 3 }));
    expect(dialogs.confirm?.open).toBe(true);
    // The name to type back is the workspace's, and the projects are counted.
    expect(dialogs.confirm?.name).toBe('Workspace 4');
    render(<>{dialogs.confirm?.body}</>);
    expect(screen.getByText('delete_with_projects 3')).toBeTruthy();
    await expect(dialogs.confirm?.onConfirm()).rejects.toThrow('not an administrator');
    expect(remove).toHaveBeenCalledWith('w4', true);
  });

  it('deletes an empty workspace without asking for its projects to go', async () => {
    remove.mockResolvedValueOnce(undefined);
    render(<WorkspacesScreen />);
    act(() => tableProps.current?.onDelete({ id: 'w5', name: 'Workspace 5', child_count: 0 }));
    render(<>{dialogs.confirm?.body}</>);
    expect(screen.getByText('delete_empty')).toBeTruthy();
    await act(async () => {
      await dialogs.confirm?.onConfirm();
    });
    expect(remove).toHaveBeenCalledWith('w5', false);
    expect(queryResult.current.refetch).toHaveBeenCalled();
  });
});

describe("the kits' place on the workspaces list", () => {
  const anchor = () => document.querySelector('[data-kit-content-anchor="organization.workspaces.content"]');

  beforeEach(() => {
    org.current = { id: 'org-1', name: 'Fabric' };
    queryResult.current = { data: { items: rows(2) }, isLoading: false, isError: false, refetch: vi.fn() };
    overviewResult.current = {};
  });

  afterEach(() => {
    cleanup();
    vi.clearAllMocks();
  });

  it('offers the organization.workspaces.content slot above the list', () => {
    render(<WorkspacesScreen />);

    const list = screen.getByTestId('table');
    expect(anchor()).not.toBeNull();
    expect(anchor()!.compareDocumentPosition(list) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it('keeps the slot when the organization has no workspace yet: where Projects leads before the first one', () => {
    queryResult.current = { ...queryResult.current, data: { items: [] } };
    render(<WorkspacesScreen />);

    expect(tableProps.current?.workspaces).toEqual([]);
    expect(anchor()).not.toBeNull();
  });

  it('keeps the slot while the workspaces are read or the read failed', () => {
    queryResult.current = { ...queryResult.current, data: undefined, isLoading: true };
    const { unmount } = render(<WorkspacesScreen />);
    expect(anchor()).not.toBeNull();
    unmount();

    queryResult.current = { ...queryResult.current, data: undefined, isLoading: false, isError: true };
    render(<WorkspacesScreen />);
    expect(anchor()).not.toBeNull();
  });

  it('draws no slot without an organization: there is nobody to answer for', () => {
    org.current = null;
    render(<WorkspacesScreen />);
    expect(anchor()).toBeNull();
  });
});
