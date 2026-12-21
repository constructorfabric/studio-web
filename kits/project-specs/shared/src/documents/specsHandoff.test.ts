import { renderHook } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';

const { entries } = vi.hoisted(() => ({ entries: new Map<string, unknown>() }));

const cache = {
  get: (key: readonly unknown[]) => entries.get(JSON.stringify(key)),
  set: (key: readonly unknown[], value: unknown) => entries.set(JSON.stringify(key), value),
  remove: (key: readonly unknown[]) => entries.delete(JSON.stringify(key)),
};

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  useQueryCache: () => cache,
}));

import type { QueryCache } from '@gears-frontx/react';
import { handOffSourceSpecs, specsHandoffKey, takeSpecsHandoff, useSpecsHandoff } from './specsHandoff';

const shared = cache as unknown as QueryCache;

describe("the hand-off of a source's specs", () => {
  it('is read once by the project it was left for, then gone', () => {
    handOffSourceSpecs(shared, 'p-1', 'acme/web');

    expect(renderHook(() => useSpecsHandoff('p-2')).result.current).toBeNull();
    const first = renderHook(() => useSpecsHandoff('p-1'));
    expect(first.result.current).toEqual({ source: 'acme/web' });
    first.rerender();
    expect(first.result.current).toEqual({ source: 'acme/web' });

    expect(entries.has(JSON.stringify(specsHandoffKey('p-1')))).toBe(false);
    expect(renderHook(() => useSpecsHandoff('p-1')).result.current).toBeNull();
  });

  it('is taken outside React too, and only in its shape', () => {
    handOffSourceSpecs(shared, 'p-1', 'acme/api');
    expect(takeSpecsHandoff(shared, 'p-1')).toEqual({ source: 'acme/api' });
    expect(takeSpecsHandoff(shared, 'p-1')).toBeNull();

    shared.set(specsHandoffKey('p-1'), { source: 7 });
    expect(takeSpecsHandoff(shared, 'p-1')).toBeNull();
  });
});
