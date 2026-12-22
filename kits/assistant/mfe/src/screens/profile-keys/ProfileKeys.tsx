/**
 * The model keys kept in the person's profile (credstore `anthropic-key`,
 * `openai-key`), which every call of theirs uses before any connection: the
 * provider and that it is saved, never the value, and a way to remove it
 * (issue #1130). A stale one used to shadow a fresh connection unseen.
 *
 * The Assistant kit's section of Profile › Your connections (the shell's
 * `admin.profile.connections` slot; the screen names no kit): shown where the
 * kit is installed, before the person's connections in each organization.
 *
 * "Add a key" saves one: a provider the proxy is configured with
 * (`GET /studio-llm/v1/providers`) and a value, written as a private credstore
 * secret under that provider's `secret_ref` — replaced when one is there. The
 * value is never shown back. Opened by "Add a key" beside a build
 * (`openProfileModelKeys`), it scrolls to the keys and, when the person has
 * none, opens the form at once.
 */

import React, { useCallback, useEffect, useRef, useState } from 'react';
import { apiRegistry } from '@gears-frontx/react';
import { Button, Input, NativeSelect, NativeSelectOption } from '@gears-frontx/ui-kit';
import {
  errorMessage,
  refusalText,
  responseStatus,
  screenView,
  useHostChrome,
  type ScreenText,
} from '@constructor-studio/mfe-shared';
import { PROFILE_MODEL_KEYS_VIEW, type ModelKey } from '@constructor-studio/assistant-shared';
import { ProfileKeysApiService } from '../../api/ProfileKeysApiService';
import type { ModelProvider } from '../../api/types';
import { useProfileKeysTranslations } from '../../i18n';
import { profileKeyChoices } from '../../model/profileKeys';
import styles from './ProfileKeys.module.css';

/** The gear's own words for a refusal, else the error's message. */
const errText = (e: unknown): string => refusalText(e) ?? errorMessage(e);

export const ProfileKeys: React.FC = () => {
  const { containerRef, dataTheme } = useHostChrome();
  const { t, loading } = useProfileKeysTranslations();
  // The root is drawn even while empty: the host's chrome (direction, theme) hangs on it.
  return (
    <div ref={containerRef} className={styles.root} data-theme={dataTheme} data-profile-keys-root>
      {!loading && <Keys t={t} />}
    </div>
  );
};

ProfileKeys.displayName = 'ProfileKeys';

function Keys({ t }: { t: ScreenText }) {
  const api = apiRegistry.getService(ProfileKeysApiService);
  const [keys, setKeys] = useState<ModelKey[] | null>(null);
  const [providers, setProviders] = useState<ModelProvider[]>([]);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);
  const [provider, setProvider] = useState('');
  const [value, setValue] = useState('');
  // Opened by "Add a key" beside a build (`openProfileModelKeys`): scroll to
  // the keys and, when the person has none, open the form at once.
  const toKeys = useRef(screenView(window.location.search) === PROFILE_MODEL_KEYS_VIEW);

  const read = useCallback(
    () =>
      Promise.resolve()
        .then(() => api.keys.fetch({ staleTime: 0 }))
        .then((list) => {
          const own = (list?.items ?? []).filter((k) => k.scope === 'profile');
          setKeys(own);
          // Sent here by "Add a key" with none saved: the form is open already.
          if (toKeys.current && own.length === 0) setAdding(true);
        })
        // A backend without the list: nothing to show here.
        .catch(() => setKeys([])),
    [api]
  );
  useEffect(() => {
    void read();
  }, [read]);
  useEffect(() => {
    let live = true;
    Promise.resolve()
      .then(() => api.providers.fetch({ staleTime: 0 }))
      .then((list) => live && setProviders(list?.items ?? []))
      // A backend without the list: no keys can be added from here.
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [api]);

  const choices = profileKeyChoices(providers, keys ?? []);
  const chosen = choices.find((c) => c.name === provider) ?? choices[0] ?? null;

  const open = () => {
    setAdding(true);
    setProvider(choices[0]?.name ?? '');
    setValue('');
    setError(null);
  };

  // Sent here by "Add a key": scroll to the keys once they are drawn.
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!toKeys.current || keys === null || (keys.length === 0 && choices.length === 0)) return;
    toKeys.current = false;
    box.current?.scrollIntoView?.({ block: 'center' });
    box.current?.focus({ preventScroll: true });
  }, [keys, choices.length]);

  const save = async (e: React.FormEvent) => {
    e.preventDefault();
    const secret = value.trim();
    if (!chosen || !secret) return;
    setBusy('save');
    setError(null);
    try {
      const body = { value: secret, sharing: 'private' as const };
      if (chosen.saved) {
        await api.rotateSecret(chosen.secret_ref).fetch(body);
      } else {
        try {
          await api.createSecret.fetch({ reference: chosen.secret_ref, ...body });
        } catch (err) {
          // 409: the reference exists already (saved since the list was read). Overwrite it.
          if (responseStatus(err) !== 409) throw err;
          await api.rotateSecret(chosen.secret_ref).fetch(body);
        }
      }
      setValue('');
      setAdding(false);
      await read();
    } catch (err) {
      setError(errText(err));
    } finally {
      setBusy(null);
    }
  };

  const remove = async (key: ModelKey) => {
    setBusy(key.id);
    setError(null);
    try {
      // The label of a profile key is its credstore reference.
      await api.deleteSecret(key.label).fetch(undefined);
      await read();
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(null);
    }
  };

  if (!keys || (keys.length === 0 && choices.length === 0)) return null;
  return (
    <div data-profile-keys ref={box} tabIndex={-1} aria-label={t('keys')}>
      {keys.length > 0 && (
        <ul className={styles.rows}>
          {keys.map((k) => (
            <li key={k.id} data-profile-key={k.provider}>
              <span className={styles.name}>{k.provider}</span>
              <span className={styles.sub}>{t('key_saved')}</span>
              <code className={styles.mono}>{k.label}</code>
              <Button
                size="sm"
                variant="ghost"
                title={t('key_remove_hint')}
                disabled={busy !== null}
                onClick={() => void remove(k)}
              >
                {t('remove')}
              </Button>
            </li>
          ))}
        </ul>
      )}
      {choices.length > 0 &&
        (adding ? (
          <form className={styles.inline} onSubmit={(e) => void save(e)} data-profile-key-add>
            <NativeSelect
              size="sm"
              value={chosen?.name ?? ''}
              aria-label={t('key_provider')}
              onChange={(e) => setProvider(e.target.value)}
            >
              {choices.map((c) => (
                <NativeSelectOption key={c.name} value={c.name}>
                  {c.saved ? t('key_provider_saved', { provider: c.name }) : c.name}
                </NativeSelectOption>
              ))}
            </NativeSelect>
            <Input
              type="password"
              autoComplete="off"
              value={value}
              placeholder={t('key_value')}
              aria-label={t('key_value')}
              onChange={(e) => setValue(e.target.value)}
            />
            <Button type="submit" size="sm" disabled={busy !== null || !value.trim()}>
              {chosen?.saved ? t('key_replace') : t('save')}
            </Button>
            <Button type="button" size="sm" variant="ghost" disabled={busy !== null} onClick={() => setAdding(false)}>
              {t('cancel')}
            </Button>
          </form>
        ) : (
          <Button size="sm" variant="outline" title={t('key_add_hint')} disabled={busy !== null} onClick={open}>
            {t('key_add')}
          </Button>
        ))}
      {error && (
        <p role="alert" className={styles.error}>
          {error}
        </p>
      )}
    </div>
  );
}
