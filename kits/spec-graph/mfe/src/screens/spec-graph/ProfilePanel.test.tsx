import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';

const { service } = vi.hoisted(() => ({ service: {} as Record<string, unknown> }));
vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: { getService: () => service },
}));

import { ProfilePanel } from './ProfilePanel';

const t = ((key: string, p?: Record<string, unknown>) => (p ? `${key} ${JSON.stringify(p)}` : key)) as never;

describe('ProfilePanel', () => {
  it('shows where the profile comes from, works it out, says what accepting changes, and keeps it', async () => {
    const keep = vi.fn((..._a: unknown[]) => Promise.resolve({ answer: {} }));
    const changed = vi.fn();
    Object.assign(service, {
      profile: () => ({
        fetch: () =>
          Promise.resolve({
            answer: {
              profile: { preset: 'cf-sdlc', sources: { service: ['anchors'] } },
              overrides: { anchors: 'github' },
              errors: [],
            },
          }),
      }),
      inferProfile: () => ({
        fetch: () =>
          Promise.resolve({
            answer: {
              profile: { preset: 'cf-sdlc', sources: {} },
              overrides: {},
              errors: [],
              proposed: { code: { markers: ['**/*.rs', '**/*.ts'] } },
              accept: { anchors: 'github', code: { markers: ['**/*.rs', '**/*.ts'] } },
              evidence: [
                { key: 'code.markers', says: 'files with code markers: 193 .ts', proposed: false },
                { key: 'code.markers', says: 'read the markers in .ts files too', proposed: true },
              ],
              effect: {
                before: { findings: 13, blocking: 13 },
                after: { findings: 17, blocking: 17 },
                changes: { 'orphan.code-marker|block': [0, 4] },
                by_language: { ts: { 'orphan.code-marker|block': 4 }, sql: {} },
              },
            },
          }),
      }),
      setProfile: () => ({ fetch: keep }),
    });
    render(<ProfilePanel projectId="p1" t={t} onChanged={changed} />);
    expect(await screen.findByText(/profile_from_service/)).toBeTruthy();
    fireEvent.click(screen.getByText('profile_infer'));
    expect(await screen.findByText('read the markers in .ts files too')).toBeTruthy();
    expect(screen.getByText(/orphan.code-marker · block 0 → 4/)).toBeTruthy();
    expect(screen.getByText('+4 orphan.code-marker · block')).toBeTruthy();
    expect(screen.getByText('profile_language_nothing')).toBeTruthy();
    fireEvent.click(screen.getByText('profile_accept'));
    await waitFor(() =>
      expect(keep).toHaveBeenCalledWith({
        overrides: { anchors: 'github', code: { markers: ['**/*.rs', '**/*.ts'] } },
      }),
    );
    expect(changed).toHaveBeenCalled();
    expect(await screen.findByText('profile_saved')).toBeTruthy();
  });
});
