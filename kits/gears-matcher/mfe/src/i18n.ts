/**
 * This kit's translations, on the framework's own screen-level i18n with
 * English under every language (`loadScreenTranslations`). One dictionary per
 * screen: call sites write `t('title')` while the registry is asked for
 * `screen.gears_matcher.<screen>:title`.
 */

import { createScreenTranslations, type TranslationModules } from '@constructor-studio/mfe-shared';

const match = import.meta.glob('./screens/match/i18n/*.json') as TranslationModules;
const matcher = import.meta.glob('./screens/matcher/i18n/*.json') as TranslationModules;

/** Project › Gear match: what the gears-matcher read in the specs, and a starter gear for a gap. */
export const useMatchTranslations = createScreenTranslations('gears_matcher', 'match', match, './screens/match/i18n');

/** Organization › Gears matcher: the service's state, its run settings and the organization's default strategy. */
export const useMatcherTranslations = createScreenTranslations(
  'gears_matcher',
  'matcher',
  matcher,
  './screens/matcher/i18n'
);
