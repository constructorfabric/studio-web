/**
 * The second entry of this MFE: the graph's types and which of them are
 * components, the kit's section of the Objects screen (the shell's
 * `admin.objects.content` slot). A slot contribution, not a screen: the shell
 * mounts it into the anchor the screen draws, and shows it only where this
 * kit is installed. One lifecycle singleton holds one root, so it is an entry
 * of its own.
 */

import React from 'react';
import { anchorKitThemeOnShadowHost, StudioMfeLifecycle } from '@constructor-studio/mfe-shared';
import kitTheme from '@gears-frontx/ui-kit/theme.css?inline';
import { mfeApp } from './init';
import { ObjectTypes } from './screens/object-types/ObjectTypes';

const KIT_THEME_ON_HOST = anchorKitThemeOnShadowHost(kitTheme);

class ObjectTypesLifecycle extends StudioMfeLifecycle {
  constructor() {
    super(mfeApp, KIT_THEME_ON_HOST);
  }

  protected renderContent(): React.ReactNode {
    return <ObjectTypes />;
  }
}

export default new ObjectTypesLifecycle();
