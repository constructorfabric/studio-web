/**
 * Admin › Platform administrators (ADR-0018 Amendment 1): who administers
 * this installation, and making somebody one or taking it back without a
 * change to the installation's configuration.
 *
 * An administrator the configuration names (`installation`) is listed and
 * cannot be revoked here: the next start would make them one again. A
 * granted one says who granted it and when. The backend refuses the last
 * administrator's revoke and anybody who is not a platform administrator;
 * the section shows those refusals rather than guessing.
 */

import { useCallback, useEffect, useMemo, useState } from 'react';
import { apiRegistry } from '@gears-frontx/react';
import { Badge, Button, Card, CardContent, Input, NativeSelect, NativeSelectOption } from '@gears-frontx/ui-kit';
import { GridFailed } from '@constructor-studio/mfe-shared/grid';
import { AdminApiService } from '../../api/AdminApiService';
import type { PlatformAdministrator, PlatformIdentity } from '../../api/types';
import { initials } from '../../model/members';
import { ErrorLine, Header, errText, useAdmin, useConfirm, when } from './common';
import styles from './Admin.module.css';

const NO_ADMINS: PlatformAdministrator[] = [];

export const nameOfAdmin = (a: PlatformAdministrator): string =>
  a.display_name || a.email || a.subjects[0] || a.person_id;

/** The identities that can be offered: not an administrator already. */
export function candidatesOf(
  identities: PlatformIdentity[],
  admins: PlatformAdministrator[]
): PlatformIdentity[] {
  const taken = new Set(admins.flatMap((a) => a.subjects));
  return identities
    .filter((i) => !taken.has(i.id))
    .sort((a, b) => (a.display_name || a.email || a.username).localeCompare(b.display_name || b.email || b.username));
}

