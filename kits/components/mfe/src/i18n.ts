/**
 * This kit's translations, on the framework's own screen-level i18n with
 * English under every language (`loadScreenTranslations`). Call sites write
 * `t('title')` while the registry is asked for `screen.components.main:title`.
 */

import { createScreenTranslations, type TranslationModules } from '@constructor-studio/mfe-shared';

const modules = import.meta.glob('./screens/components/i18n/*.json') as TranslationModules;

export const useComponentsTranslations = createScreenTranslations(
  'components',
  'main',
  modules,
  './screens/components/i18n'
);

const objectTypesModules = import.meta.glob('./screens/object-types/i18n/*.json') as TranslationModules;

/** The kit's section of Objects (the shell's `admin.objects.content` slot): its own words. */
export const useObjectTypesTranslations = createScreenTranslations(
  'components',
  'object_types',
  objectTypesModules,
  './screens/object-types/i18n'
);
