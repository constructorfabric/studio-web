import { describe, expect, it } from 'vitest';
import { unreadableOf } from './UnreadableSources';

describe('unreadableOf', () => {
  it("keeps this project's sources only", () => {
    const all = [
      { project_id: 'p1', source: 'acme/web', reason: 'not synced' },
      { project_id: 'p2', source: 'acme/other', reason: 'not synced' },
      { source: 'org-wide', reason: 'could not read' },
    ];
    expect(unreadableOf(all, 'p1').map((u) => u.source)).toEqual(['acme/web']);
    expect(unreadableOf(undefined, 'p1')).toEqual([]);
  });
});
