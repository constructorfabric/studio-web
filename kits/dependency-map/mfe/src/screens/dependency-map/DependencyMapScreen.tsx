/**
 * Project › Dependency map, the Dependency map kit's screen (#1220): what
 * the project is, what it is made of and how it is built and deployed, read
 * from the project's own repositories and documents
 * (`GET /studio-dependency-map/v1/map?project_id=`).
 *
 * The summary comes from the first README (and a design document when the
 * README is short), with the overview under it: the project in a few lines.
 * Then the architecture diagram (`ArchitectureDiagram`), or, in the list
 * view, each repository: what runs (services and apps), its libraries, and
 * what builds and deploys them (charts, pipelines, compose files); then what
 * is shared across them: the CI definitions the pipelines include and the
 * infrastructure the parts need. Selecting a node opens its detail -- what
 * building it makes, how it is built and deployed, with its files, the
 * environments, the infrastructure, what it depends on, what depends on it,
 * what deploys it -- and highlights its neighbours. Nothing is written.
 */

import React, { useCallback, useEffect, useMemo, useState } from 'react';
import { apiRegistry, useSharedProperty } from '@gears-frontx/react';
import { Badge, Button, Skeleton } from '@gears-frontx/ui-kit';
import { STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT, refusalText, useHostChrome } from '@constructor-studio/mfe-shared';
import { DependencyMapApiService } from '../../api/DependencyMapApiService';
import type { DependencyMap, MapFile, MapNode } from '../../api/types';
import { fileText, neighbours, placeText, relations, sections, shared, unsynced, type Related } from '../../model/map';
import { useDependencyMapTranslations } from '../../i18n';
import { ArchitectureDiagram } from './ArchitectureDiagram';
import type { Text } from './text';
import styles from './DependencyMapScreen.module.css';

// The gear's own sentence (a 404 names the project), not the transport's status line.
const message = (e: unknown) => refusalText(e) ?? (e instanceof Error ? e.message : String(e));

export const DependencyMapScreen: React.FC = () => {
  const project = useSharedProperty(STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT);
  const projectId = typeof project === 'string' && project ? project : null;
  const { containerRef, dataTheme } = useHostChrome();
  const { t, loading } = useDependencyMapTranslations();
  return (
    <div ref={containerRef} className={styles.screen} data-theme={dataTheme} data-dependency-map>
      {loading ? (
        <Skeleton className={styles.skeleton} />
      ) : !projectId ? (
        <p className={styles.muted}>{t('no_project')}</p>
      ) : (
        // Keyed by the project: another project is another read, from nothing.
        <ProjectMap key={projectId} projectId={projectId} t={t} />
      )}
    </div>
  );
};

DependencyMapScreen.displayName = 'DependencyMapScreen';

type Reading = { state: 'loading' } | { state: 'failed'; error: string } | { state: 'ready'; map: DependencyMap };

const ProjectMap: React.FC<{ projectId: string; t: Text }> = ({ projectId, t }) => {
  const [reading, setReading] = useState<Reading>({ state: 'loading' });
  const [asked, setAsked] = useState(0);
  const [selected, setSelected] = useState<string | null>(null);

  useEffect(() => {
    // Loading is set by whoever asks (the first state, `reload`): not here.
    let live = true;
    apiRegistry
      .getService(DependencyMapApiService)
      .map({ projectId })
      .fetch({ staleTime: 0 })
      .then((map) => live && setReading({ state: 'ready', map }))
      .catch((e: unknown) => live && setReading({ state: 'failed', error: message(e) }));
    return () => {
      live = false;
    };
  }, [projectId, asked]);

  const reload = useCallback(() => {
    setReading({ state: 'loading' });
    setAsked((n) => n + 1);
  }, []);

  return (
    <>
      <header className={styles.header}>
        <h1 className={styles.title}>{t('title')}</h1>
        <Button variant="outline" size="sm" className={styles.headerAction} onClick={reload} disabled={reading.state === 'loading'}>
          {t('reload')}
        </Button>
      </header>
      <p className={styles.about}>{t('about')}</p>
      {reading.state === 'loading' ? (
        <Skeleton className={styles.skeleton} />
      ) : reading.state === 'failed' ? (
        <div className={styles.notice} role="alert">
          <p className={styles.strong}>{t('loading_failed')}</p>
          <p className={styles.muted}>{reading.error}</p>
          <Button variant="outline" size="sm" onClick={reload}>
            {t('retry')}
          </Button>
        </div>
      ) : (
        <MapView map={reading.map} selected={selected} onSelect={setSelected} t={t} />
      )}
    </>
  );
};

