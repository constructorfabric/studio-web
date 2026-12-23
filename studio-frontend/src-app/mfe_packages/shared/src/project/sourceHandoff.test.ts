import { StrictMode, Suspense, createElement } from 'react';
import { act, render, renderHook } from '@testing-library/react';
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
import {
  handOffSource,
  sourceHandoffKey,
  takeSourceHandoff,
  useSourceHandoff,
  type SourceHandoff,
} from './sourceHandoff';

const shared = cache as unknown as QueryCache;

describe("the hand-off of a source to the tab that claims it", () => {
  it('is read once by the project it was left for, then gone', () => {
    handOffSource(shared, 'p-1', 'acme/web');

    expect(renderHook(() => useSourceHandoff('p-2')).result.current).toBeNull();
    const first = renderHook(() => useSourceHandoff('p-1'));
    expect(first.result.current).toEqual({ source: 'acme/web' });
    first.rerender();
    expect(first.result.current).toEqual({ source: 'acme/web' });

    expect(entries.has(JSON.stringify(sourceHandoffKey('p-1')))).toBe(false);
    expect(renderHook(() => useSourceHandoff('p-1')).result.current).toBeNull();
  });

  it('is read in a render twice over (StrictMode), and gone after it', () => {
    handOffSource(shared, 'p-1', 'acme/web');

    const { result } = renderHook(() => useSourceHandoff('p-1'), { wrapper: StrictMode });
    expect(result.current).toEqual({ source: 'acme/web' });
    expect(entries.has(JSON.stringify(sourceHandoffKey('p-1')))).toBe(false);
  });

  it('is still there for a mount React threw away, and taken by the one it keeps', async () => {
    handOffSource(shared, 'p-1', 'acme/web');
    let ready = false;
    let resume = () => {};
    const later = new Promise<void>((resolve) => {
      resume = () => {
        ready = true;
        resolve();
      };
    });
    const seen: (SourceHandoff | null)[] = [];
    function Tab() {
      const handoff = useSourceHandoff('p-1');
      // The first mount suspends: React drops it, and mounts the tab again once the promise settles.
      if (!ready) throw later;
      seen.push(handoff);
      return null;
    }

    render(createElement(Suspense, { fallback: null }, createElement(Tab)));
    expect(entries.has(JSON.stringify(sourceHandoffKey('p-1')))).toBe(true);
    await act(async () => {
      resume();
      await later;
    });

    expect(seen[seen.length - 1]).toEqual({ source: 'acme/web' });
    expect(entries.has(JSON.stringify(sourceHandoffKey('p-1')))).toBe(false);
  });

  it('is gone once read, even in a shape it does not take', () => {
    shared.set(sourceHandoffKey('p-1'), { source: 7 });

    expect(renderHook(() => useSourceHandoff('p-1')).result.current).toBeNull();
    expect(entries.has(JSON.stringify(sourceHandoffKey('p-1')))).toBe(false);
  });

  it('is taken outside React too, and only in its shape', () => {
    handOffSource(shared, 'p-1', 'acme/api');
    expect(takeSourceHandoff(shared, 'p-1')).toEqual({ source: 'acme/api' });
    expect(takeSourceHandoff(shared, 'p-1')).toBeNull();

    shared.set(sourceHandoffKey('p-1'), { source: 7 });
    expect(takeSourceHandoff(shared, 'p-1')).toBeNull();
  });
});
