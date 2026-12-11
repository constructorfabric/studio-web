import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const { readTeam, openScreen } = vi.hoisted(() => ({ readTeam: vi.fn(), openScreen: vi.fn() }));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  useMfeBridge: () => null,
  useSharedProperty: () => null,
}));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  openScreen,
}));
vi.mock('./i18n', () => ({
  useTeamTranslations: () => ({
    loading: false,
    t: (key: string, params?: Record<string, unknown>) => (params ? `${key} ${JSON.stringify(params)}` : key),
  }),
}));
vi.mock('./init', () => ({ mfeApp: {} }));
vi.mock('./screens/team/readTeam', () => ({ readTeam }));

import { OverviewTeam, initialsOf } from './overviewTeam';

const org = { id: 'o1', name: 'Acme' } as never;
const grant = (subjectId: string, scopeType: 'org' | 'project', scopeId: string | null = 'p1') => ({
  id: `${subjectId}-${scopeType}`,
  subjectType: 'member',
  subjectId,
  subjectName: subjectId,
  roleKey: 'editor',
  scopeType,
  scopeId,
});

describe('OverviewTeam', () => {
  beforeEach(() => {
    readTeam.mockReset();
    openScreen.mockReset();
  });

  it("shows one face per person on the project's team, and links to Team", async () => {
    readTeam.mockResolvedValue({
      members: [
        { id: 'u1', name: 'Ada Lovelace', role: 'member' },
        { id: 'u2', name: 'Grace', role: 'member' },
      ],
      cfg: {
        model: 'roles',
        roles: [],
        grants: [grant('u1', 'project'), grant('u1', 'org', null), grant('u2', 'project'), grant('u3', 'project', 'other')],
      },
      projectName: 'p',
    });
    render(<OverviewTeam org={org} projectId="p1" />);
    await waitFor(() => expect(document.querySelector('[data-overview-team]')).toBeTruthy());
    const faces = [...document.querySelectorAll('[data-team-member]')].map((f) => f.getAttribute('data-team-member'));
    expect(faces).toEqual(['Ada Lovelace', 'Grace']);
    fireEvent.click(screen.getByRole('button', { name: 'overview_team_open' }));
    expect(openScreen).toHaveBeenCalledWith(null, '/projects/team');
  });

  it('says everyone in the organization works on it under tenant access', async () => {
    readTeam.mockResolvedValue({ members: [], cfg: { model: 'tenant', roles: [], grants: [] }, projectName: 'p' });
    render(<OverviewTeam org={org} projectId="p1" />);
    await waitFor(() => expect(document.querySelector('[data-team-everyone]')).toBeTruthy());
    expect(document.querySelector('[data-team-everyone]')?.textContent).toContain('Acme');
  });

  it('draws nothing when the team could not be read', async () => {
    readTeam.mockRejectedValue(new Error('403'));
    render(<OverviewTeam org={org} projectId="p1" />);
    await Promise.resolve();
    expect(document.querySelector('[data-overview-team]')).toBeNull();
  });
});

describe('initialsOf', () => {
  it('takes the first and last words, or two letters of one', () => {
    expect(initialsOf('Ada King Lovelace')).toBe('AL');
    expect(initialsOf('grace')).toBe('GR');
    expect(initialsOf('  ')).toBe('?');
  });
});
