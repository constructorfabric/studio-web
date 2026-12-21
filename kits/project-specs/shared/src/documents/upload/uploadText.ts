/**
 * Upload documents' words: its button, its panel and its toasts, in every
 * realm that draws them (`src/documents/upload/i18n`).
 */

import { createScreenTranslations, type TranslationModules } from '@constructor-studio/mfe-shared';

export const useUploadText = createScreenTranslations(
  'shared',
  'document-upload',
  import.meta.glob('./i18n/*.json') as TranslationModules,
  './i18n'
);