const MapView: React.FC<{
  map: DependencyMap;
  selected: string | null;
  onSelect: (id: string | null) => void;
  t: Text;
}> = ({ map, selected, onSelect, t }) => {
  const related = useMemo(() => neighbours(map, selected), [map, selected]);
  const parts = useMemo(() => sections(map), [map]);
  const common = useMemo(() => shared(map), [map]);
  const [view, setView] = useState<'diagram' | 'list'>('diagram');
  const node = selected ? map.nodes.find((n) => n.id === selected) : undefined;
  const notRead = unsynced(map);

  if (map.repositories.length === 0) {
    return (
      <div className={styles.notice}>
        <p className={styles.strong}>{t('empty_title')}</p>
        <p className={styles.muted}>{t('empty_hint')}</p>
      </div>
    );
  }

  return (
    <div className={styles.layout}>
      <div className={styles.main}>
        {map.summary ? (
          <section className={styles.summary} data-summary>
            {map.summary.title && <h2 className={styles.summaryTitle}>{map.summary.title}</h2>}
            <p className={styles.summaryText}>{map.summary.text}</p>
            <p className={styles.muted}>
              {t('summary_from', { file: fileText(map.summary.source) })}
              {map.summary.docs.length > 0 && ` · ${t('docs', { files: map.summary.docs.map(fileText).join(', ') })}`}
            </p>
          </section>
        ) : (
          <p className={styles.muted}>{t('summary_none')}</p>
        )}
        {map.overview.length > 0 && (
          <section className={styles.overview} data-overview aria-label={t('overview')}>
            <h2 className={styles.laneTitle}>{t('overview')}</h2>
            <ul className={styles.list}>
              {map.overview.map((line) => (
                <li key={line}>{line}</li>
              ))}
            </ul>
          </section>
        )}
        {notRead.length > 0 && (
          <p className={styles.warning} data-unsynced>
            {t('unsynced', { repos: notRead.map((r) => r.full_path).join(', ') })}
          </p>
        )}
        <div className={styles.views} role="group" aria-label={t('view_label')}>
          {(['diagram', 'list'] as const).map((v) => (
            <Button
              key={v}
              size="sm"
              variant={view === v ? 'secondary' : 'ghost'}
              aria-pressed={view === v}
              data-view={v}
              onClick={() => setView(v)}
            >
              {t(`view_${v}`)}
            </Button>
          ))}
        </div>
        {view === 'diagram' && <ArchitectureDiagram map={map} selected={selected} onSelect={onSelect} t={t} />}
        {view === 'list' && parts.map((s) => (
          <section key={s.repository.dir} className={styles.repository} data-repository={s.repository.dir}>
            <div className={styles.repositoryHeader}>
              <h2 className={styles.repositoryTitle}>{s.repository.full_path}</h2>
              {s.node?.stack.map((x) => (
                <Badge key={x} variant="secondary">
                  {x}
                </Badge>
              ))}
              {s.repository.truncated && <span className={styles.muted}>{t('truncated')}</span>}
            </div>
            {s.node?.description && <p className={styles.about}>{s.node.description}</p>}
            {s.node && s.node.facts.length > 0 && <p className={styles.muted}>{s.node.facts.join(' · ')}</p>}
            {s.repository.synced && (
              <div className={styles.lanes}>
                <Lane title={t('runs')} nodes={s.runs} selected={selected} related={related} onSelect={onSelect} t={t} />
                <Lane title={t('libraries')} nodes={s.libraries} selected={selected} related={related} onSelect={onSelect} t={t} />
                <Lane title={t('deployers')} nodes={s.deployers} selected={selected} related={related} onSelect={onSelect} t={t} />
              </div>
            )}
          </section>
        ))}
        {view === 'list' && (common.ci.length > 0 || common.infrastructure.length > 0) && (
          <section className={styles.repository} data-shared>
            <div className={styles.repositoryHeader}>
              <h2 className={styles.repositoryTitle}>{t('shared')}</h2>
            </div>
            <p className={styles.muted}>{t('shared_about')}</p>
            <div className={styles.lanes}>
              <Lane title={t('shared_ci')} nodes={common.ci} selected={selected} related={related} onSelect={onSelect} t={t} />
              <Lane
                title={t('infrastructure')}
                nodes={common.infrastructure}
                selected={selected}
                related={related}
                onSelect={onSelect}
                t={t}
              />
            </div>
          </section>
        )}
      </div>
      <aside className={styles.detail} aria-label={t('detail_label')}>
        {node ? (
          <Detail map={map} node={node} onSelect={onSelect} t={t} />
        ) : (
          <p className={styles.muted}>{t('detail_hint')}</p>
        )}
      </aside>
    </div>
  );
};

