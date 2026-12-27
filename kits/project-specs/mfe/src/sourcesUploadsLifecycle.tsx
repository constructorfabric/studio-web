import React from 'react';
import { anchorKitThemeOnShadowHost, StudioMfeLifecycle } from '@constructor-studio/mfe-shared';
import kitTheme from '@gears-frontx/ui-kit/theme.css?inline';
import { mfeApp } from './init';
import { SourcesUploadsRoot } from './SourcesUploadsRoot';

/**
 * The ui-kit theme travels inside this bundle (`?inline`; the kit is
 * deliberately absent from sharedDeps — externalizing it would strand its CSS)
 * and is re-anchored `:root`→`:host`, because a ShadowRoot is a
 * DocumentFragment that `:root` can never reach. Rewritten once at module load
 * rather than per mount.
 */
const KIT_THEME_ON_HOST = anchorKitThemeOnShadowHost(kitTheme);

class SourcesUploadsLifecycle extends StudioMfeLifecycle {
  constructor() {
    super(mfeApp, KIT_THEME_ON_HOST);
  }

  protected renderContent(): React.ReactNode {
    return <SourcesUploadsRoot />;
  }
}

/**
 * Project › Sources' Upload documents: a slot contribution, not a screen. The
 * shell mounts it into the anchor the frame's Sources draws above its list
 * (`project.sources.content`), and shows it only where the kit is installed.
 */
export default new SourcesUploadsLifecycle();
