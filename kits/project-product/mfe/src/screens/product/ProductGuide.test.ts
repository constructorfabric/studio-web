// @vitest-environment node
import { describe, expect, it } from 'vitest';
import { guideSteps } from './ProductGuide';

const summary = (over = {}) => ({ id: 'p', gears: 0, saved: null, revision: null, preview: null, frontend: false, ...over });

describe('guideSteps', () => {
  it('starts at assembling an empty product', () => {
    expect(guideSteps(summary()).map((s) => [s.id, s.state])).toEqual([
      ['assemble', 'todo'],
      ['check', 'todo'],
      ['save', 'todo'],
      ['publish', 'todo'],
    ]);
  });

  it('says the check is stale, failed or done, and what is kept', () => {
    expect(guideSteps(summary({ gears: 3 }))[1].fact.key).toBe('guide_check_stale');
    const failed = guideSteps(summary({ gears: 3, preview: { ok: false, errors: 8, warnings: 0 }, revision: 22 }));
    expect(failed[1]).toMatchObject({ state: 'failed', fact: { params: { count: '8' } } });
    expect(failed[2]).toMatchObject({ state: 'done', fact: { params: { revision: '22' } } });
    const done = guideSteps(summary({ gears: 3, preview: { ok: true, errors: 0, warnings: 0 }, revision: 2, saved: { branch: 'main', prUrl: null } }));
    expect(done.every((s) => s.state === 'done')).toBe(true);
  });
});
