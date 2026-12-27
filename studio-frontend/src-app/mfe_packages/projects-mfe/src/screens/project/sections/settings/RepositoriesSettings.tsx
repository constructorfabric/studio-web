/**
 * Settings › Repositories: the repositories the project is made of, and the
 * frame's ways to open Sources and to add one (Connect source). What is known
 * of each and syncing it is a kit's: the card draws an anchor for its list
 * (`project.settings.repositories`) and names no kit. Where no kit fills it,
 * and in an archived project, which is read only, the card lists the
 * config's sources plainly. An agent reads and sets the same list with
 * `project_sources` and `project_sources_set`.
 */

import React from 'react';
import { Plug } from 'lucide-react';
import { useMfeBridge } from '@gears-frontx/react';
import { Button, Card, CardContent } from '@gears-frontx/ui-kit';
import { KitContentSlot, openScreen, useEverLoaded, useProjectConfig } from '@constructor-studio/mfe-shared';
import { useSettingsSectionTranslations, useSourcesSectionTranslations, useSourcesText } from '../../../../i18n';
import { openSourcesConnect } from '../../../../actions/sourcesConnectActions';
import { SectionSkeleton } from '../../../../components/SectionStates';
import { SOURCES_ROUTE } from '../overview/OverviewSidebar';
import styles from './SettingsSection.module.css';

/** The config's sources, each its path and branch. */
const PlainRepositoryList: React.FC<{ projectId: string }> = ({ projectId }) => {
  const { t } = useSettingsSectionTranslations();
  const config = useProjectConfig(projectId);
  if (config.loading) return <SectionSkeleton />;
  const sources = config.config?.sources ?? [];
  if (sources.length === 0) return <p className={styles.note}>{t('repositories_none')}</p>;
  return (
    <ul className={styles.list} data-settings-repositories>
      {sources.map((source) => (
        <li key={`${source.connection_id}/${source.full_path}`} className={styles.row} data-settings-repository={source.full_path}>
          <span className={styles.rowMain}>
            <span className={styles.rowName}>{source.full_path}</span>
            {source.branch && <span className={styles.note}>{t('repositories_branch', { branch: source.branch })}</span>}
          </span>
        </li>
      ))}
    </ul>
  );
};

PlainRepositoryList.displayName = 'PlainRepositoryList';

export const RepositoriesSettings: React.FC<{ projectId: string; readOnly?: boolean }> = ({ projectId, readOnly = false }) => {
  const { t } = useSettingsSectionTranslations();
  const { isLoaded } = useSourcesSectionTranslations();
  const everLoaded = useEverLoaded(isLoaded);
  const sourcesText = useSourcesText();
  const bridge = useMfeBridge();

  return (
    <Card data-settings-repositories-card>
      <CardContent className={styles.card}>
        <div className={styles.dangerRow}>
          <h3 className={styles.title}>{t('repositories_title')}</h3>
          <div className={styles.actions}>
            <Button size="sm" variant="ghost" onClick={() => openScreen(bridge, SOURCES_ROUTE)} data-settings-open-sources>
              {t('repositories_open_sources')}
            </Button>
            {!readOnly && everLoaded && (
              <Button size="sm" icon={<Plug />} onClick={() => openSourcesConnect(bridge)}>
                {sourcesText('connect_source')}
              </Button>
            )}
          </div>
        </div>
        {readOnly ? (
          <PlainRepositoryList projectId={projectId} />
        ) : (
          <KitContentSlot name="project.settings.repositories" empty={<PlainRepositoryList projectId={projectId} />} />
        )}
      </CardContent>
    </Card>
  );
};

RepositoriesSettings.displayName = 'RepositoriesSettings';
