// Test helpers for a kit's MFE (and the portal's, through
// src-app/__test-utils__): what jsdom lacks, and a host bridge to mount a
// screen against. Needs `vitest`.

import { vi } from 'vitest';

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
