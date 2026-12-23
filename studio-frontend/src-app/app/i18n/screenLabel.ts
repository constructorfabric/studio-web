/**
 * A screen's name as the person reads it. Tabs, menus and dialog titles take
 * the `label` an MFE's `mfe.json` declares, which is English. A kit's screen
 * brings its own words for the other languages beside it
 * (`presentation.labels`: `{ "ru": …, "ar": … }`), so the shell's dictionary
 * names no kit's screen; the shell's own screens are looked up in its
 * dictionary as `screen_label_<slug>` (`API reference` → `screen_label_api_reference`).
 * Where neither has the language, the label is shown as declared, so a new
 * screen is never blank.
 */
import { useCallback } from 'react';
import { useShellText } from './shellTranslations';

/** The dictionary key a declared label is translated under. */
export function screenLabelKey(label: string): string {
  const slug = label
    .toLowerCase()
    .normalize('NFKD')
    .replace(/[^a-z0-9]+/g, '_')
    .replace(/^_|_$/g, '');
  return `screen_label_${slug}`;
}

/** A screen's presentation, as far as its name goes. */
export interface ScreenLabelled {
  label?: unknown;
  /** The label in other languages, by language code, as the screen's manifest declares it. */
  labels?: unknown;
}

/** The screen's own word for `language`, if its manifest declares one. */
export function declaredLabel(labels: unknown, language: string | null | undefined): string | null {
  if (!language || !labels || typeof labels !== 'object' || Array.isArray(labels)) return null;
  if (!Object.prototype.hasOwnProperty.call(labels, language)) return null;
  const word: unknown = (labels as Record<string, unknown>)[language];
  return typeof word === 'string' && word.trim() !== '' ? word : null;
}

/**
 * `(declared) => shown`: a screen's name in the person's language. Given a
 * presentation, its own word for the language first; then the shell's
 * dictionary; then the label as declared.
 */
export function useScreenLabel(): (declared: string | ScreenLabelled | null | undefined) => string {
  const t = useShellText();
  const language = t.language ?? null;
  return useCallback(
    (declared) => {
      if (!declared) return '';
      const label = typeof declared === 'string' ? declared : declared.label;
      if (!label) return '';
      const own = typeof declared === 'string' ? null : declaredLabel(declared.labels, language);
      if (own) return own;
      const key = screenLabelKey(String(label));
      const shown = t(key);
      return shown && shown !== key && !shown.endsWith(`:${key}`) ? shown : String(label);
    },
    [t, language]
  );
}
