import { render, screen } from '@testing-library/react';
import type { ReactNode } from 'react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const { properties, tenant, scopeSet, uploadToasts } = vi.hoisted(() => ({
  properties: { project: null as unknown, organization: null as string | null },
  tenant: { current: { data: undefined as { name: string } | undefined } },
  scopeSet: vi.fn(),
  uploadToasts: vi.fn(),
}));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  useSharedProperty: () => properties.project,
  apiRegistry: { getService: () => ({ getTenant: (args: unknown) => args }) },
  useApiQuery: () => tenant.current,
}));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  useOrganizationId: () => properties.organization,
  useHostChrome: () => ({ containerRef: { current: null }, dataTheme: 'light', language: 'en' }),
  WorkspaceProvider: ({ children }: { children: ReactNode }) => <>{children}</>,
}));
vi.mock('@constructor-studio/project-specs-shared/documents/upload', () => ({
  useUploadToasts: uploadToasts,
  UploadDocumentsButton: ({ projectId, section }: { projectId: string; section: string }) => (
    <button type="button">{`upload to ${projectId} in ${section}`}</button>
  ),
  UploadPanel: ({ projectName, section }: { projectName: string; section: string }) => (
    <p>{`panel of ${projectName} in ${section}`}</p>
  ),
}));
vi.mock('./scope', () => ({ projectScope: { set: scopeSet } }));

import { SourcesUploadsRoot } from './SourcesUploadsRoot';

beforeEach(() => {
  properties.project = 'p-1';
  properties.organization = 'org-1';
  tenant.current = { data: { name: 'Billing' } };
  scopeSet.mockClear();
  uploadToasts.mockClear();
});

describe("Sources' Upload documents, in the frame's anchor", () => {
  it("sets the realm's scope from the host's project and organization, and says how an upload went", () => {
    render(<SourcesUploadsRoot />);
    expect(scopeSet).toHaveBeenCalledWith({ projectId: 'p-1', organizationId: 'org-1' });
    expect(uploadToasts).toHaveBeenCalled();
  });

  it("draws the button and the panel of the frame's Sources for the open project", () => {
    render(<SourcesUploadsRoot />);
    expect(screen.getByRole('button', { name: 'upload to p-1 in sources' })).toBeTruthy();
    expect(screen.getByText('panel of Billing in sources')).toBeTruthy();
  });

  it('draws the button before the project is read, and nothing with no project open', () => {
    tenant.current = { data: undefined };
    const { unmount } = render(<SourcesUploadsRoot />);
    expect(screen.getByRole('button', { name: 'upload to p-1 in sources' })).toBeTruthy();
    expect(screen.queryByText(/^panel of/)).toBeNull();
    unmount();

    properties.project = null;
    render(<SourcesUploadsRoot />);
    expect(screen.queryByRole('button')).toBeNull();
    expect(scopeSet).toHaveBeenCalledWith({ projectId: null, organizationId: 'org-1' });
  });
});