export function PlatformAdminsSection() {
  const { t, language } = useAdmin();
  const api = apiRegistry.getService(AdminApiService);
  const [admins, setAdmins] = useState<PlatformAdministrator[] | null>(null);
  // `null` until the directory first answers: "nobody to choose" only then.
  const [identities, setIdentities] = useState<PlatformIdentity[] | null>(null);
  // The directory stops at a ceiling (`truncated`), and can fail on its own.
  const [partial, setPartial] = useState(false);
  const [directoryError, setDirectoryError] = useState<string | null>(null);
  const [readError, setReadError] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [subject, setSubject] = useState('');
  const [email, setEmail] = useState('');
  const [busy, setBusy] = useState(false);
  const [tick, setTick] = useState(0);
  const load = useCallback(() => setTick((n) => n + 1), []);
  const [ask, confirmDialog] = useConfirm();

  useEffect(() => {
    let live = true;
    api.platformAdministrators.fetch({ staleTime: 0 }).then(
      ({ items }) => {
        if (!live) return;
        setAdmins(items);
        setReadError(null);
      },
      (e: unknown) => {
        if (!live) return;
        setAdmins([]);
        setReadError(errText(e));
      }
    );
    // The picker is a convenience: without the directory, an address still
    // works for somebody who has signed in, so its failure is shown, not fatal.
    api.platformIdentities.fetch({ staleTime: 0 }).then(
      ({ items, truncated }) => {
        if (!live) return;
        setIdentities(items);
        setPartial(Boolean(truncated));
        setDirectoryError(null);
      },
      (e: unknown) => {
        if (!live) return;
        setIdentities([]);
        setPartial(false);
        setDirectoryError(errText(e));
      }
    );
    return () => {
      live = false;
    };
  }, [api, tick]);

  const list = admins ?? NO_ADMINS;
  const candidates = useMemo(() => candidatesOf(identities ?? [], admins ?? NO_ADMINS), [identities, admins]);

  const grant = useCallback(
    async (body: { subject: string } | { email: string }) => {
      setBusy(true);
      setError(null);
      try {
        await api.grantPlatformAdministrator.fetch(body);
        setSubject('');
        setEmail('');
        load();
      } catch (e) {
        setError(errText(e));
      } finally {
        setBusy(false);
      }
    },
    [api, load]
  );

  const revoke = useCallback(
    (admin: PlatformAdministrator) =>
      ask(
        {
          title: t('padm_revoke_title', { name: nameOfAdmin(admin) }),
          body: t('padm_revoke_body'),
          confirmLabel: t('padm_revoke'),
        },
        async () => {
          await api.revokePlatformAdministrator(admin.person_id).fetch(undefined);
          load();
        }
      ),
    [api, ask, t, load]
  );

  return (
    <>
      <Header
        title={t('padm_title')}
        info={
          <>
            <p>{t('padm_about')}</p>
            <p>{t('padm_about_installation')}</p>
          </>
        }
        status={list.length > 0 && <Badge variant="secondary">{t('padm_count', { count: list.length })}</Badge>}
      />
      {error && <ErrorLine>{error}</ErrorLine>}
      <Card data-platform-admins>
        <CardContent className={styles.cardBody}>
          {admins === null ? (
            <p className={styles.muted}>{t('reading')}</p>
          ) : readError ? (
            <div data-platform-admins-refused>
              <GridFailed message={readError} retry={t('retry')} onRetry={load} />
            </div>
          ) : (
            <ul className={styles.rows}>
              {list.map((a) => (
                <li key={a.person_id} data-platform-admin={a.person_id}>
                  <div className={`${styles.person} ${styles.grow}`}>
                    <span className={styles.avatar}>{initials(nameOfAdmin(a))}</span>
                    <div>
                      <div className={styles.name}>{nameOfAdmin(a)}</div>
                      <div className={styles.sub}>
                        {a.source === 'installation'
                          ? t('padm_from_installation')
                          : a.granted_by
                            ? t('padm_granted_by', {
                                name: a.granted_by_name || a.granted_by,
                                at: when(a.granted_at_epoch_ms, language),
                              })
                            : t('padm_granted_since', { at: when(a.since_epoch_ms, language) })}
                      </div>
                    </div>
                  </div>
                  <Badge variant={a.source === 'installation' ? 'outline' : 'secondary'} data-platform-admin-source>
                    {a.source === 'installation' ? t('padm_source_installation') : t('padm_source_granted')}
                  </Badge>
                  {a.revocable && (
                    <Button
                      size="sm"
                      variant="outline"
                      onClick={() => revoke(a)}
                      aria-label={t('padm_revoke_for', { name: nameOfAdmin(a) })}
                      data-platform-admin-revoke
                    >
                      {t('padm_revoke')}
                    </Button>
                  )}
                </li>
              ))}
            </ul>
          )}
        </CardContent>
      </Card>
      <Card data-platform-admin-grant>
        <CardContent className={styles.cardBody}>
          <h3 className={styles.subtitle}>{t('padm_grant_title')}</h3>
          <p className={styles.muted}>{t('padm_grant_about')}</p>
          {directoryError && (
            <div className={styles.inline} data-platform-admin-directory-failed>
              <ErrorLine>{t('padm_directory_failed', { error: directoryError })}</ErrorLine>
              <Button size="sm" variant="outline" onClick={load}>
                {t('retry')}
              </Button>
            </div>
          )}
          {partial && (
            <p role="status" className={styles.muted} data-platform-admin-directory-partial>
              {t('padm_directory_partial')}
            </p>
          )}
          <form
            className={styles.inline}
            onSubmit={(e) => {
              e.preventDefault();
              if (subject) void grant({ subject });
            }}
          >
            <NativeSelect
              size="sm"
              aria-label={t('padm_pick')}
              value={subject}
              onChange={(e) => setSubject(e.target.value)}
              data-platform-admin-pick
            >
              <NativeSelectOption value="" disabled>
                {directoryError
                  ? t('padm_pick_unavailable')
                  : identities === null
                    ? t('reading')
                    : candidates.length === 0
                    ? t('padm_pick_none')
                    : t('padm_pick')}
              </NativeSelectOption>
              {candidates.map((i) => (
                <NativeSelectOption key={i.id} value={i.id}>
                  {i.display_name ? `${i.display_name} · ${i.email || i.username}` : i.email || i.username}
                </NativeSelectOption>
              ))}
            </NativeSelect>
            <Button type="submit" size="sm" disabled={busy || !subject} data-platform-admin-grant-pick>
              {t('padm_grant')}
            </Button>
          </form>
          <form
            className={styles.inline}
            onSubmit={(e) => {
              e.preventDefault();
              if (email.trim()) void grant({ email: email.trim() });
            }}
          >
            <Input
              className={styles.search}
              type="email"
              aria-label={t('padm_email')}
              placeholder={t('padm_email_placeholder')}
              value={email}
              onChange={(e) => setEmail(e.target.value)}
              data-platform-admin-email
            />
            <Button type="submit" size="sm" disabled={busy || !email.trim()} data-platform-admin-grant-email>
              {t('padm_grant')}
            </Button>
          </form>
          <p className={styles.muted}>{t('padm_email_hint')}</p>
        </CardContent>
      </Card>
      {confirmDialog}
    </>
  );
}
