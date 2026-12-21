/**
 * Upload documents' words: its button, its panel and its toasts, in every
 * realm that draws them (`src/documents/upload/i18n`).
 */

import { createScreenTranslations } from '../../i18n/screenText';
import type { TranslationModules } from '../../i18n/screenTranslations';

export const useUploadText = createScreenTranslations(
  'shared',
  'document-upload',
  import.meta.glob('./i18n/*.json') as TranslationModules,
  './i18n'
);
