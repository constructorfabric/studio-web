// @vitest-environment node
import { describe, it, vi } from 'vitest';
import { expectMfeInit } from '@constructor-studio/shell-sdk/testing';

const frontx = await vi.hoisted(async () =>
  (await import('@constructor-studio/shell-sdk/testing')).frontxInitDouble('api-docs-mfe-app')
);

vi.mock('@gears-frontx/react', () => frontx.module);
vi.mock('@constructor-studio/mfe-shared', () => ({ authShared: frontx.authShared }));

describe('api-docs-mfe init', () => {
  it('registers no service and builds the app with the shared session last', async () => {
    await expectMfeInit(frontx, () => import('./init'), {
      services: [],
      plugins: ['i18n', 'query-cache-shared', 'auth-shared'],
    });
  });
});
