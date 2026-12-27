/**
 * Settings › CI and build: which CI the organization builds on (ADR-0090,
 * `organization_ci`; the organization decides, so read only here). Below it
 * is an anchor (`project.settings.build`) that the kit keeping a project's
 * build configuration fills: where this project's builds run (ADR-0089
 * `build_on`, `build_setup`), its build plan and the way to it. The screen
 * names no kit; without one the card shows the organization's CI alone.
 *
 * The anchor's revision moves when the project is archived or restored, so
 * the contribution reads again whether it may still change anything.
 */

import React from 'react';
import { apiRegistry, useApiQuery } from '@gears-frontx/react';
import { Card, CardContent } from '@gears-frontx/ui-kit';
import { KitContentSlot, useOrganization } from '@constructor-studio/mfe-shared';
import { ProjectSettingsApiService } from '../../../../api/ProjectSettingsApiService';
import { useSettingsSectionTranslations } from '../../../../i18n';
import { SectionSkeleton } from '../../../../components/SectionStates';
import styles from './SettingsSection.module.css';

const KNOWN_CI = ['studio', 'gitea-actions'];

export const CiSettings: React.FC<{ readOnly?: boolean }> = ({ readOnly = false }) => {
  const { t } = useSettingsSectionTranslations();
  const api = apiRegistry.getService(ProjectSettingsApiService);
  const { org } = useOrganization();
  const ci = useApiQuery(api.organizationCi({ organizationId: org?.id ?? '' }), { enabled: !!org });

  // A value a newer server names is shown as it is spelled.
  const ciName = (value: string) => (KNOWN_CI.includes(value) ? t(`ci_${value}`) : value);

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

  return (
    <Card data-settings-ci-card>
      <CardContent className={styles.card}>
        <h3 className={styles.title}>{t('ci_title')}</h3>
        {org ? orgFacts() : <p className={styles.note}>{t('ci_no_org')}</p>}
        <KitContentSlot name="project.settings.build" revision={readOnly ? 1 : 0} />
      </CardContent>
    </Card>
  );
};

CiSettings.displayName = 'CiSettings';
