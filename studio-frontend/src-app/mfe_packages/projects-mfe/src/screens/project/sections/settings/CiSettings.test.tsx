import { render, screen } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import en from './i18n/en.json';
import type { OrganizationCi } from '../../../../api/ProjectSettingsApiService';

type Query<T> = { data?: T; error: unknown; isLoading: boolean; isError: boolean };

const { reads } = vi.hoisted(() => ({
  reads: {
    ci: { data: undefined, error: null, isLoading: false, isError: false } as Query<OrganizationCi>,
  },
}));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: { getService: () => ({ organizationCi: () => 'ci' }) },
  useApiQuery: (key: 'ci') => ({ ...reads[key], refetch: vi.fn() }),
}));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  useOrganization: () => ({ org: { id: 'org-1', name: 'Sample org' }, loading: false, failed: false }),
}));
vi.mock('../../../../i18n', async () => {
  const { dictionaryText } = await import('@frontx-test-utils/dictionaryText');
  return { useSettingsSectionTranslations: () => ({ t: dictionaryText(en), loading: false }) };
});

import { KIT_CONTENT_CHANGED_EVENT } from '@constructor-studio/mfe-shared';
import { CiSettings } from './CiSettings';

const ci = (over: Partial<OrganizationCi> = {}): OrganizationCi => ({
  ci: 'studio',
  effective_ci: 'studio',
  build_on: 'environment',
  options: [],
  ...over,
});

beforeEach(() => {
  reads.ci = { data: ci(), error: null, isLoading: false, isError: false };
});

describe('CiSettings', () => {
  it("shows the organization's CI read only", () => {
    render(<CiSettings />);
    expect(document.querySelector('[data-settings-ci]')?.textContent).toBe(en.ci_studio);
    expect(screen.getByText(en.ci_decided_by_org)).toBeTruthy();
  });

  it('says when the chosen CI is not in force', () => {
    reads.ci = { ...reads.ci, data: ci({ ci: 'gitea-actions', effective_ci: 'studio' }) };
    render(<CiSettings />);
    expect(document.querySelector('[data-settings-ci-not-in-force]')?.textContent).toContain('Gitea Actions');
  });

  it("leaves the project's build to the kit that fills the anchor, and draws none of it itself", () => {
    render(<CiSettings />);
    expect(document.querySelector('[data-kit-content-anchor="project.settings.build"]')).toBeTruthy();
    expect(document.querySelector('[data-settings-build-on]')).toBeNull();
    expect(screen.queryByRole('button')).toBeNull();
  });

  it('tells the contribution to read again when the project is archived or restored', () => {
    const heard: unknown[] = [];
    const listen = (event: Event) => heard.push((event as CustomEvent).detail);
    window.addEventListener(KIT_CONTENT_CHANGED_EVENT, listen);
    try {
      const view = render(<CiSettings />);
      view.rerender(<CiSettings readOnly />);
      expect(heard).toEqual([{ name: 'project.settings.build' }]);
    } finally {
      window.removeEventListener(KIT_CONTENT_CHANGED_EVENT, listen);
    }
  });
});
