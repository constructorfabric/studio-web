// @vitest-environment node
import { describe, expect, it, vi } from 'vitest';
import { expectMfeInit } from '@constructor-studio/shell-sdk/testing';

const frontx = await vi.hoisted(async () =>
  (await import('@constructor-studio/shell-sdk/testing')).frontxInitDouble('connections-mfe-app')
);
const { ConnectorsApiService, connectSlice, initConnectEffects } = vi.hoisted(() => ({
  ConnectorsApiService: class ConnectorsApiService {},
  connectSlice: { name: 'connections/connect' },
  initConnectEffects: vi.fn(),
}));

vi.mock('@gears-frontx/react', () => frontx.module);
// The connector client is shared with the other MFE; `init.ts` imports it from the package.
vi.mock('@constructor-studio/mfe-shared', () => ({ ConnectorsApiService, authShared: frontx.authShared }));
vi.mock('./slices/connectSlice', () => ({ connectSlice }));
vi.mock('./effects/connectEffects', () => ({ initConnectEffects }));

describe('connections-mfe init', () => {
  it('registers the connector client before building the app, and its slice after it', async () => {
    const module = await expectMfeInit(frontx, () => import('./init'), {
      services: [ConnectorsApiService],
      plugins: ['effects', 'i18n', 'query-cache-shared', 'auth-shared'],
    });
    expect(frontx.build.mock.invocationCallOrder[0]).toBeLessThan(frontx.registerSlice.mock.invocationCallOrder[0]);

    // The effects initializer is wrapped rather than passed straight through:
    // `registerSlice` hands it only a dispatch, and the write path needs the app
    // to invalidate the shared cache after the form may already be unmounted.
    expect(frontx.registerSlice).toHaveBeenCalledWith(connectSlice, expect.any(Function));
    const initEffects = frontx.registerSlice.mock.calls[0]?.[1] as (dispatch: unknown) => void;
    const dispatch = vi.fn();
    initEffects(dispatch);
    expect(initConnectEffects).toHaveBeenCalledWith(dispatch, module.mfeApp);
  });
});
