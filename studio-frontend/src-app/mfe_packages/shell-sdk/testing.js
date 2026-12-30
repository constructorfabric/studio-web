// Test helpers for a kit's MFE (and the portal's, through
// src-app/__test-utils__): what jsdom lacks, and a host bridge to mount a
// screen against. Needs `vitest`.

import { expect, vi } from 'vitest';

/** jsdom has no ResizeObserver; charts, cmdk and the ui-kit's tables measure with one. */
export function stubResizeObserver() {
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
}

// @cpt-dod:cpt-frontx-dod-react-bindings-mfe-hooks:p1

/**
 * Creates a ChildMfeBridge test double with tracked property subscriptions.
 * @param {import('./testing').CreateMfeBridgeFixtureOptions} options
 * @returns {import('./testing').MfeBridgeFixture}
 */
// @cpt-begin:cpt-frontx-dod-react-bindings-mfe-hooks:p1:inst-create-mfe-bridge-fixture
export function createMfeBridgeFixture(options) {
  const propertyValues = new Map(Object.entries(options.initialProperties ?? {}));
  const propertyCallbacks = new Map();
  const unsubscriptions = [];
  const executeActionsChain = options.executeActionsChain ?? vi.fn().mockReturnValue(undefined);
  const registerActionHandler = options.registerActionHandler ?? vi.fn();

  const getProperty = vi.fn((propertyName) => {
    if (!propertyValues.has(propertyName)) return undefined;
    return { id: propertyName, value: propertyValues.get(propertyName) };
  });

  const subscribeToProperty = vi.fn((propertyName, callback) => {
    const callbacks = propertyCallbacks.get(propertyName) ?? [];
    callbacks.push(callback);
    propertyCallbacks.set(propertyName, callbacks);
    const unsubscribe = vi.fn();
    unsubscriptions.push({ propertyName, unsubscribe });
    return unsubscribe;
  });

  const setProperty = (propertyName, value) => {
    propertyValues.set(propertyName, value);
    for (const callback of propertyCallbacks.get(propertyName) ?? []) {
      callback({ id: propertyName, value });
    }
  };

  return {
    bridge: {
      extDomainId: options.domainId,
      extensionId: options.instanceId,
      executeActionsChain,
      registerActionHandler,
      getProperty,
      subscribeToProperty,
    },
    executeActionsChain,
    getProperty,
    propertyCallbacks,
    registerActionHandler,
    setProperty,
    subscribeToProperty,
    unsubscriptions,
  };
}
// @cpt-end:cpt-frontx-dod-react-bindings-mfe-hooks:p1:inst-create-mfe-bridge-fixture

/**
 * The context `ThemeAwareReactLifecycle` puts above a mounted root, for tests
 * rendering a component that reads `useMfeBridge`/`useSharedProperty`. Pass it
 * as `FrontXProvider`'s `mfeBridge`, or to `MfeProvider` directly.
 * @param {import('@gears-frontx/react').ChildMfeBridge} bridge
 * @param {string} [extensionId]
 */
export function mfeContextValue(bridge, extensionId = 'test-extension') {
  return { bridge, extensionId, domainId: bridge.extDomainId };
}

/* global EventTarget, Event, URL -- jsdom's, or Node's own */

/**
 * An iframe as the editor's bridge sees it, without a browser: an event target
 * with a window to post to, inside a portal window that is an event target too.
 * `answersInit` makes the IDE inside reply to `studio.init`, as the real one does.
 * @param {string} src
 * @param {() => boolean} [answersInit]
 * @returns {import('./testing').StubFrame}
 */
export function stubFrame(src, answersInit = () => false) {
  const portal = new EventTarget();
  const content = { postMessage: vi.fn() };
  const frame = Object.assign(new EventTarget(), {
    src,
    contentWindow: content,
    ownerDocument: { defaultView: portal },
  });

  /** What the IDE's page posts to the portal; `source` and `origin` are the sender's. */
  const answer = (data, { source = content, origin = new URL(src).origin } = {}) => {
    const event = new Event('message');
    Object.defineProperties(event, { data: { value: data }, origin: { value: origin }, source: { value: source } });
    portal.dispatchEvent(event);
  };
  content.postMessage.mockImplementation((message) => {
    if (message.type === 'studio.init' && answersInit()) answer({ type: 'studio.status', dirty: 0 });
  });
  const load = () => void frame.dispatchEvent(new Event('load'));
  const sent = () => content.postMessage.mock.calls.map(([message]) => message);
  const types = () => sent().map((message) => message.type);
  return { frame, content, answer, load, sent, types };
}

/**
 * `@gears-frontx/react` as an MFE's `init.ts` sees it in its `init.test.ts`:
 * `createFrontX()` answers a chain whose `use` records each plugin by name and
 * whose `build` returns `app`, and `apiRegistry`/`registerSlice` only record.
 * Each plugin factory answers `'<name>-plugin'`; `authShared` stands in for
 * `@constructor-studio/mfe-shared`'s. Create it in `vi.hoisted` and return
 * `module` from the `vi.mock` factory:
 *
 *     const frontx = await vi.hoisted(async () =>
 *       (await import('@constructor-studio/shell-sdk/testing')).frontxInitDouble('people-mfe-app'));
 *     vi.mock('@gears-frontx/react', () => frontx.module);
 *     vi.mock('@constructor-studio/mfe-shared', () => ({ authShared: frontx.authShared, … }));
 *
 * @param {string} appId
 * @returns {import('./testing').FrontXInitDouble}
 */
