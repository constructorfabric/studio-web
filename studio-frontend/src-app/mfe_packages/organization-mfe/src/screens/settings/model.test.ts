import { describe, expect, it } from 'vitest';
import { MAX_LOGO_BYTES, base64Of, ciNameKey, ciRow, heldBy, logoProblem, logoSrc, modeAction } from './model';

describe('organization settings model', () => {
  it('takes a small image as a logo and refuses other types and big files', () => {
    expect(logoProblem({ type: 'image/png', size: 1000 })).toBeNull();
    expect(logoProblem({ type: 'image/svg+xml', size: 1000 })).toEqual({ kind: 'type' });
    expect(logoProblem({ type: 'image/jpeg', size: MAX_LOGO_BYTES + 1 })).toEqual({ kind: 'size', sizeKb: 257, maxKb: 256 });
  });

  it('encodes bytes as base64 and a logo as a data address', () => {
    expect(base64Of(new TextEncoder().encode('Studio'))).toBe('U3R1ZGlv');
    expect(base64Of(new Uint8Array(0x10001)).length).toBe(Math.ceil(0x10001 / 3) * 4);
    expect(logoSrc({ content_type: 'image/png', data: 'AAA' })).toBe('data:image/png;base64,AAA');
  });

  it('asks before raising the barrier, lowers it plainly, and leaves a foreign self-managed one to its inside', () => {
    expect(modeAction(false, false)).toEqual({ kind: 'request', target: 'self_managed', confirm: true });
    expect(modeAction(true, true)).toEqual({ kind: 'request', target: 'managed', confirm: false });
    expect(modeAction(true, false)).toEqual({ kind: 'inside' });
  });

  it("counts what an organization holds: its workspaces, their projects and the ones straight under it", () => {
    expect(heldBy(3, [{ child_count: 2 }, { child_count: 1 }])).toEqual({ workspaces: 2, projects: 4 });
    expect(heldBy(0, [])).toEqual({ workspaces: 0, projects: 0 });
    // A count the account system has not caught up with is never negative.
    expect(heldBy(0, [{ child_count: 0 }])).toEqual({ workspaces: 1, projects: 0 });
    // Unknown until both are read.
    expect(heldBy(undefined, [])).toBeNull();
    expect(heldBy(2, undefined)).toBeNull();
  });

  it('offers the CI switch only where a kit brings another CI, and keeps a choice whose kit went away', () => {
    const options = (gitea: boolean) => [
      { ci: 'studio', requires_kit: null, available: true },
      { ci: 'gitea-actions', requires_kit: 'gitea', available: gitea },
    ];
    const without = ciRow({ ci: 'studio', effective_ci: 'studio', options: options(false) });
    expect(without.switchable).toBe(false);
    expect(without.offers).toEqual([{ ci: 'gitea-actions', available: false, requiresKit: 'gitea' }]);

    const withKit = ciRow({ ci: 'studio', effective_ci: 'studio', options: options(true) });
    expect(withKit.switchable).toBe(true);
    expect(withKit.keptChoice).toBeNull();

    const chosen = ciRow({ ci: 'gitea-actions', effective_ci: 'gitea-actions', options: options(true) });
    expect(chosen.effective).toBe('gitea-actions');
    expect(chosen.offers.map((o) => o.ci)).toEqual(['studio']);

    const gone = ciRow({ ci: 'gitea-actions', effective_ci: 'studio', options: options(false) });
    expect(gone.switchable).toBe(true);
    expect(gone.keptChoice).toBe('gitea-actions');
    expect(gone.offers.map((o) => o.ci)).toEqual(['studio']);
  });

  it('names the CIs it knows and leaves another value as spelled', () => {
    expect(ciNameKey('studio')).toBe('ci_studio');
    expect(ciNameKey('gitea-actions')).toBe('ci_gitea_actions');
    expect(ciNameKey('gitlab-ci')).toBeNull();
  });
});
