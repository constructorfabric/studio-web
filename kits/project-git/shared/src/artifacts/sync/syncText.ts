/**
 * The sync engine's own words: why a repository's sync did not come through,
 * as the engine says it (`Refusal` of kind `i18n`, its key one of
 * `artifacts_reason_*`). Every realm that shows a sync's reason reads them
 * here (`src/artifacts/sync/i18n`), so no screen's dictionary repeats them:
 * its root loads them once (`useSyncTranslations`), and whatever shows a
 * reason reads them (`useSyncText`, `syncReasonText`).
 */

import { useScreenTranslations, type UseScreenTranslationsReturn } from '@gears-frontx/react';
import type { Refusal } from '@constructor-studio/mfe-shared';
import { createText, type ScreenText } from '@constructor-studio/mfe-shared';
import { loadScreenTranslations, type TranslationModules } from '@constructor-studio/mfe-shared';

const SCREENSET = 'shared';
const SCREEN = 'artifact-sync';

const load = loadScreenTranslations(import.meta.glob('./i18n/*.json') as TranslationModules, './i18n');

/** Loads the engine's dictionary: once, in the root of a realm that shows a sync's reason. */
export function useSyncTranslations(): UseScreenTranslationsReturn {
  return useScreenTranslations(SCREENSET, SCREEN, load);
}

/** The engine's words, wherever a reason is shown under a root that loads them. */
export const useSyncText = createText(`screen.${SCREENSET}.${SCREEN}`);

/** A refusal in the member's language: the engine's key in its dictionary, or what the provider said. */
export function syncReasonText(syncText: ScreenText, reason: Refusal): string {
  return reason.kind === 'i18n' ? syncText(reason.key) : reason.text;
}
