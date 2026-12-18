/**
 * Settings › CI and build: which CI the organization builds on (ADR-0090,
 * `organization_ci`; the organization decides, so read only here) and where
 * this project's builds run (ADR-0089 `build_on`, `build_setup`): the
 * organization's default, or the project's own choice, which it may change
 * (`build_setup_configure`). An environment is chosen on the Build tab,
 * where the environments are; the plan derived from the repositories is
 * counted here and shown there.
 */

import React, { useState } from 'react';
import { apiRegistry, useApiQuery, useMfeBridge, useQueryCache } from '@gears-frontx/react';
import { Button, Card, CardContent, NativeSelect, NativeSelectOption } from '@gears-frontx/ui-kit';
import { kitAbsent, openScreen, refusalText, useOrganization } from '@constructor-studio/mfe-shared';
import { KitAbsentState } from '@constructor-studio/mfe-shared/page';
import { ProjectSettingsApiService } from '../../../../api/ProjectSettingsApiService';
import { useSettingsSectionTranslations } from '../../../../i18n';
import { SectionSkeleton } from '../../../../components/SectionStates';
import { buildOnChoice, buildOnInForce, withBuildOn, type BuildOnChoice } from '../../../../model/buildOn';
import styles from './SettingsSection.module.css';

/** The Build tab (releases-mfe `mfe.json`), where the build plan and an environment are chosen. */
export const BUILD_ROUTE = '/releases';

const KNOWN_CI = ['studio', 'gitea-actions'];
const KNOWN_BUILD_ON = ['environment', 'ci'];

/** The kit whose gear keeps a project's build configuration. */
const DELIVERY_KIT = 'delivery';

export const CiSettings: React.FC<{ projectId: string; readOnly?: boolean }> = ({ projectId, readOnly = false }) => {
  const { t } = useSettingsSectionTranslations();
  const bridge = useMfeBridge();
  const cache = useQueryCache();
  const api = apiRegistry.getService(ProjectSettingsApiService);
  const { org } = useOrganization();
  const ci = useApiQuery(api.organizationCi({ organizationId: org?.id ?? '' }), { enabled: !!org });
  const setup = useApiQuery(api.buildSetup({ projectId }));
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  // A value a newer server names is shown as it is spelled.
  const ciName = (value: string) => (KNOWN_CI.includes(value) ? t(`ci_${value}`) : value);
  const buildOnName = (value: string | null) =>
    value === null ? t('build_on_unknown') : KNOWN_BUILD_ON.includes(value) ? t(`build_on_${value}`) : value;

  const orgFacts = () => {
    if (ci.isLoading) return <SectionSkeleton />;
    if (ci.isError || !ci.data) return <p className={styles.note}>{t('ci_read_failed')}</p>;
    const read = ci.data;
    return (
      <>
        <dl className={styles.facts}>
          <dt>{t('ci_organization')}</dt>
          <dd data-settings-ci={read.effective_ci}>{ciName(read.effective_ci)}</dd>
        </dl>
        {read.ci !== read.effective_ci && (
          <p className={styles.note} data-settings-ci-not-in-force>
            {t('ci_not_in_force', { chosen: ciName(read.ci), effective: ciName(read.effective_ci) })}
          </p>
        )}
        <p className={styles.note}>{t('ci_decided_by_org')}</p>
      </>
    );
  };

  const projectBuild = () => {
    if (setup.isLoading) return <SectionSkeleton />;
    if (setup.isError || !setup.data) {
      const absent = kitAbsent(setup.error, { kit: DELIVERY_KIT });
      return absent ? (
        <KitAbsentState absence={absent} compact />
      ) : (
        <p className={styles.note}>{t('build_read_failed')}</p>
      );
    }
    const read = setup.data;
    const choice = buildOnChoice(read.configuration);
    const fallback = read.build_on_default ?? ci.data?.build_on;
    const inForce = buildOnInForce(read.configuration, fallback);
    const choose = async (next: BuildOnChoice) => {
      if (next === 'environment' || next === choice) return;
      setSaving(true);
      setError(null);
      try {
        await api.configureBuild(projectId).fetch(withBuildOn(read.configuration, next));
        void cache.invalidate(api.buildSetup({ projectId }));
      } catch (failure) {
        setError(refusalText(failure) ?? String(failure));
      } finally {
        setSaving(false);
      }
    };
    return (
      <>
        <dl className={styles.facts}>
          <dt>{t('build_on_in_force')}</dt>
          <dd data-settings-build-on={inForce ?? ''}>{buildOnName(inForce)}</dd>
          <dt>{t('build_parts')}</dt>
          <dd data-settings-build-parts>{t.count('build_parts_count', read.parts.length)}</dd>
        </dl>
        <label className={styles.field}>
          {t('build_on_choice')}
          <NativeSelect
            value={choice}
            disabled={readOnly || saving}
            onChange={(event) => void choose(event.target.value as BuildOnChoice)}
            data-settings-build-on-choice
          >
            <NativeSelectOption value="default">
              {t('build_on_choice_default', { place: buildOnName(fallback ?? null) })}
            </NativeSelectOption>
            <NativeSelectOption value="ci">{t('build_on_ci')}</NativeSelectOption>
            {choice === 'environment' && (
              <NativeSelectOption value="environment">{t('build_on_environment')}</NativeSelectOption>
            )}
          </NativeSelect>
          <span className={styles.note}>{t('build_on_choice_hint')}</span>
        </label>
        {error && (
          <p role="alert" className={styles.failure}>
            {t('build_save_failed', { reason: error })}
          </p>
        )}
      </>
    );
  };

  return (
    <Card data-settings-ci-card>
      <CardContent className={styles.card}>
        <div className={styles.dangerRow}>
          <h3 className={styles.title}>{t('ci_title')}</h3>
          <Button size="sm" variant="ghost" onClick={() => openScreen(bridge, BUILD_ROUTE)} data-settings-open-build>
            {t('build_open')}
          </Button>
        </div>
        {org ? orgFacts() : <p className={styles.note}>{t('ci_no_org')}</p>}
        {projectBuild()}
      </CardContent>
    </Card>
  );
};

CiSettings.displayName = 'CiSettings';
