import React from 'react';
import { anchorKitThemeOnShadowHost, StudioMfeLifecycle } from '@constructor-studio/mfe-shared';
import kitTheme from '@gears-frontx/ui-kit/theme.css?inline';
import { mfeApp } from './init';
import { SourcesUploadsRoot } from './SourcesUploadsRoot';

/** The ui-kit theme, re-anchored `:root`→`:host` once at module load (see `sourcesUploadsLifecycle.tsx`). */
const KIT_THEME_ON_HOST = anchorKitThemeOnShadowHost(kitTheme);

class ArtifactsUploadsLifecycle extends StudioMfeLifecycle {
  constructor() {
    super(mfeApp, KIT_THEME_ON_HOST);
  }

  protected renderContent(): React.ReactNode {
    return <SourcesUploadsRoot place="artifacts" />;
  }
}

/**
 * Upload documents above the Git kit's Artifacts list: a slot contribution,
 * not a screen. The shell mounts it into the anchor that list draws
 * (`project.files.content`), and shows it only where this kit is installed;
 * it shares the project's own documents with the list.
 */
export default new ArtifactsUploadsLifecycle();