const Lane: React.FC<{
  title: string;
  nodes: MapNode[];
  selected: string | null;
  related: Set<string>;
  onSelect: (id: string | null) => void;
  t: Text;
}> = ({ title, nodes, selected, related, onSelect, t }) => (
  <div className={styles.lane}>
    <h3 className={styles.laneTitle}>{title}</h3>
    {nodes.length === 0 ? (
      <p className={styles.muted}>{t('none_found')}</p>
    ) : (
      <ul className={styles.nodes}>
        {nodes.map((n) => (
          <li key={n.id}>
            <button
              type="button"
              className={[
                styles.node,
                n.id === selected ? styles.selected : '',
                related.has(n.id) ? styles.related : '',
              ].join(' ')}
              aria-pressed={n.id === selected}
              data-node={n.id}
              onClick={() => onSelect(n.id === selected ? null : n.id)}
            >
              <span className={styles.nodeName}>{n.name}</span>
              <span className={styles.nodeKind}>{t(`kind_${n.kind}`)}</span>
              {n.stack.length > 0 && <span className={styles.nodeStack}>{n.stack.join(' · ')}</span>}
              {n.built_as && <span className={styles.nodeStack}>{n.built_as}</span>}
              {n.environments.length > 0 && (
                <span className={styles.nodeEnvs}>
                  {n.environments.map((e) => (
                    <Badge key={e} variant="outline">
                      {e}
                    </Badge>
                  ))}
                </span>
              )}
            </button>
          </li>
        ))}
      </ul>
    )}
  </div>
);

const Files: React.FC<{ title: string; files: MapFile[] }> = ({ title, files }) =>
  files.length === 0 ? null : (
    <div className={styles.block}>
      <h4 className={styles.blockTitle}>{title}</h4>
      <ul className={styles.list}>
        {files.map((f) => (
          <li key={`${f.repo}/${f.path}/${f.role}`}>
            <code className={styles.code}>{fileText(f)}</code> <span className={styles.muted}>{f.role}</span>
          </li>
        ))}
      </ul>
    </div>
  );

