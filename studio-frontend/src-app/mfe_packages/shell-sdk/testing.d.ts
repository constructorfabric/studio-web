/** Test helpers for a kit's MFE (testing.js). */
import type { ChildMfeBridge, MfeContextValue } from '@gears-frontx/react';
import type { Mock, vi } from 'vitest';

type PropertyCallback = Parameters<ChildMfeBridge['subscribeToProperty']>[1];

export type CreateMfeBridgeFixtureOptions = {
  domainId: string;
  instanceId: string;
  initialProperties?: Record<string, string | undefined>;
  executeActionsChain?: Mock<ChildMfeBridge['executeActionsChain']>;
  registerActionHandler?: Mock<ChildMfeBridge['registerActionHandler']>;
};

export type RecordedUnsubscribe = {
  propertyName: string;
  unsubscribe: ReturnType<typeof vi.fn>;
};

export type MfeBridgeFixture = {
  bridge: ChildMfeBridge;
  executeActionsChain: Mock<ChildMfeBridge['executeActionsChain']>;
  getProperty: Mock<ChildMfeBridge['getProperty']>;
  propertyCallbacks: Map<string, PropertyCallback[]>;
  registerActionHandler: Mock<ChildMfeBridge['registerActionHandler']>;
  setProperty: (propertyName: string, value: string | undefined) => void;
  subscribeToProperty: Mock<ChildMfeBridge['subscribeToProperty']>;
  unsubscriptions: RecordedUnsubscribe[];
};

/** Installs a no-op ResizeObserver when jsdom has none. */
export declare function stubResizeObserver(): void;

/** A ChildMfeBridge test double with tracked property subscriptions. */
export declare function createMfeBridgeFixture(options: CreateMfeBridgeFixtureOptions): MfeBridgeFixture;

/** The context a mounted root sees, for tests of components reading the bridge. */
export declare function mfeContextValue(bridge: ChildMfeBridge, extensionId?: string): MfeContextValue;

export type StubFrame = {
  frame: HTMLIFrameElement;
  content: { postMessage: Mock<(message: { type?: string } & Record<string, unknown>, targetOrigin?: string) => void> };
  /** What the IDE's page posts to the portal; `source` and `origin` are the sender's. */
  answer: (data: unknown, from?: { source?: unknown; origin?: string }) => void;
  load: () => void;
  /** What the portal posted into the frame, in order. */
  sent: () => Record<string, unknown>[];
  types: () => unknown[];
};

/**
 * An iframe as the editor's bridge sees it, without a browser: an event target
 * with a window to post to, inside a portal window that is an event target too.
 * `answersInit` makes the IDE inside reply to `studio.init`, as the real one does.
 */
export declare function stubFrame(src: string, answersInit?: () => boolean): StubFrame;

type PluginFactory = Mock<() => string>;

/** `@gears-frontx/react` as an MFE's `init.ts` sees it in its test; see `frontxInitDouble`. */
export type FrontXInitDouble = {
  app: { id: string };
  build: Mock<() => { id: string }>;
  use: Mock<(plugin: unknown) => unknown>;
  createFrontX: Mock<() => unknown>;
  register: Mock<(service: unknown) => void>;
  initialize: Mock<() => void>;
  registerSlice: Mock<(slice: unknown, effects?: (dispatch: unknown) => void) => void>;
  /** Stands in for `@constructor-studio/mfe-shared`'s `authShared`. */
  authShared: PluginFactory;
  /** The mocked module: return it from `vi.mock('@gears-frontx/react', …)`. */
  module: {
    createFrontX: Mock<() => unknown>;
    apiRegistry: { register: Mock<(service: unknown) => void>; initialize: Mock<() => void> };
    registerSlice: Mock<(slice: unknown, effects?: (dispatch: unknown) => void) => void>;
    effects: PluginFactory;
    i18n: PluginFactory;
    queryCacheShared: PluginFactory;
  };
};

/** A `@gears-frontx/react` double whose `build()` answers `{ id: appId }`. */
export declare function frontxInitDouble(appId: string): FrontXInitDouble;

/**
 * Imports `init.ts` and checks the contract every MFE's init keeps: exactly
 * `services` registered and the registry initialized once, before `build()`;
 * exactly `plugins` used, `auth-shared` last; the built app exported as `mfeApp`.
 */
export declare function expectMfeInit<T extends { mfeApp: unknown }>(
  double: FrontXInitDouble,
  importInit: () => Promise<T>,
  expected: { services: readonly unknown[]; plugins: readonly string[] }
): Promise<T>;

/** `@constructor-studio/mfe-shared` with a `StudioMfeLifecycle` that only keeps its `app` and `theme`. */
export declare function withFakeStudioMfeLifecycle<T extends object>(actual: T): T;

/** Each lifecycle is bound to `{ id: appId }`, and each is its own instance. */
export declare function expectLifecycleApp(lifecycles: unknown, appId: string): void;

/** The element types a lifecycle draws, outermost first, and the innermost's props. */
export declare function lifecycleContent(
  lifecycle: unknown,
  ...args: unknown[]
): { types: unknown[]; props: Record<string, unknown> };
