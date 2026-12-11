/**
 * The ref "Build in <environment>" takes, beside the button: a dropdown of
 * the project's branches as the server's checkout last fetched them, newest
 * first, opening on the branch last pushed from the IDE (else the base), and
 * "Other ref…", which opens a field for a tag or a commit. The refresh button
 * asks the server to fetch the branch heads from the provider first, so a
 * branch pushed a moment ago can be picked without a sync.
 *
 * A real `<select>` (the kit's NativeSelect): it reads as a choice of branch,
 * and the OS draws its list, which a datalist in Electron did not do well.
 */

import React, { useCallback, useEffect, useState } from 'react';
import { Button, Input, NativeSelect, NativeSelectOption } from '@gears-frontx/ui-kit';
import type { BuildRefs } from '../../api/types';
import { fetchWarnings, isOtherRef, refError, refOptionLabel, refOptions } from '../../model/build-ref';
import { useApi, useReleases } from './parts';
import styles from './ReleasesScreen.module.css';

/** The select's value for "Other ref…": no branch can be called this (`git check-ref-format` refuses a space). */
export const OTHER_REF = ' other';

/** What [`useBuildRefs`] gives the screen. */
export interface BuildRefsRead {
  /** `null` until (or unless) the server answers. */
  refs: BuildRefs | null;
  /** A fetch from the provider is under way. */
  refreshing: boolean;
  /** The last refresh got no answer at all (an older backend, the network). */
  refreshFailed: boolean;
  /** Read the refs again, the branch heads fetched from the provider first. */
  refresh: () => void;
}

/** The project's refs, read while `enabled`, again each `round`, and fetched from the provider on `refresh`. */
export function useBuildRefs(projectId: string, enabled: boolean, round: number): BuildRefsRead {
  const api = useApi();
  const [refs, setRefs] = useState<BuildRefs | null>(null);
  const [refreshing, setRefreshing] = useState(false);
  const [refreshFailed, setRefreshFailed] = useState(false);
  useEffect(() => {
    if (!enabled) return;
    let live = true;
    // An older backend has no such read: the button then builds the base, as before.
    api
      .buildRefs({ projectId })
      .fetch({ staleTime: 0 })
      .then(
        (r) => {
          if (live) setRefs(r);
        },
        () => undefined
      );
    return () => {
      live = false;
    };
  }, [api, projectId, enabled, round]);
  const refresh = useCallback(() => {
    setRefreshing(true);
    setRefreshFailed(false);
    api
      .buildRefs({ projectId, fetch: true })
      .fetch({ staleTime: 0 })
      .then(
        (r) => setRefs(r),
        () => setRefreshFailed(true)
      )
      .finally(() => setRefreshing(false));
  }, [api, projectId]);
  return { refs, refreshing, refreshFailed, refresh };
}

/** Two arrows round: "fetch again". */
const RefreshIcon: React.FC = () => (
  <svg viewBox="0 0 16 16" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="1.5" aria-hidden="true" focusable="false">
    <path d="M13.5 8a5.5 5.5 0 0 1-9.6 3.7M2.5 8a5.5 5.5 0 0 1 9.6-3.7" strokeLinecap="round" />
    <path d="M12.5 1.5v3h-3M3.5 14.5v-3h3" strokeLinecap="round" strokeLinejoin="round" />
  </svg>
);

export const BuildRefPicker: React.FC<{
  refs: BuildRefs | null;
  value: string;
  onChange: (value: string) => void;
  disabled?: boolean;
  refreshing?: boolean;
  refreshFailed?: boolean;
  onRefresh?: () => void;
}> = ({ refs, value, onChange, disabled, refreshing, refreshFailed, onRefresh }) => {
  const { t } = useReleases();
  const options = refOptions(refs);
  // "Other ref…" was chosen, or the value is no branch on the list (typed before, or gone since).
  const [otherChosen, setOtherChosen] = useState(false);
  const other = otherChosen || isOtherRef(value, options);
  const invalid = refError(value) !== null;
  const warnings = fetchWarnings(refs);
  const selected = other ? OTHER_REF : value.trim();
  return (
    <span className={styles.row} data-build-ref-picker>
      <NativeSelect
        size="sm"
        className={styles.refSelect}
        value={selected}
        disabled={disabled}
        aria-label={t('build_ref')}
        title={t('build_ref_title')}
        onChange={(e) => {
          if (e.target.value === OTHER_REF) {
            setOtherChosen(true);
            onChange('');
          } else {
            setOtherChosen(false);
            onChange(e.target.value);
          }
        }}
        data-build-ref
      >
        {/* Before the server answers: the base, whatever it is called. */}
        {selected === '' && <NativeSelectOption value="">{refs?.base_branch || t('build_ref_placeholder')}</NativeSelectOption>}
        {options.map((o) => (
          <NativeSelectOption key={o.name} value={o.name} data-build-ref-option={o.name}>
            {refOptionLabel(o, t('build_ref_base'))}
          </NativeSelectOption>
        ))}
        <NativeSelectOption value={OTHER_REF} data-build-ref-other>
          {t('build_ref_other')}
        </NativeSelectOption>
      </NativeSelect>
      {other && (
        <Input
          className={styles.refInput}
          value={value}
          disabled={disabled}
          autoFocus={otherChosen}
          placeholder={t('build_ref_other_placeholder')}
          aria-label={t('build_ref_other')}
          aria-invalid={invalid || undefined}
          title={invalid ? t('build_ref_invalid') : t('build_ref_other_title')}
          onChange={(e) => onChange(e.target.value)}
          data-build-ref-text
        />
      )}
      {onRefresh && (
        <Button
          size="sm"
          variant="ghost"
          icon={<RefreshIcon />}
          loading={refreshing}
          disabled={disabled}
          aria-label={t('build_ref_refresh')}
          title={t('build_ref_refresh_title')}
          onClick={onRefresh}
          data-build-ref-refresh
        />
      )}
      {invalid ? (
        <span className={styles.muted} role="alert" data-build-ref-invalid>
          {t('build_ref_invalid')}
        </span>
      ) : refreshFailed ? (
        <span className={styles.muted} role="status" data-build-ref-refresh-failed>
          {t('build_ref_refresh_failed')}
        </span>
      ) : warnings.length > 0 ? (
        <span className={styles.muted} role="status" title={warnings.join('\n')} data-build-ref-fetch-warning>
          {t('build_ref_fetch_warning')}
        </span>
      ) : refs && !refs.synced ? (
        <span className={styles.muted} data-build-ref-unsynced>
          {t('build_ref_not_synced')}
        </span>
      ) : null}
    </span>
  );
};
