import { fireEvent, render, screen } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { ProjectSettings } from '../../../../api/ProjectSettingsApiService';

const { state, save } = vi.hoisted(() => ({
  state: { settings: null as ProjectSettings | null, loading: false, failed: false },
  save: vi.fn(),
}));

vi.mock('../../../../shared/useProjectSettings', () => ({
  useProjectSettings: () => ({ ...state, retry: vi.fn(), save }),
}));
vi.mock('../../../../i18n', () => ({
  useSettingsSectionTranslations: () => ({
    t: (key: string, params?: Record<string, unknown>) => (params ? `${key} ${JSON.stringify(params)}` : key),
    loading: false,
  }),
}));

import { GeneralSettings, settingsChange } from './GeneralSettings';

const read: ProjectSettings = {
  project_id: 'p-1',
  name: 'Sample project',
  description: null,
  icon_glyph: null,
  icon_color: null,
  glyphs: ['folder', 'rocket'],
  colors: ['neutral', 'blue'],
};

beforeEach(() => {
  state.settings = read;
  state.loading = false;
  state.failed = false;
  save.mockReset();
});

describe('settingsChange', () => {
  it('sends only what the draft changes', () => {
    expect(settingsChange(read, { name: 'Sample project', description: '', icon: null })).toEqual({});
    expect(settingsChange(read, { name: ' Renamed ', description: ' For the team ', icon: { glyph: 'rocket', color: 'blue' } })).toEqual({
      name: 'Renamed',
      description: 'For the team',
      icon_glyph: 'rocket',
      icon_color: 'blue',
    });
  });

  it('clears an icon with both halves empty', () => {
    const withIcon = { ...read, icon_glyph: 'rocket', icon_color: 'blue' };
    expect(settingsChange(withIcon, { name: 'Sample project', description: '', icon: null })).toEqual({ icon_glyph: '', icon_color: '' });
  });
});

describe('GeneralSettings', () => {
  it('saves the description and the icon, and reads the header again only on a rename', async () => {
    const renamed = vi.fn();
    save.mockResolvedValue(read);
    render(<GeneralSettings projectId="p-1" onRenamed={renamed} />);

    fireEvent.change(screen.getByLabelText(/field_description/), { target: { value: 'What it is for' } });
    fireEvent.click(screen.getByRole('button', { name: 'glyph_rocket' }));
    fireEvent.click(screen.getByRole('button', { name: 'color_blue' }));
    fireEvent.click(screen.getByRole('button', { name: 'save' }));

    await screen.findByText('saved');
    expect(save).toHaveBeenCalledWith({ description: 'What it is for', icon_glyph: 'rocket', icon_color: 'blue' });
    expect(renamed).not.toHaveBeenCalled();
  });

  it('renames, and the header reads the project again', async () => {
    const renamed = vi.fn();
    save.mockResolvedValue({ ...read, name: 'Renamed' });
    render(<GeneralSettings projectId="p-1" onRenamed={renamed} />);

    fireEvent.change(screen.getByLabelText('field_name'), { target: { value: 'Renamed' } });
    fireEvent.click(screen.getByRole('button', { name: 'save' }));

    await screen.findByText('saved');
    expect(save).toHaveBeenCalledWith({ name: 'Renamed' });
    expect(renamed).toHaveBeenCalledOnce();
  });

  it("shows the server's refusal", async () => {
    save.mockRejectedValue(new Error('icon_color is one of neutral, blue'));
    render(<GeneralSettings projectId="p-1" onRenamed={vi.fn()} />);

    fireEvent.change(screen.getByLabelText('field_name'), { target: { value: 'Renamed' } });
    fireEvent.click(screen.getByRole('button', { name: 'save' }));

    expect((await screen.findByRole('alert')).textContent).toContain('icon_color is one of');
  });

  it('shows the settings and offers no save when read only', () => {
    render(<GeneralSettings projectId="p-1" onRenamed={vi.fn()} readOnly />);
    expect((screen.getByLabelText('field_name') as HTMLInputElement).disabled).toBe(true);
    expect(screen.queryByRole('button', { name: 'save' })).toBeNull();
  });

  it('says when the settings cannot be read', () => {
    state.failed = true;
    state.settings = null;
    render(<GeneralSettings projectId="p-1" onRenamed={vi.fn()} />);
    expect(screen.getByRole('alert').textContent).toBe('general_read_failed');
  });
});
