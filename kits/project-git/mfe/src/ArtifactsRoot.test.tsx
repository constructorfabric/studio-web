import { render, screen } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const { properties, tenant, scopeSet, syncWords } = vi.hoisted(() => ({
  properties: { project: null as unknown, organization: null as string | null },
  tenant: { current: { data: undefined as { name: string } | undefined, isLoading: false, isError: false } },
  scopeSet: vi.fn(),
  syncWords: vi.fn(() => ({ isLoaded: true, error: null })),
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
}));
vi.mock('@constructor-studio/project-git-shared/artifacts/sync', () => ({ useSyncTranslations: syncWords }));
vi.mock('./scope', () => ({ projectScope: { set: scopeSet } }));
vi.mock('./i18n', () => ({
  useArtifactsSectionTranslations: () => ({ isLoaded: true, error: null }),
  useArtifactsText: () => (key: string) => key,
}));
vi.mock('./screens/artifacts/ArtifactsSection', () => ({
  ArtifactsSection: ({ projectId }: { projectId: string }) => <p>{`artifacts of ${projectId}`}</p>,
}));

import { ArtifactsRoot } from './ArtifactsRoot';

beforeEach(() => {
  properties.project = 'p-1';
  properties.organization = 'org-1';
  tenant.current = { data: { name: 'Billing' }, isLoading: false, isError: false };
  scopeSet.mockClear();
});

describe('Project › Artifacts, on its own entry', () => {
  it("sets the realm's scope from the host's project and its organization, where the syncs are filed", () => {
    render(<ArtifactsRoot />);
    expect(scopeSet).toHaveBeenCalledWith({ projectId: 'p-1', organizationId: 'org-1' });
  });

  it("loads the sync engine's words from its root, wherever the list is", () => {
    render(<ArtifactsRoot />);
    expect(syncWords).toHaveBeenCalled();
  });

  it("draws the list and its header for the project, with no kit's button of its own", () => {
    render(<ArtifactsRoot />);
    expect(screen.getByRole('heading', { name: 'section_artifacts' })).toBeTruthy();
    expect(screen.getByText('artifacts of p-1')).toBeTruthy();
    expect(screen.queryByRole('button', { name: /upload/ })).toBeNull();
  });

  it('draws nothing of a project before the host names one', () => {
    properties.project = null;
    render(<ArtifactsRoot />);
    expect(scopeSet).toHaveBeenCalledWith({ projectId: null, organizationId: 'org-1' });
    expect(screen.queryByText(/artifacts of/)).toBeNull();
  });

  it('says so when the project does not read', () => {
    tenant.current = { data: undefined, isLoading: false, isError: true };
    render(<ArtifactsRoot />);
    expect(screen.getByText('error_title')).toBeTruthy();
    expect(screen.queryByText(/artifacts of/)).toBeNull();
    expect(screen.queryByRole('button', { name: /upload/ })).toBeNull();
  });
});
