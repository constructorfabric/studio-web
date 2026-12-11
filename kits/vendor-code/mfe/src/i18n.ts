/**
 * This kit's translations, on the framework's own screen-level i18n with
 * English under every language (`loadScreenTranslations`). Call sites write
 * `t('title')` while the registry is asked for `screen.vendor-snapshots.main:title`.
 */

import { createScreenTranslations, type TranslationModules } from '@constructor-studio/mfe-shared';

const modules = import.meta.glob('./screens/vendor-snapshots/i18n/*.json') as TranslationModules;

export const useVendorSnapshotsTranslations = createScreenTranslations(
  'vendor-snapshots',
  'main',
  modules,
  './screens/vendor-snapshots/i18n'
);
