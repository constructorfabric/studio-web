/**
 * The language this realm's screens are in, for dates, numbers and "5 min ago"
 * (`toLocaleString(language)`, `Intl.*Format(language)`). It is the language of
 * the realm's i18n registry — the one `useTranslation()` reports, which
 * follows the shell's choice — read without requiring a `FrontXProvider`, so a
 * cell or a panel rendered on its own (a test, a story) gets `'en'` rather
 * than an error.
 */

import { useCallback, useContext, useSyncExternalStore } from 'react';
import { FrontXContext } from '@gears-frontx/react';

const NO_SUBSCRIPTION = () => () => {};

export function useScreenLanguage(): string {
  const registry = useContext(FrontXContext)?.i18nRegistry ?? null;
  const subscribe = useCallback(
    (onChange: () => void) => (registry ? registry.subscribe(onChange) : NO_SUBSCRIPTION()),
    [registry]
  );
  const read = useCallback(() => registry?.getLanguage() || 'en', [registry]);
  return useSyncExternalStore(subscribe, read, read);
}
