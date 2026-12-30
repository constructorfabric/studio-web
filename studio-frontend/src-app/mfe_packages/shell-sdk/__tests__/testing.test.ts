// The init/lifecycle checks every MFE's tests share: they pass an init that
// keeps the contract and refuse one that breaks it, so a test built on them
// cannot pass vacuously.
import { describe, expect, it } from 'vitest';
import {
  expectLifecycleApp,
  expectMfeInit,
  frontxInitDouble,
  lifecycleContent,
  withFakeStudioMfeLifecycle,
} from '../testing.js';

class ServiceA {}
class ServiceB {}

/**
 * An `init.ts` over the double, in the order a test asks for. `plugins`
 * names the plugins it uses, in order (default: i18n, query-cache-shared,
 * auth-shared); `exportsApp: false` exports another object than the built
 * app; `initializeTwice` calls `initialize()` twice.
 */
function initOver(
  double: ReturnType<typeof frontxInitDouble>,
  {
    registerAfterBuild = false,
    plugins = ['i18n', 'query-cache-shared', 'auth-shared'],
    exportsApp = true,
    initializeTwice = false,
  }: { registerAfterBuild?: boolean; plugins?: string[]; exportsApp?: boolean; initializeTwice?: boolean } = {}
) {
  return async () => {
    const { module: frontx, authShared } = double;
    const register = () => {
      frontx.apiRegistry.register(ServiceA);
      frontx.apiRegistry.register(ServiceB);
      frontx.apiRegistry.initialize();
      if (initializeTwice) frontx.apiRegistry.initialize();
    };
    if (!registerAfterBuild) register();
    const chain = frontx.createFrontX() as { use: (p: unknown) => typeof chain; build: () => unknown };
    const make: Record<string, () => unknown> = {
      i18n: frontx.i18n,
      'query-cache-shared': frontx.queryCacheShared,
      'auth-shared': authShared,
    };
    const built = plugins.map((name) => make[name]()).reduce((c: typeof chain, p) => c.use(p), chain).build();
    if (registerAfterBuild) register();
    return { mfeApp: exportsApp ? built : { id: 'another-app' } };
  };
}

const PLUGINS = ['i18n', 'query-cache-shared', 'auth-shared'];

describe('expectMfeInit', () => {
  it('passes an init that registers first, uses authShared last and exports the app', async () => {
    const double = frontxInitDouble('kit-app');
    const module = await expectMfeInit(double, initOver(double), {
      services: [ServiceA, ServiceB],
      plugins: ['i18n', 'query-cache-shared', 'auth-shared'],
    });
    expect(module.mfeApp).toEqual({ id: 'kit-app' });
  });

  it('refuses an init that registers its services after build()', async () => {
    const double = frontxInitDouble('kit-app');
    await expect(
      expectMfeInit(double, initOver(double, { registerAfterBuild: true }), {
        services: [ServiceA, ServiceB],
        plugins: ['i18n', 'query-cache-shared', 'auth-shared'],
      })
    ).rejects.toThrow();
  });

  it('refuses an init whose authShared is not the last plugin', async () => {
    const double = frontxInitDouble('kit-app');
    await expect(
      expectMfeInit(double, initOver(double, { plugins: ['auth-shared', 'i18n', 'query-cache-shared'] }), {
        services: [ServiceA, ServiceB],
        plugins: ['auth-shared', 'i18n', 'query-cache-shared'],
      })
    ).rejects.toThrow();
  });

  it('refuses an init that leaves out a plugin the list names, authShared still last', async () => {
    const double = frontxInitDouble('kit-app');
    await expect(
      expectMfeInit(double, initOver(double, { plugins: ['i18n', 'auth-shared'] }), {
        services: [ServiceA, ServiceB],
        plugins: PLUGINS,
      })
    ).rejects.toThrow();
  });

  it('refuses an init that uses the plugins in another order, authShared still last', async () => {
    const double = frontxInitDouble('kit-app');
    await expect(
      expectMfeInit(double, initOver(double, { plugins: ['query-cache-shared', 'i18n', 'auth-shared'] }), {
        services: [ServiceA, ServiceB],
        plugins: PLUGINS,
      })
    ).rejects.toThrow();
  });

  it('refuses an init that exports something other than the built app', async () => {
    const double = frontxInitDouble('kit-app');
    await expect(
      expectMfeInit(double, initOver(double, { exportsApp: false }), { services: [ServiceA, ServiceB], plugins: PLUGINS })
    ).rejects.toThrow();
  });

  it('refuses an init that initializes the registry twice', async () => {
    const double = frontxInitDouble('kit-app');
    await expect(
      expectMfeInit(double, initOver(double, { initializeTwice: true }), {
        services: [ServiceA, ServiceB],
        plugins: PLUGINS,
      })
    ).rejects.toThrow();
  });

  it('refuses a service list that differs from what the init registers', async () => {
    const double = frontxInitDouble('kit-app');
    await expect(
      expectMfeInit(double, initOver(double), {
        services: [ServiceA],
        plugins: ['i18n', 'query-cache-shared', 'auth-shared'],
      })
    ).rejects.toThrow();
  });
});

describe('the lifecycle checks', () => {
  const { StudioMfeLifecycle } = withFakeStudioMfeLifecycle({
    StudioMfeLifecycle: class {},
    other: 'kept',
  }) as unknown as { StudioMfeLifecycle: new (app: unknown, theme?: unknown) => { app: unknown; theme: unknown } };

  const Screen = () => null;
  const Provider = () => null;
  class Lifecycle extends StudioMfeLifecycle {
    renderContent(bridge: unknown) {
      return { type: Provider, props: { children: { type: Screen, props: { bridge } } } };
    }
  }

  it('keep the rest of the module and record what the lifecycle was built with', () => {
    const lifecycle = new Lifecycle({ id: 'kit-app' }, 'theme-css');
    expect(lifecycle.theme).toBe('theme-css');
    expect(withFakeStudioMfeLifecycle({ other: 'kept' })).toMatchObject({ other: 'kept' });
  });

  it('accept lifecycles bound to the app, each its own instance, and refuse a shared one', () => {
    const one = new Lifecycle({ id: 'kit-app' });
    const two = new Lifecycle({ id: 'kit-app' });
    expectLifecycleApp([one, two], 'kit-app');
    expect(() => expectLifecycleApp([one, one], 'kit-app')).toThrow();
    expect(() => expectLifecycleApp(one, 'other-app')).toThrow();
  });

  it('read what renderContent draws, outermost first, with the innermost props', () => {
    const bridge = { id: 'bridge' };
    expect(lifecycleContent(new Lifecycle({ id: 'kit-app' }), bridge)).toEqual({
      types: [Provider, Screen],
      props: { bridge },
    });
  });
});
