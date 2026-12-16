import { describe, expect, it } from 'vitest';
import { SHARED_FRESH_MS, freshness } from './freshness';

describe('freshness', () => {
  it('shares a read for the window unless asked fresh', () => {
    expect(freshness()).toEqual({ staleTime: SHARED_FRESH_MS });
    expect(freshness(false)).toEqual({ staleTime: SHARED_FRESH_MS });
    expect(freshness(true)).toEqual({ staleTime: 0 });
  });
});