export function frontxInitDouble(appId) {
  const app = { id: appId };
  const build = vi.fn(() => app);
  const use = vi.fn();
  const chain = { use, build };
  use.mockImplementation(() => chain);
  const createFrontX = vi.fn(() => chain);
  const register = vi.fn();
  const initialize = vi.fn();
  const registerSlice = vi.fn();
  /** @param {string} name */
  const plugin = (name) => vi.fn(() => `${name}-plugin`);
  return {
    app,
    build,
    use,
    createFrontX,
    register,
    initialize,
    registerSlice,
    authShared: plugin('auth-shared'),
    module: {
      createFrontX,
      apiRegistry: { register, initialize },
      registerSlice,
      effects: plugin('effects'),
      i18n: plugin('i18n'),
      queryCacheShared: plugin('query-cache-shared'),
    },
  };
}

/**
 * The contract every MFE's `init.ts` keeps, checked against a
 * `frontxInitDouble`: it registers exactly `services`, in that order, and
 * initializes the registry once, all before `build()` (plugin sync only finds
 * what is registered by then); it takes exactly `plugins`, in that order, with
 * `auth-shared` last (without it every read goes out with no bearer and
 * answers 401); and it exports the built app as `mfeApp`. Answers the imported
 * module for what else a test checks.
 * @template {{ mfeApp: unknown }} T
 * @param {import('./testing').FrontXInitDouble} double
 * @param {() => Promise<T>} importInit
 * @param {{ services: readonly unknown[]; plugins: readonly string[] }} expected
 * @returns {Promise<T>}
 */
export async function expectMfeInit(double, importInit, { services, plugins }) {
  const module = await importInit();
  expect(double.register.mock.calls.map(([service]) => service)).toEqual([...services]);
  expect(double.initialize).toHaveBeenCalledTimes(1);
  const built = double.build.mock.invocationCallOrder[0];
  expect(double.build).toHaveBeenCalledTimes(1);
  expect(Math.max(...double.register.mock.invocationCallOrder)).toBeLessThan(built);
  expect(double.initialize.mock.invocationCallOrder[0]).toBeLessThan(built);
  expect(double.use.mock.calls).toEqual(plugins.map((name) => [`${name}-plugin`]));
  expect(plugins.at(-1)).toBe('auth-shared');
  expect(module.mfeApp).toBe(double.app);
  return module;
}

/**
 * `@constructor-studio/mfe-shared` with `StudioMfeLifecycle` replaced by a
 * class that only keeps what it was built with (`app`, `theme`), so a
 * lifecycle module loads without mounting anything. For the `vi.mock` factory:
 *
 *     vi.mock('@constructor-studio/mfe-shared', async (importOriginal) =>
 *       (await import('@constructor-studio/shell-sdk/testing')).withFakeStudioMfeLifecycle(await importOriginal()));
 *
 * @template {object} T
 * @param {T} actual
 * @returns {T}
 */
export function withFakeStudioMfeLifecycle(actual) {
  class StudioMfeLifecycle {
    /**
     * @param {unknown} app
     * @param {unknown} [theme]
     */
    constructor(app, theme) {
      this.app = app;
      this.theme = theme;
    }
  }
  return { ...actual, StudioMfeLifecycle };
}

/**
 * Checks that each lifecycle (built over `withFakeStudioMfeLifecycle`) is
 * bound to the app `init.ts` exports, mocked as `{ id: appId }`, and that no
 * two of them are the same instance: the shell mounts one per entry.
 * @param {unknown | readonly unknown[]} lifecycles
 * @param {string} appId
 */
export function expectLifecycleApp(lifecycles, appId) {
  const all = Array.isArray(lifecycles) ? lifecycles : [lifecycles];
  for (const lifecycle of all) expect(/** @type {{ app?: unknown }} */ (lifecycle).app).toEqual({ id: appId });
  expect(new Set(all).size).toBe(all.length);
}

/**
 * What a lifecycle draws, without rendering it: the element types from the
 * outermost down, following each element's `children`, and the props of the
 * innermost. `args` are what the shell hands `renderContent` (the bridge).
 * @param {unknown} lifecycle
 * @param {...unknown} args
 * @returns {{ types: unknown[]; props: Record<string, unknown> }}
 */
export function lifecycleContent(lifecycle, ...args) {
  const types = [];
  let props = {};
  /** @type {any} */
  let node = /** @type {{ renderContent: (...a: unknown[]) => unknown }} */ (lifecycle).renderContent(...args);
  while (node && typeof node === 'object' && 'type' in node) {
    types.push(node.type);
    props = node.props ?? {};
    node = props.children;
  }
  return { types, props };
}
