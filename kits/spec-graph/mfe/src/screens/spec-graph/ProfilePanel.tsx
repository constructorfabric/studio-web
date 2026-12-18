/**
 * The project's profile in Graph settings: how the service reads this repository (its preset, and
 * which keys the repository's .spec-quality.json or the project's own overrides set), and what the
 * repository shows when the service works the profile out again: each finding with its numbers, the
 * proposal among them, and what accepting it would change in the findings. Accepting keeps the
 * proposal as the project's profile in the service; nothing is written to the repository. A
 * changed profile takes effect on the next build.
 */

import React, { useEffect, useState } from 'react';
import { apiRegistry } from '@gears-frontx/react';
import { Badge, Button } from '@gears-frontx/ui-kit';
import { refusalText } from '@constructor-studio/mfe-shared';
import { SpecGraphApiService } from '../../api/SpecGraphApiService';
import type { ProfileInference, ProfileView } from '../../api/types';
import { useSpecGraphTranslations } from '../../i18n';
import styles from './SpecGraphScreen.module.css';

type Text = ReturnType<typeof useSpecGraphTranslations>['t'];

const message = (e: unknown) => refusalText(e) ?? (e instanceof Error ? e.message : String(e));

export const ProfilePanel: React.FC<{
  projectId: string;
  t: Text;
  /** The profile changed: offer to build the graph again. */
  onChanged: () => void;
}> = ({ projectId, t, onChanged }) => {
  const api = apiRegistry.getService(SpecGraphApiService);
  const [view, setView] = useState<ProfileView | null>(null);
  const [inferred, setInferred] = useState<ProfileInference | null>(null);
  const [busy, setBusy] = useState<'infer' | 'save' | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);
  const [read, setRead] = useState(0);

  useEffect(() => {
    let live = true;
    api
      .profile({ projectId })
      .fetch({ staleTime: 0 })
      .then((r) => live && setView(r.answer))
      .catch((e: unknown) => live && setError(message(e)));
    return () => {
      live = false;
    };
  }, [api, projectId, read]);

  const infer = async () => {
    setBusy('infer');
    setError(null);
    setSaved(false);
    try {
      setInferred((await api.inferProfile(projectId).fetch({ effect: true })).answer);
    } catch (e) {
      setError(message(e));
    } finally {
      setBusy(null);
    }
  };
  const keep = async (overrides: Record<string, unknown>) => {
    setBusy('save');
    setError(null);
    try {
      await api.setProfile(projectId).fetch({ overrides });
      setInferred(null);
      setSaved(true);
      setRead((n) => n + 1);
      onChanged();
    } catch (e) {
      setError(message(e));
    } finally {
      setBusy(null);
    }
  };

  const sources = view?.profile.sources ?? {};
  const overridden = Object.keys(view?.overrides ?? {}).length > 0;
  const proposal = inferred && Object.keys(inferred.proposed).length > 0;
  return (
    <fieldset className={styles.traceModes} aria-label={t('profile_legend')}>
      <legend className={styles.label}>{t('profile_legend')}</legend>
      <p className={styles.muted}>{t('profile_hint')}</p>
      {view && (
        <p className={styles.message}>
          {t('profile_preset', { preset: view.profile.preset })}{' '}
          {sources.repository?.length ? (
            <span>{t('profile_from_repository', { keys: sources.repository.join(', ') })} </span>
          ) : null}
          {sources.service?.length ? (
            <span>{t('profile_from_service', { keys: sources.service.join(', ') })}</span>
          ) : null}
          {!sources.repository?.length && !sources.service?.length && <span>{t('profile_preset_only')}</span>}
        </p>
      )}
      {view?.errors.length ? <p className={styles.error}>{view.errors.join('; ')}</p> : null}
      <div className={styles.rowActions}>
        <Button type="button" size="sm" variant="outline" disabled={!!busy} onClick={() => void infer()}>
          {busy === 'infer' ? t('profile_inferring') : t('profile_infer')}
        </Button>
        {overridden && !inferred && (
          <Button type="button" size="sm" variant="ghost" disabled={!!busy} onClick={() => void keep({})}>
            {t('profile_clear')}
          </Button>
        )}
        {saved && <Badge variant="outline">{t('profile_saved')}</Badge>}
      </div>
      {inferred && (
        <div className={styles.groupItems}>
          <ul className={styles.related} aria-label={t('profile_evidence')}>
            {inferred.evidence.map((e) => (
              <li key={`${e.key}|${e.says}`} data-proposed={e.proposed ? 'yes' : undefined}>
                {e.proposed && <Badge variant="secondary">{t('profile_proposed')}</Badge>} <code>{e.key}</code> {e.says}
              </li>
            ))}
          </ul>
          {proposal ? (
            <>
              {inferred.effect && (
                <p className={styles.message}>
                  {t('profile_effect', {
                    before: inferred.effect.before.findings,
                    after: inferred.effect.after.findings,
                    blockingBefore: inferred.effect.before.blocking,
                    blockingAfter: inferred.effect.after.blocking,
                  })}{' '}
                  {Object.entries(inferred.effect.changes)
                    .map(([k, [a, b]]) => `${k.replace('|', ' · ')} ${a} → ${b}`)
                    .join('; ')}
                </p>
              )}
              {inferred.effect?.by_language && (
                <ul className={styles.related} aria-label={t('profile_by_language')}>
                  {Object.entries(inferred.effect.by_language).map(([ext, rules]) => (
                    <li key={ext}>
                      <code>{ext === 'other' ? t('profile_other_files') : `.${ext}`}</code>{' '}
                      {Object.keys(rules).length
                        ? Object.entries(rules)
                            .map(([k, n]) => `+${n} ${k.replace('|', ' · ')}`)
                            .join(', ')
                        : t('profile_language_nothing')}
                    </li>
                  ))}
                </ul>
              )}
              <div className={styles.rowActions}>
                <Button type="button" size="sm" disabled={!!busy} onClick={() => void keep(inferred.accept)}>
                  {t('profile_accept')}
                </Button>
                <Button type="button" size="sm" variant="ghost" onClick={() => setInferred(null)}>
                  {t('profile_decline')}
                </Button>
              </div>
            </>
          ) : (
            <p className={styles.muted}>{t('profile_nothing')}</p>
          )}
        </div>
      )}
      {error && <p className={styles.error}>{error}</p>}
    </fieldset>
  );
};
