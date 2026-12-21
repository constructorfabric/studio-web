import { render, screen } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const { properties, scoped, tenant, scopeSet, checkToasts, uploadToasts } = vi.hoisted(() => ({
  properties: { project: null as unknown, organization: null as string | null },
  scoped: { current: null as string | null },
  tenant: { current: { data: undefined as { name: string } | undefined, isLoading: false, isError: false } },
  scopeSet: vi.fn(),
  checkToasts: vi.fn(),
  uploadToasts: vi.fn(),
}));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  useSharedProperty: () => properties.project,
  useAppSelector: (select: (state: unknown) => unknown) =>
    select({ 'projects/specsScope': { projectId: scoped.current } }),
  apiRegistry: { getService: () => ({ getTenant: (args: unknown) => args }) },
  useApiQuery: () => tenant.current,
}));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  useOrganizationId: () => properties.organization,
  useHostChrome: () => ({ containerRef: { current: null }, dataTheme: 'light', language: 'en' }),
}));
vi.mock('@constructor-studio/project-specs-shared/documents/upload', () => ({ useUploadToasts: uploadToasts }));
vi.mock('./scope', () => ({ projectScope: { set: scopeSet } }));
vi.mock('./i18n', () => ({
  useSpecsSectionTranslations: () => ({ isLoaded: true, error: null }),
  useSpecsText: () => (key: string) => key,
}));
vi.mock('./shared/useSpecsCheckToasts', () => ({ useSpecsCheckToasts: checkToasts }));
vi.mock('./screens/specs/SpecsSection', () => ({
  SpecsSection: ({ projectId, projectName }: { projectId: string; projectName: string }) => (
    <p>{`specs of ${projectId} ${projectName}`}</p>
  ),
}));
vi.mock('./screens/specs/SpecsActions', () => ({
  SpecsActions: ({ projectId }: { projectId: string }) => <button type="button">{`check ${projectId}`}</button>,
}));

import { SpecsRoot } from './SpecsRoot';

beforeEach(() => {
  properties.project = 'p-1';
  properties.organization = 'org-1';
  scoped.current = 'p-1';
  tenant.current = { data: { name: 'Billing' }, isLoading: false, isError: false };
  scopeSet.mockClear();
  checkToasts.mockClear();
  uploadToasts.mockClear();
});

describe('Project › Specs, on its own entry', () => {
  it("sets the realm's scope from the host's project and organization", () => {
    render(<SpecsRoot />);
    expect(scopeSet).toHaveBeenCalledWith({ projectId: 'p-1', organizationId: 'org-1' });
  });

  it('says how a check and an upload went from its root, wherever the list is', () => {
    render(<SpecsRoot />);
    expect(checkToasts).toHaveBeenCalled();
    expect(uploadToasts).toHaveBeenCalled();
  });

  it('draws the list and its header for the project, by its name', () => {
    render(<SpecsRoot />);
    expect(screen.getByRole('heading', { name: 'section_specs' })).toBeTruthy();
    expect(screen.getByText('specs of p-1 Billing')).toBeTruthy();
    expect(screen.getByRole('button', { name: 'check p-1' })).toBeTruthy();
  });

  it("waits until the Specs slices have started over for the project: the list would seed from the last one's", () => {
    scoped.current = 'p-0';
    render(<SpecsRoot />);
    expect(screen.queryByText(/specs of/)).toBeNull();
  });

  it('draws nothing of a project before the host names one', () => {
    properties.project = null;
    scoped.current = null;
    render(<SpecsRoot />);
    expect(scopeSet).toHaveBeenCalledWith({ projectId: null, organizationId: 'org-1' });
    expect(screen.queryByText(/specs of/)).toBeNull();
  });

  it('says so when the project does not read', () => {
    tenant.current = { data: undefined, isLoading: false, isError: true };
    render(<SpecsRoot />);
    expect(screen.getByText('error_title')).toBeTruthy();
    expect(screen.queryByText(/specs of/)).toBeNull();
    expect(screen.queryByRole('button', { name: /check/ })).toBeNull();
  });
});
