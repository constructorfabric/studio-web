/**
 * The third entry of this MFE: the Product kit's block on Project › Overview
 * (the shell's `project.overview.content` slot), "What the product is". It
 * was the first step of Project › Product, where it changed nothing on that
 * page: the kind is the project's, read first where the project is.
 *
 * Its own entry because one lifecycle singleton holds one root, as the Gears
 * matcher kit's screens are.
 */

import React, { useMemo } from 'react';
import { useSharedProperty, type ChildMfeBridge } from '@gears-frontx/react';
import {
  anchorKitThemeOnShadowHost,
  STUDIO_SHARED_PROPERTY_CONTEXT_ORGANIZATION,
  STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT,
  STUDIO_SHARED_PROPERTY_CONTEXT_WORKSPACE,
  StudioMfeLifecycle,
  useHostChrome,
} from '@constructor-studio/mfe-shared';
import kitTheme from '@gears-frontx/ui-kit/theme.css?inline';
import { mfeApp } from './init';
import { ScopeContext, type Scope } from './screens/common';
import { ProductKindStep } from './screens/product/flow/ProductKindStep';

const idOf = (v: unknown): string | null =>
  typeof v === 'string' && v
    ? v
    : v && typeof v === 'object' && typeof (v as { id?: unknown }).id === 'string' && (v as { id: string }).id
      ? (v as { id: string }).id
      : null;

export const ProductKindOnOverview: React.FC<{ bridge: ChildMfeBridge }> = ({ bridge }) => {
  const projectId = idOf(useSharedProperty(STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT));
  const workspaceId = idOf(useSharedProperty(STUDIO_SHARED_PROPERTY_CONTEXT_WORKSPACE));
  const orgId = idOf(useSharedProperty(STUDIO_SHARED_PROPERTY_CONTEXT_ORGANIZATION));
  const { containerRef, dataTheme, language } = useHostChrome();
  const scope: Scope | null = useMemo(
    () => (projectId ? { projectId, workspaceId, orgId, language, bridge, container: containerRef } : null),
    [projectId, workspaceId, orgId, language, bridge, containerRef]
  );
  return (
    <div ref={containerRef} data-theme={dataTheme} data-product-kind-overview>
      {scope && (
        <ScopeContext.Provider value={scope}>
          {/* Keyed by the scope: another project is another read, from nothing. */}
          <ProductKindStep key={`${projectId}:${orgId ?? ''}`} />
        </ScopeContext.Provider>
      )}
    </div>
  );
};

class OverviewLifecycle extends StudioMfeLifecycle {
  constructor() {
    super(mfeApp, anchorKitThemeOnShadowHost(kitTheme));
  }

  protected renderContent(bridge: ChildMfeBridge): React.ReactNode {
    return <ProductKindOnOverview bridge={bridge} />;
  }
}

export default new OverviewLifecycle();
