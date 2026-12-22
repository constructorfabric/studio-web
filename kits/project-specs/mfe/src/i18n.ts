/**
 * The screens' translations, on the framework's own screen-level i18n with
 * English under every language (`loadScreenTranslations`). Call sites write
 * `t('title')` while the registry is asked for `screen.document_types.main:title`
 * or `screen.specs.main:title`.
 */

import { useScreenTranslations, type UseScreenTranslationsReturn } from '@gears-frontx/react';
import {
  createScreenTranslations,
  createText,
  loadScreenTranslations,
  type TranslationModules,
} from '@constructor-studio/mfe-shared';

const modules = import.meta.glob('./screens/document-types/i18n/*.json') as TranslationModules;

export const useDocumentTypesTranslations = createScreenTranslations(
  'document_types',
  'main',
  modules,
  './screens/document-types/i18n'
);

/**
 * Project › Specs, which came from the project frame (projects-mfe's
 * `screen.projects.specs`, with the frame's words its root needs: the tab's
 * title and a project that does not read).
 */
const SPECS_SCREENSET = 'specs';
const SPECS_SCREEN = 'main';
export const SPECS_NAMESPACE = `screen.${SPECS_SCREENSET}.${SPECS_SCREEN}`;

const specsModules = import.meta.glob('./screens/specs/i18n/*.json') as TranslationModules;
const loadSpecsTranslations = loadScreenTranslations(specsModules, './screens/specs/i18n');

/** Loads Specs' dictionary: in its root, its section and its header actions. */
export function useSpecsSectionTranslations(): UseScreenTranslationsReturn {
  return useScreenTranslations(SPECS_SCREENSET, SPECS_SCREEN, loadSpecsTranslations);
}

export const useSpecsText = createText(SPECS_NAMESPACE);
