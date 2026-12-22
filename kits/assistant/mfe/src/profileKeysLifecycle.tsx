/**
 * The second entry of this MFE: the model keys kept in the person's profile,
 * the kit's section of Profile › Your connections (the shell's
 * `admin.profile.connections` slot). A slot contribution, not a screen: the
 * shell mounts it into the anchor the profile draws, and shows it only where
 * this kit is installed. One lifecycle singleton holds one root, so it is an
 * entry of its own.
 */

import React from 'react';
import { anchorKitThemeOnShadowHost, StudioMfeLifecycle } from '@constructor-studio/mfe-shared';
import kitTheme from '@gears-frontx/ui-kit/theme.css?inline';
import { mfeApp } from './init';
import { ProfileKeys } from './screens/profile-keys/ProfileKeys';

const KIT_THEME_ON_HOST = anchorKitThemeOnShadowHost(kitTheme);

class ProfileKeysLifecycle extends StudioMfeLifecycle {
  constructor() {
    super(mfeApp, KIT_THEME_ON_HOST);
  }

  protected renderContent(): React.ReactNode {
    return <ProfileKeys />;
  }
}

export default new ProfileKeysLifecycle();
