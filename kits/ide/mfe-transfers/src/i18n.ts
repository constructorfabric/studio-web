/**
 * This block's translations, on the framework's own screen-level i18n with
 * English under every language (`loadScreenTranslations`). Call sites write
 * `t('title')` while the registry is asked for `screen.ide-transfers.downloads:title`.
 */

import { createScreenTranslations, type TranslationModules } from '@constructor-studio/mfe-shared';

const modules = import.meta.glob('./screens/downloads/i18n/*.json') as TranslationModules;

/** The IDE kit's "Downloads to review" block in the Inbox (the shell's `organization.inbox.content` slot). */
export const useDownloadsTranslations = createScreenTranslations(
  'ide-transfers',
  'downloads',
  modules,
  './screens/downloads/i18n'
);
