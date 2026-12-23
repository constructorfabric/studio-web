/**
 * This section's translations, on the framework's own screen-level i18n with
 * English under every language (`loadScreenTranslations`). Call sites write
 * `t('title')` while the registry is asked for `screen.gitea.runners:title`.
 */

import { createScreenTranslations, type TranslationModules } from '@constructor-studio/mfe-shared';

const modules = import.meta.glob('./screens/runners/i18n/*.json') as TranslationModules;

/** The Gitea kit's section of Admin › Git spaces (the shell's `admin.git-spaces.content` slot). */
export const useRunnersTranslations = createScreenTranslations('gitea', 'runners', modules, './screens/runners/i18n');
