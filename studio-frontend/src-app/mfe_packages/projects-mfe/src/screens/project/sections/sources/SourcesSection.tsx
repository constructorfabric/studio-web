/**
 * Project › Sources: the project's sources, as its config lists them. The
 * frame keeps them and lets them be connected (the header's Connect source);
 * what is known of each and syncing it is a kit's, so the section draws two
 * anchors and names no kit: above the list, what a kit adds to the sources
 * (`project.sources.content`, such as its documents' upload), and the list
 * itself (`project.sources.list`). Where no kit fills the list, the frame
 * draws the config's sources plainly.
 */

import React from 'react';
import { Plug } from 'lucide-react';
import { apiRegistry, useMfeBridge, useQueryCache } from '@gears-frontx/react';
import {
  Button,
  Empty,
  EmptyActions,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
} from '@gears-frontx/ui-kit';
import {
  AccountsApiService,
  KitContentSlot,
  projectConfigQuery,
  useEverLoaded,
  useOrganization,
  useProjectConfig,
} from '@constructor-studio/mfe-shared';
import { useProjectText, useSourcesSectionTranslations, useSourcesText } from '../../../../i18n';
import { openSourcesConnect } from '../../../../actions/sourcesConnectActions';
import { ReadFailed, SectionSkeleton } from '../../../../components/SectionStates';
import { PlaceholderSection } from '../PlaceholderSection';
import styles from './SourcesSection.module.css';
import empty from '../../../../components/EmptyState.module.css';

/** The config's sources, each its path and branch: what the frame knows of them without a kit. */
export const SourcesPlainList: React.FC<{ projectId: string }> = ({ projectId }) => {
  const t = useSourcesText();
  const bridge = useMfeBridge();
  const cache = useQueryCache();
  const config = useProjectConfig(projectId);
  const retry = () => void cache.invalidate(projectConfigQuery(apiRegistry.getService(AccountsApiService), projectId));

  if (config.loading) return <SectionSkeleton />;
  if (config.failed) return <ReadFailed message={t('read_failed')} retryLabel={t('retry')} onRetry={retry} />;
  const sources = config.config?.sources ?? [];
  if (sources.length === 0) {
    return (
      <Empty className={styles.empty}>
        <EmptyHeader>
          <EmptyMedia variant="icon" className={empty.media}>
            <Plug strokeWidth={1.5} />
          </EmptyMedia>
          <EmptyTitle className={empty.title}>{t('empty_title')}</EmptyTitle>
        </EmptyHeader>
        <EmptyActions>
          <Button size="sm" icon={<Plug />} onClick={() => openSourcesConnect(bridge)}>
            {t('connect_source')}
          </Button>
        </EmptyActions>
      </Empty>
    );
  }
  return (
    <ul className={styles.plainList} data-sources-plain>
      {sources.map((source) => (
        <li key={`${source.connection_id}/${source.full_path}`} className={styles.plainRow} data-source={source.full_path}>
          <span className={styles.plainPath}>{source.full_path}</span>
          {source.branch && <span className={styles.muted}>{source.branch}</span>}
        </li>
      ))}
    </ul>
  );
};

SourcesPlainList.displayName = 'SourcesPlainList';

export const SourcesSection: React.FC<{ projectId: string }> = ({ projectId }) => {
  const { isLoaded, error } = useSourcesSectionTranslations();
  const everLoaded = useEverLoaded(isLoaded);
  const { org, loading: orgLoading } = useOrganization();
  const t = useSourcesText();
  const projectText = useProjectText();

  if ((!everLoaded && !error) || orgLoading) return <SectionSkeleton />;
  if (!org) return <PlaceholderSection title={projectText('section_sources')} note={t('no_org')} />;
  return (
    <div className={styles.section}>
      {/* What a kit adds to the project's sources above the list, such as its documents' upload. */}
      <div className={styles.upload}>
        <KitContentSlot name="project.sources.content" />
      </div>
      <KitContentSlot name="project.sources.list" empty={<SourcesPlainList projectId={projectId} />} />
    </div>
  );
};

SourcesSection.displayName = 'SourcesSection';
