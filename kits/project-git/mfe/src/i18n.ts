/**
 * This kit's translations, on the framework's own screen-level i18n with
 * English under every language (`loadScreenTranslations`). Call sites write
 * `t('activity_title')` while the registry is asked for
 * `screen.activity.main:activity_title`.
 */

import { useScreenTranslations, type UseScreenTranslationsReturn } from '@gears-frontx/react';
import {
  createScreenTranslations,
  createText,
  loadScreenTranslations,
  type TranslationModules,
} from '@constructor-studio/mfe-shared';

const modules = import.meta.glob('./i18n/*.json') as TranslationModules;

export const useActivityTranslations = createScreenTranslations('activity', 'main', modules, './i18n');

/**
 * Project › Artifacts, which came from the project frame (projects-mfe's
 * `screen.projects.project`, with the frame's words its root needs: the tab's
 * title and a project that does not read). Why a sync did not come through is
 * the sync engine's own dictionary (mfe-shared's `useSyncText`).
 */
const ARTIFACTS_SCREENSET = 'artifacts';
const ARTIFACTS_SCREEN = 'main';
export const ARTIFACTS_NAMESPACE = `screen.${ARTIFACTS_SCREENSET}.${ARTIFACTS_SCREEN}`;

const artifactsModules = import.meta.glob('./screens/artifacts/i18n/*.json') as TranslationModules;
const loadArtifactsTranslations = loadScreenTranslations(artifactsModules, './screens/artifacts/i18n');

/** Loads Artifacts' dictionary: in its root, for its section and its header actions. */
export function useArtifactsSectionTranslations(): UseScreenTranslationsReturn {
  return useScreenTranslations(ARTIFACTS_SCREENSET, ARTIFACTS_SCREEN, loadArtifactsTranslations);
}

export const useArtifactsText = createText(ARTIFACTS_NAMESPACE);
