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
