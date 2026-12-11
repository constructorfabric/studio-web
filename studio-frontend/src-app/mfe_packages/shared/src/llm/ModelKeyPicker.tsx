/**
 * Which key an LLM-backed action runs on, beside its button (issue #1130):
 * the key that will be used, and the others the person may pick instead. The
 * default is the backend's own order, so not touching it changes nothing.
 * One component for every such action (the Project domain model build, the
 * Issues tab's build).
 */

import React from 'react';
import { Button } from '@gears-frontx/ui-kit';
import { createScreenTranslations } from '../i18n/screenText';
import type { TranslationModules } from '../i18n/screenTranslations';
import { keyInUse, type ModelKey } from './modelKeys';
import styles from './ModelKeyPicker.module.css';

const join = (...names: (string | undefined)[]) => names.filter(Boolean).join(' ');

const useText = createScreenTranslations(
  'shared',
  'model-key',
  import.meta.glob('./i18n/*.json') as TranslationModules,
  './i18n'
);

const SCOPES = new Set(['profile', 'personal', 'workspace', 'organization', 'platform']);

export interface ModelKeyPickerProps {
  /** The caller's keys (`useModelKeys`); `null` while they are read. */
  keys: readonly ModelKey[] | null;
  /** The chosen key's id; `null` is the default (the first). */
  value: string | null;
  onChange: (id: string | null) => void;
  disabled?: boolean;
  className?: string;
  /** With no key: "Add a key" beside the note, most often `openProfileModelKeys(bridge)`. */
  onAddKey?: () => void;
}

// Nothing is drawn, and no dictionary loaded, until the keys are read: a
// backend without the list leaves the button exactly as it was.
export const ModelKeyPicker: React.FC<ModelKeyPickerProps> = (props) =>
  props.keys === null ? null : <KeyPicker {...props} keys={props.keys} />;

ModelKeyPicker.displayName = 'ModelKeyPicker';

const KeyPicker: React.FC<ModelKeyPickerProps & { keys: readonly ModelKey[] }> = ({
  keys,
  value,
  onChange,
  disabled,
  className,
  onAddKey,
}) => {
  const { t } = useText();
  if (keys.length === 0) {
    // One line, wrapping inside the header rather than running under its neighbours.
    return (
      <span className={join(styles.none, className)} data-model-key-none="">
        <span>{t('none')}</span>
        {onAddKey && (
          <>
            <span aria-hidden="true">—</span>
            <Button type="button" variant="link" size="sm" onClick={onAddKey} title={t('add_title')} data-model-key-add="">
              {t('add')}
            </Button>
          </>
        )}
      </span>
    );
  }
  const used = keyInUse(keys, value);
  const describe = (k: ModelKey, first: boolean) => {
    const scope = SCOPES.has(k.scope) ? t(`scope_${k.scope}`) : k.scope;
    const params = { provider: k.provider, scope, label: k.label, model: k.model ?? '' };
    const text = t(k.model ? 'option_model' : 'option', params);
    return first ? `${text} · ${t('default')}` : text;
  };
  return (
    <label className={join(styles.picker, className)} title={t('title')} data-model-key-picker="">
      <span>{t('label')}</span>
      <select
        aria-label={t('label')}
        value={used?.id ?? ''}
        disabled={disabled}
        onChange={(e) => onChange(e.target.value === keys[0].id ? null : e.target.value)}
        data-model-key-provider={used?.provider}
        data-model-key-scope={used?.scope}
      >
        {keys.map((k, i) => (
          <option key={k.id} value={k.id}>
            {describe(k, i === 0)}
          </option>
        ))}
      </select>
    </label>
  );
};
