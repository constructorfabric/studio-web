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
