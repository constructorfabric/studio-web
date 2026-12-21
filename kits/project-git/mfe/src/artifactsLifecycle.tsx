import React from 'react';
import { anchorKitThemeOnShadowHost, StudioMfeLifecycle } from '@constructor-studio/mfe-shared';
import kitTheme from '@gears-frontx/ui-kit/theme.css?inline';
import { mfeApp } from './artifactsInit';
import { ArtifactsRoot } from './ArtifactsRoot';

/**
 * The ui-kit theme travels inside this bundle (`?inline`; the kit is
 * deliberately absent from sharedDeps — externalizing it would strand its CSS)
 * and is re-anchored `:root`→`:host`, because a ShadowRoot is a
 * DocumentFragment that `:root` can never reach. Rewritten once at module load
 * rather than per mount.
 */
const KIT_THEME_ON_HOST = anchorKitThemeOnShadowHost(kitTheme);

class ArtifactsLifecycle extends StudioMfeLifecycle {
  constructor() {
    // StudioMfeLifecycle puts the kit theme on the shadow host; the base class does the rest.
    super(mfeApp, KIT_THEME_ON_HOST);
  }

  protected renderContent(): React.ReactNode {
    return <ArtifactsRoot />;
  }
}

/** Project › Artifacts' lifecycle: a default export, as Module Federation expects. */
export default new ArtifactsLifecycle();
