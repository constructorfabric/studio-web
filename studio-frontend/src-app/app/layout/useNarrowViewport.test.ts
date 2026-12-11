import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, renderHook } from '@testing-library/react';
import { NARROW_VIEWPORT_PX, useNarrowViewport } from './useNarrowViewport';

/** A window whose width the test sets, answering `matchMedia` for `max-width` queries. */
function fakeWindow(width: number) {
  const listeners = new Set<() => void>();
  const state = { width };
  const queries: string[] = [];
  const matchMedia = vi.fn((query: string) => {
    queries.push(query);
    const max = Number(/max-width:\s*([\d.]+)px/.exec(query)?.[1]);
    return {
      get matches() {
        return state.width <= max;
      },
      media: query,
      addEventListener: (_: string, fn: () => void) => listeners.add(fn),
      removeEventListener: (_: string, fn: () => void) => listeners.delete(fn),
    } as unknown as MediaQueryList;
  });
  vi.stubGlobal('matchMedia', matchMedia);
  window.matchMedia = matchMedia;
  return {
    queries,
    listeners,
    resize(next: number) {
      state.width = next;
      listeners.forEach((fn) => fn());
    },
  };
}

describe('useNarrowViewport', () => {
  const original = window.matchMedia;
  afterEach(() => {
    window.matchMedia = original;
    vi.unstubAllGlobals();
  });

  it('is narrow on a phone and wide on a desktop', () => {
    fakeWindow(390);
    expect(renderHook(() => useNarrowViewport()).result.current).toBe(true);
    fakeWindow(1440);
    expect(renderHook(() => useNarrowViewport()).result.current).toBe(false);
  });

  it('puts the breakpoint itself on the wide side', () => {
    fakeWindow(NARROW_VIEWPORT_PX);
    expect(renderHook(() => useNarrowViewport()).result.current).toBe(false);
    fakeWindow(NARROW_VIEWPORT_PX - 1);
    expect(renderHook(() => useNarrowViewport()).result.current).toBe(true);
  });

  it('follows the window as it is resized, and stops listening when unmounted', () => {
    const win = fakeWindow(1440);
    const { result, unmount } = renderHook(() => useNarrowViewport());
    expect(result.current).toBe(false);
    act(() => win.resize(390));
    expect(result.current).toBe(true);
    act(() => win.resize(1024));
    expect(result.current).toBe(false);
    unmount();
    expect(win.listeners.size).toBe(0);
  });
});
