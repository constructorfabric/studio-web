import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { ProjectSettings } from '../../../../api/ProjectSettingsApiService';

const { state, setArchived, cards, card } = vi.hoisted(() => {
  const cards = {} as Record<string, { readOnly?: boolean }>;
  return {
    state: { settings: null as ProjectSettings | null },
    setArchived: vi.fn(),
    cards,
    card: (name: string) => (props: { readOnly?: boolean }) => {
      cards[name] = props;
      return null;
    },
  };
});

vi.mock('../../../../shared/useProjectSettings', () => ({
  useProjectSettings: () => ({ ...state, loading: false, failed: false, retry: vi.fn(), save: vi.fn(), setArchived }),
}));
vi.mock('../../../../i18n', () => ({
  useSettingsSectionTranslations: () => ({
    t: (key: string, params?: Record<string, unknown>) => (params ? `${key} ${JSON.stringify(params)}` : key),
    loading: false,
  }),
}));
vi.mock('./GeneralSettings', () => ({ GeneralSettings: card('general') }));
vi.mock('./RepositoriesSettings', () => ({ RepositoriesSettings: card('repositories') }));
vi.mock('./CiSettings', () => ({ CiSettings: card('ci') }));
vi.mock('./KitsSettings', () => ({ KitsSettings: card('kits') }));
vi.mock('./DangerZone', () => ({
  DangerZone: ({ children }: { children?: React.ReactNode }) => <div data-danger>{children}</div>,
}));

import { SettingsSection } from './SettingsSection';

const settings = (archived: boolean): ProjectSettings => ({
  project_id: 'p-1',
  name: 'Sample project',
  description: null,
  icon_glyph: null,
  icon_color: null,
  glyphs: [],
  colors: [],
  archived,
});

const renderSection = () =>
  render(<SettingsSection projectId="p-1" projectName="Sample project" onRenamed={vi.fn()} remove={vi.fn()} onDeleted={vi.fn()} />);

beforeEach(() => {
  setArchived.mockReset();
  for (const key of Object.keys(cards)) delete cards[key];
});

describe('SettingsSection', () => {
  it('offers to archive an active project, every card writable', async () => {
    state.settings = settings(false);
    setArchived.mockResolvedValue(undefined);
    renderSection();
    expect(document.querySelector('[data-project-archived-banner]')).toBeNull();
    expect(Object.values(cards).every((props) => props.readOnly === false)).toBe(true);
    fireEvent.click(screen.getByRole('button', { name: 'archive_project' }));
    await waitFor(() => expect(setArchived).toHaveBeenCalledWith(true));
  });

  it('shows an archived project read only, and restores it', async () => {
    state.settings = settings(true);
    setArchived.mockResolvedValue(undefined);
    renderSection();
    expect(screen.getByRole('status').textContent).toBe('archived_banner');
    expect(Object.keys(cards).sort()).toEqual(['ci', 'general', 'kits', 'repositories']);
    expect(Object.values(cards).every((props) => props.readOnly === true)).toBe(true);
    fireEvent.click(screen.getByRole('button', { name: 'unarchive_project' }));
    await waitFor(() => expect(setArchived).toHaveBeenCalledWith(false));
  });

  it("shows the gear's refusal", async () => {
    state.settings = settings(false);
    setArchived.mockRejectedValue(new Error('only an administrator may'));
    renderSection();
    fireEvent.click(screen.getByRole('button', { name: 'archive_project' }));
    expect((await screen.findByRole('alert')).textContent).toContain('only an administrator may');
  });
});
