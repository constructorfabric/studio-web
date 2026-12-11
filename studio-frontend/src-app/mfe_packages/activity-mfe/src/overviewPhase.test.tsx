import { fireEvent, render, screen } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const { phaseRead, phaseSet } = vi.hoisted(() => ({ phaseRead: vi.fn(), phaseSet: vi.fn() }));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: {
    getService: () => ({
      phase: () => ({ fetch: phaseRead }),
      setPhase: () => ({ fetch: phaseSet }),
    }),
  },
  useSharedProperty: () => null,
}));
vi.mock('./i18n', () => ({
  // The phases the dictionary knows say their names; another stays its own.
  useActivityTranslations: () => ({
    t: (key: string, params?: Record<string, unknown>) =>
      params ? `${key} ${JSON.stringify(params)}` : key.startsWith('phase_') && key !== 'phase_label' && key !== 'phase_none' ? key.slice(6).toUpperCase() : key,
    loading: false,
  }),
}));
vi.mock('./init', () => ({ mfeApp: {} }));

import { OverviewPhase } from './overviewPhase';

const at = (phase: string, next: { transition: string; to: string }[], installed = true) => ({
  project_id: 'p1',
  installed,
  phase,
  phase_owner: 'u1',
  phase_since: '2026-11-10T10:00:00Z',
  states: ['idea', 'discovery', 'build', 'run'],
  next,
});

describe('OverviewPhase', () => {
  beforeEach(() => {
    phaseRead.mockReset();
    phaseSet.mockReset();
  });

  it('shows no phase where Project lifecycle does not apply', async () => {
    phaseRead.mockResolvedValue(at('idea', [], false));
    render(<OverviewPhase projectId="p1" />);
    await vi.waitFor(() => expect(phaseRead).toHaveBeenCalled());
    expect(document.querySelector('[data-project-phase]')).toBeNull();
  });

  it('shows the phase and moves it along the lifecycle where the kit applies', async () => {
    phaseRead.mockResolvedValue(at('idea', [{ transition: 'discover', to: 'discovery' }]));
    phaseSet.mockResolvedValue(at('discovery', [{ transition: 'build', to: 'build' }]));
    render(<OverviewPhase projectId="p1" />);
    expect(await screen.findByText('IDEA')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'phase_move {"phase":"DISCOVERY"}' }));
    expect(await screen.findByText('DISCOVERY')).toBeTruthy();
    expect(phaseSet).toHaveBeenCalledWith({ phase: 'discovery' });
    expect(document.querySelector('[data-project-phase]')?.getAttribute('data-project-phase')).toBe('discovery');
  });

  it('says nothing when the kit does not answer', async () => {
    phaseRead.mockRejectedValue(new Error('404'));
    render(<OverviewPhase projectId="p1" />);
    await vi.waitFor(() => expect(phaseRead).toHaveBeenCalled());
    expect(document.querySelector('[data-project-phase]')).toBeNull();
  });
});
