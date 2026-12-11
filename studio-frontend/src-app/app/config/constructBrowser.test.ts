import { afterEach, describe, expect, it, vi } from 'vitest';
import { ideRefusedHere, isConstructBrowser } from './constructBrowser';
import { env } from './env';

const CHROME = 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36';

describe('isConstructBrowser', () => {
  // The backend's own cases (studio_session/device.rs): the two must agree.
  it('knows Construct Browser by its product token', () => {
    expect(isConstructBrowser(`${CHROME} Construct/0.4.2`)).toBe(true);
    expect(isConstructBrowser('Construct/1')).toBe(true);
    expect(isConstructBrowser(`${CHROME} Construct/0.4.2 Electron/33.0.0`)).toBe(true);
  });

  it('takes nothing else for it', () => {
    expect(isConstructBrowser(undefined)).toBe(false);
    expect(isConstructBrowser('')).toBe(false);
    expect(isConstructBrowser(CHROME)).toBe(false);
    expect(isConstructBrowser(`${CHROME} Construct/`)).toBe(false);
    expect(isConstructBrowser(`${CHROME} Construct`)).toBe(false);
    expect(isConstructBrowser(`${CHROME} NotConstruct/1.0`)).toBe(false);
    expect(isConstructBrowser('construct/1.0')).toBe(false);
  });
});

describe('ideRefusedHere', () => {
  afterEach(() => {
    delete window.__STUDIO_ENV__;
    vi.restoreAllMocks();
  });

  it('refuses only another browser, and only where the deployment asks', () => {
    expect(ideRefusedHere(false, CHROME)).toBe(false);
    expect(ideRefusedHere(true, CHROME)).toBe(true);
    expect(ideRefusedHere(true, `${CHROME} Construct/0.4.2`)).toBe(false);
  });

  it("reads the deployment's env.js and this browser's User-Agent", () => {
    expect(env.ideRequiresConstruct).toBe(false);
    expect(ideRefusedHere()).toBe(false);
    window.__STUDIO_ENV__ = { IDE_REQUIRES_CONSTRUCT: 'true' };
    expect(env.ideRequiresConstruct).toBe(true);
    vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue(CHROME);
    expect(ideRefusedHere()).toBe(true);
    vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue(`${CHROME} Construct/0.4.2`);
    expect(ideRefusedHere()).toBe(false);
  });
});
