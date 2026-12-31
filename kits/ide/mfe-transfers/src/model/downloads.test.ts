// @vitest-environment node
import { describe, expect, it } from 'vitest';
import type { Download } from '../api/TransfersApiService';
import { byAge, decisionNote, shortHash, sizeText } from './downloads';

const download = (id: string, requested_at: string | null): Download => ({
  id,
  organization_id: 'o',
  project_id: 'p',
  path: 'src/a.rs',
  bytes: 1,
  sha256: 'h',
  requested_by: 'u',
  requested_at,
  reason: null,
  state: 'pending',
  decided_by: null,
  decided_at: null,
  note: null,
  served_at: null,
  expires_at: null,
  already_downloaded: 0,
  preview: 'binary',
});

describe('downloads model', () => {
  it('writes a size in bytes, KiB or MiB', () => {
    expect(sizeText(512)).toBe('512 B');
    expect(sizeText(2048)).toBe('2.0 KiB');
    expect(sizeText(5 * 1024 * 1024)).toBe('5.0 MiB');
  });

  it('shortens a hash and keeps a short one', () => {
    expect(shortHash('0123456789abcdef')).toBe('0123456789ab…');
    expect(shortHash('abc')).toBe('abc');
  });

  it('puts the oldest request first', () => {
    const sorted = byAge([download('b', '2026-12-25T10:00:00Z'), download('a', '2026-12-24T10:00:00Z')]);
    expect(sorted.map((d) => d.id)).toEqual(['a', 'b']);
  });

  it('lets a decline go only with a note', () => {
    expect(decisionNote('decline', '  ')).toBeNull();
    expect(decisionNote('decline', ' secrets ')).toBe('secrets');
    expect(decisionNote('approve', '')).toBeUndefined();
    expect(decisionNote('approve', 'ok')).toBe('ok');
  });
});
