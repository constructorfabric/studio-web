/**
 * A screen's name as the person reads it. Tabs, menus and dialog titles take
 * the `label` an MFE's `mfe.json` (or a kit's `kit.json`) declares, which is
 * English: here it is looked up in the shell's dictionary as
 * `screen_label_<slug>` (`Docs & API` → `screen_label_docs_api`), and shown as
 * declared where the dictionary has no entry, so a new screen is never blank.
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

/** `(declared) => shown`: the translation of a declared screen label, or the label itself. */
export function useScreenLabel(): (label: string | null | undefined) => string {
  const t = useShellText();
  return useCallback(
    (label) => {
      if (!label) return '';
      const key = screenLabelKey(String(label));
      const shown = t(key);
      return shown && shown !== key && !shown.endsWith(`:${key}`) ? shown : String(label);
    },
    [t]
  );
}
