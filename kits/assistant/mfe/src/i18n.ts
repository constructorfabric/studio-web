/**
 * The Assistant kit's translations, on the framework's screen-level i18n with
 * English under every language (`loadScreenTranslations`): the panel's, and
 * the model keys' it draws on the profile.
 */

import { createScreenTranslations, type TranslationModules } from '@constructor-studio/mfe-shared';

const modules = import.meta.glob('./screens/panel/i18n/*.json') as TranslationModules;
const profileKeysModules = import.meta.glob('./screens/profile-keys/i18n/*.json') as TranslationModules;

export const useAssistantTranslations = createScreenTranslations('assistant', 'main', modules, './screens/panel/i18n');

export const useProfileKeysTranslations = createScreenTranslations(
  'assistant',
  'profile_keys',
  profileKeysModules,
  './screens/profile-keys/i18n'
);