const RelatedList: React.FC<{ title: string; items: Related[]; onSelect: (id: string) => void }> = ({
  title,
  items,
  onSelect,
}) =>
  items.length === 0 ? null : (
    <div className={styles.block}>
      <h4 className={styles.blockTitle}>{title}</h4>
      <ul className={styles.list}>
        {items.map((r) => (
          <li key={`${r.node.id}/${r.via}`}>
            <button type="button" className={styles.link} onClick={() => onSelect(r.node.id)}>
              {r.node.name}
            </button>{' '}
            <span className={styles.muted}>{r.via}</span>
          </li>
        ))}
      </ul>
    </div>
  );

const Detail: React.FC<{ map: DependencyMap; node: MapNode; onSelect: (id: string | null) => void; t: Text }> = ({
  map,
  node,
  onSelect,
  t,
}) => {
  const r = relations(map, node.id);
  return (
    <div className={styles.detailBody} data-detail={node.id}>
      <div className={styles.detailHeader}>
        <h3 className={styles.detailTitle}>{node.name}</h3>
        <Button variant="ghost" size="sm" onClick={() => onSelect(null)}>
          {t('close')}
        </Button>
      </div>
      <p className={styles.muted}>
        {t(`kind_${node.kind}`)} · <code className={styles.code}>{placeText(node)}</code>
      </p>
      {node.stack.length > 0 && (
        <p className={styles.badges}>
          {node.stack.map((x) => (
            <Badge key={x} variant="secondary">
              {x}
            </Badge>
          ))}
        </p>
      )}
      {node.description && <p className={styles.about}>{node.description}</p>}
      {node.how.length > 0 && (
        <div className={styles.block} data-how>
          <h4 className={styles.blockTitle}>{t('how')}</h4>
          <ul className={styles.list}>
            {node.how.map((h) => (
              <li key={h}>{h}</li>
            ))}
          </ul>
        </div>
      )}
      <Files title={t('built_with')} files={node.build} />
      <Files title={t('deployed_with')} files={node.deploy} />
      {node.environments.length > 0 && (
        <div className={styles.block}>
          <h4 className={styles.blockTitle}>{t('environments')}</h4>
          <p className={styles.badges}>
            {node.environments.map((e) => (
              <Badge key={e} variant="outline">
                {e}
              </Badge>
            ))}
          </p>
        </div>
      )}
      {node.infrastructure.length > 0 && (
        <div className={styles.block}>
          <h4 className={styles.blockTitle}>{t('infrastructure')}</h4>
          <p className={styles.badges}>
            {node.infrastructure.map((x) => (
              <Badge key={x} variant="outline">
                {x}
              </Badge>
            ))}
          </p>
        </div>
      )}
      <RelatedList title={t('depends_on')} items={r.dependsOn} onSelect={onSelect} />
      <RelatedList title={t('used_by')} items={r.usedBy} onSelect={onSelect} />
      <RelatedList title={t('deployed_by')} items={r.deployedBy} onSelect={onSelect} />
      <RelatedList title={t('deploys')} items={r.deploys} onSelect={onSelect} />
      <RelatedList title={t('calls')} items={r.calls} onSelect={onSelect} />
      <RelatedList title={t('called_by')} items={r.calledBy} onSelect={onSelect} />
      <RelatedList title={t('uses')} items={r.uses} onSelect={onSelect} />
      <RelatedList title={t('needed_by')} items={r.neededBy} onSelect={onSelect} />
      <RelatedList title={t('includes')} items={r.includes} onSelect={onSelect} />
      <RelatedList title={t('included_by')} items={r.includedBy} onSelect={onSelect} />
      {node.facts.length > 0 && (
        <div className={styles.block}>
          <h4 className={styles.blockTitle}>{t('facts')}</h4>
          <ul className={styles.list}>
            {node.facts.map((f) => (
              <li key={f}>{f}</li>
            ))}
          </ul>
        </div>
      )}
      {node.external_count > 0 && (
        <div className={styles.block}>
          <h4 className={styles.blockTitle}>{t('external', { count: node.external_count })}</h4>
          <p className={styles.muted}>{node.external.join(', ')}</p>
        </div>
      )}
    </div>
  );
};
