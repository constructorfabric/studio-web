// @vitest-environment node
import { describe, expect, it, vi } from 'vitest';

const build = vi.fn(() => ({ id: 'assistant-mfe-app' }));
const use = vi.fn();
const createFrontX = vi.fn(() => ({ use }));
const register = vi.fn();
const initialize = vi.fn();
const queryCacheShared = vi.fn(() => 'query-cache-shared-plugin');
const i18n = vi.fn(() => 'i18n-plugin');
use.mockImplementation(() => ({ use, build }));

vi.mock('@gears-frontx/react', () => ({
  createFrontX,
  apiRegistry: { register, initialize },
  i18n,
  queryCacheShared,
}));

const { authShared } = vi.hoisted(() => ({ authShared: vi.fn(() => 'auth-shared-plugin') }));
vi.mock('@constructor-studio/mfe-shared', () => ({ authShared }));
vi.mock('./api/ProfileKeysApiService', () => ({ ProfileKeysApiService: class ProfileKeysApiService {} }));

describe('assistant-mfe init', () => {
  it('registers the profile keys client and builds the app with the shared session', async () => {
    const module = await import('./init');
    const { ProfileKeysApiService } = await import('./api/ProfileKeysApiService');
    expect(register.mock.calls).toEqual([[ProfileKeysApiService]]);
    expect(initialize).toHaveBeenCalledTimes(1);
    expect(use.mock.calls).toEqual([['i18n-plugin'], ['query-cache-shared-plugin'], ['auth-shared-plugin']]);
    expect(module.mfeApp).toEqual({ id: 'assistant-mfe-app' });
  });
});
