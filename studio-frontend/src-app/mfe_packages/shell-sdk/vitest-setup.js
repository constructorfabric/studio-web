// After every test of a kit's MFE (vitest.js): unmount what was rendered,
// put mocks, stubbed globals, `fetch` and timers back, and empty Web Storage
// and cookies, so one test's leftovers do not reach the next.
//
// A narrower copy of the portal's `runSharedTestCleanup` (vitest.setup.ts),
// on purpose: this file ships in the SDK and runs in a kit's own repository,
// without the portal's files. It leaves out the in-memory Storage fallback
// (`ensureUsableWebStorage`: vitest.js turns Node's own Web Storage off in
// the workers, so jsdom's is the one a test sees) and the teardown registry
// (`registerSharedTestTeardown`, used only by the portal's test utilities).
// A change to what the portal's cleanup restores belongs here too.

import { cleanup } from '@testing-library/react';
import { afterEach, vi } from 'vitest';

// What `fetch` was before any test, so a test that assigns `globalThis.fetch`
// directly (not through `vi.stubGlobal`) does not leak it into the next.
const ORIGINAL_FETCH = Object.getOwnPropertyDescriptor(globalThis, 'fetch');

function restoreFetch() {
  if (ORIGINAL_FETCH) Object.defineProperty(globalThis, 'fetch', ORIGINAL_FETCH);
  else Reflect.deleteProperty(globalThis, 'fetch');
}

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
  restoreFetch();
  if ('window' in globalThis) {
    globalThis.window.localStorage?.clear?.();
    globalThis.window.sessionStorage?.clear?.();
    clearCookies(globalThis.window.document);
  }
  Reflect.deleteProperty(globalThis, '__federation_shared__');
});
