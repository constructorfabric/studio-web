// After every test of a kit's MFE (vitest.js): unmount what was rendered,
// put mocks, stubbed globals and timers back, and empty Web Storage and
// cookies, so one test's leftovers do not reach the next.

import { cleanup } from '@testing-library/react';
import { afterEach, vi } from 'vitest';

function clearCookies(doc) {
  for (const entry of (doc.cookie || '').split(';')) {
    const name = entry.split('=')[0]?.trim();
    if (name) doc.cookie = `${name}=; expires=Thu, 01 Jan 1970 00:00:00 GMT; path=/`;
  }
}

afterEach(() => {
  if ('window' in globalThis) cleanup();
  vi.clearAllMocks();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  vi.useRealTimers();
  if ('window' in globalThis) {
    globalThis.window.localStorage?.clear?.();
    globalThis.window.sessionStorage?.clear?.();
    clearCookies(globalThis.window.document);
  }
  Reflect.deleteProperty(globalThis, '__federation_shared__');
});
