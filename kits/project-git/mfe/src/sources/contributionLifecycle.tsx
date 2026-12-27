/**
 * The lifecycle of each of this kit's parts of the project frame: a slot
 * contribution, not a screen. The shell mounts it into the anchor the frame
 * draws, and shows it only where the kit is installed.
 *
 * The ui-kit theme travels inside this bundle (`?inline`; the kit is
 * deliberately absent from sharedDeps — externalizing it would strand its CSS)
 * and is re-anchored `:root`→`:host`, because a ShadowRoot is a
 * DocumentFragment that `:root` can never reach. Rewritten once at module load
 * rather than per mount.
 */

import React from 'react';
import { anchorKitThemeOnShadowHost, StudioMfeLifecycle } from '@constructor-studio/mfe-shared';
import kitTheme from '@gears-frontx/ui-kit/theme.css?inline';
import { mfeApp } from './sourcesInit';

const KIT_THEME_ON_HOST = anchorKitThemeOnShadowHost(kitTheme);

class SourcesContributionLifecycle extends StudioMfeLifecycle {
  constructor(private readonly Root: React.FC) {
    super(mfeApp, KIT_THEME_ON_HOST);
  }

  protected renderContent(): React.ReactNode {
    const Root = this.Root;
    return <Root />;
  }
}

/** A default export for Module Federation, drawing `Root`. */
export function contributionLifecycle(Root: React.FC): StudioMfeLifecycle {
  return new SourcesContributionLifecycle(Root);
}
