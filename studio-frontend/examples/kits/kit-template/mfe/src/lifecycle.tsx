import React from 'react';
import type { ChildMfeBridge } from '@gears-frontx/react';
import { anchorKitThemeOnShadowHost, StudioMfeLifecycle } from '@constructor-studio/mfe-shared';
import kitTheme from '@gears-frontx/ui-kit/theme.css?inline';
import { mfeApp } from './init';
import { MyScreen } from './MyScreen';

/** The ui-kit theme travels inside the bundle, re-anchored on the shadow host. */
const KIT_THEME_ON_HOST = anchorKitThemeOnShadowHost(kitTheme);

/** `./lifecycle`: the entry mfe.json's screen extension mounts. */
class MyKitLifecycle extends StudioMfeLifecycle {
  constructor() {
    super(mfeApp, KIT_THEME_ON_HOST);
  }

  protected renderContent(bridge: ChildMfeBridge): React.ReactNode {
    return <MyScreen bridge={bridge} />;
  }
}

/** Module Federation expects a default export with mount and unmount. */
export default new MyKitLifecycle();
