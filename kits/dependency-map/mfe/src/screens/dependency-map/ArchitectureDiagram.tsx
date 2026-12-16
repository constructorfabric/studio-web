/**
 * The dependency map as an architecture diagram (the screen's first view):
 * a lane per repository with what runs, its utilities and libraries (one box
 * each until opened) and what builds and deploys them (compose files in one
 * box); a lane for the shared CI definitions and one for the infrastructure.
 * Boxes are shaped and coloured by kind, links drawn square through the
 * gutters by kind (calls, depends on, deployed by, uses, includes; a call
 * guessed from a name is dashed), with a legend. The whole drawing fits the
 * width at first; drag to pan, Ctrl+wheel or the buttons to zoom, Fit to
 * start again; filters leave out libraries, deployers, the shared lanes or
 * kinds of link so a large map stays readable. Selecting a box opens the
 * part's detail beside and draws every link it has.
 */

import React, { useEffect, useId, useMemo, useRef, useState } from 'react';
import { Button } from '@gears-frontx/ui-kit';
import type { DependencyMap, EdgeKind } from '../../api/types';
import {
  DIAGRAM_EDGE_KINDS,
  DIAGRAM_NODE_KINDS,
  around,
  boxOf,
  defaultFilters,
  diagram,
  ellipsize,
  type DiagramFilters,
  type DiagramLane,
  type DiagramNode,
  type DiagramNodeKind,
  type LibrariesMode,
} from '../../model/graph';
import type { Text } from './text';
import styles from './ArchitectureDiagram.module.css';

const MIN_ZOOM = 0.25;
const MAX_ZOOM = 4;
const clamp = (k: number) => Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, k));

const KIND_CLASS: Record<DiagramNodeKind, string | undefined> = {
  service: styles.kindService,
  app: styles.kindApp,
  utilities: styles.kindUtilities,
  library: styles.kindLibrary,
  libraries: styles.kindLibraries,
  chart: styles.kindChart,
  pipeline: styles.kindPipeline,
  compose: styles.kindCompose,
  composes: styles.kindComposes,
  'ci-definition': styles.kindCi,
  checks: styles.kindChecks,
  infrastructure: styles.kindInfrastructure,
};

const EDGE_CLASS: Record<EdgeKind, string | undefined> = {
  contains: undefined,
  calls: styles.edgeCalls,
  'depends-on': styles.edgeDependsOn,
  'deployed-by': styles.edgeDeployedBy,
  uses: styles.edgeUses,
  includes: styles.edgeIncludes,
};

/** A box's outline, by kind. */
export const Shape: React.FC<{ kind: DiagramNodeKind; w: number; h: number }> = ({ kind, w, h }) => {
  switch (kind) {
    case 'app':
      return <rect width={w} height={h} rx={h / 2} />;
    case 'library':
      return <rect width={w} height={h} rx={2} />;
    case 'libraries':
    case 'utilities':
    case 'composes': {
      const rx = kind === 'utilities' ? h / 2 : 4;
      return (
        <>
          <rect className={styles.behind} x={4} y={-4} width={w} height={h} rx={rx} />
          <rect width={w} height={h} rx={rx} />
        </>
      );
    }
    case 'chart': {
      const c = Math.min(12, w / 6);
      return <polygon points={`${c},0 ${w - c},0 ${w},${h / 2} ${w - c},${h} ${c},${h} 0,${h / 2}`} />;
    }
    case 'pipeline':
    case 'ci-definition': {
      const c = Math.min(10, w / 6);
      return <polygon points={`${c},0 ${w},0 ${w - c},${h} 0,${h}`} />;
    }
    case 'checks': {
      const c = Math.min(10, w / 6);
      return (
        <>
          <polygon className={styles.behind} points={`${c + 4},-4 ${w + 4},-4 ${w - c + 4},${h - 4} 4,${h - 4}`} />
          <polygon points={`${c},0 ${w},0 ${w - c},${h} 0,${h}`} />
        </>
      );
    }
    case 'compose':
      return (
        <>
          <rect width={w} height={h} rx={4} />
          <rect className={styles.inner} x={3} y={3} width={w - 6} height={h - 6} rx={2} />
        </>
      );
    case 'infrastructure': {
      const e = Math.min(4, h / 6);
      return (
        <>
          <path d={`M0 ${e} A ${w / 2} ${e} 0 0 1 ${w} ${e} V ${h - e} A ${w / 2} ${e} 0 0 1 0 ${h - e} Z`} />
          <path className={styles.inner} d={`M0 ${e} A ${w / 2} ${e} 0 0 0 ${w} ${e}`} />
        </>
      );
    }
    default:
      return <rect width={w} height={h} rx={6} />;
  }
};

const laneTitle = (lane: DiagramLane, t: Text) =>
  lane.kind === 'ci'
    ? t('shared_ci')
    : lane.kind === 'infrastructure'
      ? t('infrastructure')
      : lane.synced
        ? (lane.title ?? '')
        : `${lane.title ?? ''} · ${t('not_synced_short')}`;

const isGroup = (n: DiagramNode) =>
  n.kind === 'libraries' || n.kind === 'utilities' || n.kind === 'composes' || n.kind === 'checks';
const nodeLabel = (n: DiagramNode, t: Text) => (isGroup(n) ? t(`${n.kind}_count`, { count: n.label }) : n.label);
const nodeSub = (n: DiagramNode, t: Text) =>
  isGroup(n)
    ? t('group_open')
    : n.kind === 'infrastructure'
      ? t('used_by', { count: String(n.usedBy) })
      : (n.sub ?? t(`kind_${n.kind}`));
const nodeTitle = (n: DiagramNode, t: Text) => {
  const title = isGroup(n) ? `${nodeLabel(n, t)}: ${n.title}` : n.title;
  return n.uses.length > 0 ? `${title}\n${t('uses_infra', { names: n.uses.join(', ') })}` : title;
};

/** A small cylinder with how many pieces of infrastructure a box uses, at its top right. */
const UsesBadge: React.FC<{ n: DiagramNode; t: Text }> = ({ n, t }) => {
  if (n.uses.length === 0 || n.kind === 'infrastructure') return null;
  const w = 30;
  const x = n.w - w - 6;
  return (
    <g className={styles.badge} transform={`translate(${x} ${n.h - 15})`} data-uses-badge={n.uses.length}>
      <title>{t('uses_infra', { names: n.uses.join(', ') })}</title>
      <rect width={w} height={11} rx={5.5} />
      <path className={styles.badgeIcon} d="M5 3.5 a3 1.2 0 0 1 6 0 v4 a3 1.2 0 0 1 -6 0 z" />
      <text x={14} y={8.5}>
        {n.uses.length}
      </text>
    </g>
  );
};

export const ArchitectureDiagram: React.FC<{
  map: DependencyMap;
  selected: string | null;
  onSelect: (id: string | null) => void;
  t: Text;
}> = ({ map, selected, onSelect, t }) => {
  const [filters, setFilters] = useState<DiagramFilters>(() => defaultFilters(map));
  const d = useMemo(() => diagram(map, filters, selected), [map, filters, selected]);
  const [view, setView] = useState({ x: 0, y: 0, k: 1 });
  const svgRef = useRef<SVGSVGElement>(null);
  const drag = useRef<{ px: number; py: number; x: number; y: number } | null>(null);
  const marker = useId().replace(/:/g, '');
  const box = boxOf(d, selected);
  const bright = useMemo(() => around(d, box), [d, box]);
  const links = map.edges.filter((e) => e.kind !== 'contains').length;

  // The drawing is as tall as its lanes: when they change, show the whole of it again.
  // Adjusted while rendering, as React advises for state derived from props.
  const size = `${d.width}x${d.height}`;
  const [drawnSize, setDrawnSize] = useState(size);
  if (drawnSize !== size) {
    setDrawnSize(size);
    setView({ x: 0, y: 0, k: 1 });
  }

  // Diagram units per screen pixel: the drawing is scaled to the viewport's width.
  const unit = () => {
    const w = svgRef.current?.clientWidth ?? 0;
    return w > 0 ? d.width / w : 1;
  };
  const zoomBy = (factor: number, cx = d.width / 2, cy = 0) =>
    setView((v) => {
      const k = clamp(v.k * factor);
      const r = k / v.k;
      return { k, x: cx - (cx - v.x) * r, y: cy - (cy - v.y) * r };
    });

  // Ctrl or Cmd and the wheel zoom at the pointer (not passive, to keep the page still); the
  // wheel alone scrolls the page, the drawing being as tall as it needs.
  useEffect(() => {
    const svg = svgRef.current;
    if (!svg) return undefined;
    const onWheel = (event: WheelEvent) => {
      if (!event.ctrlKey && !event.metaKey) return;
      event.preventDefault();
      const u = unit();
      const rect = svg.getBoundingClientRect();
      zoomBy(event.deltaY < 0 ? 1.15 : 1 / 1.15, (event.clientX - rect.left) * u, (event.clientY - rect.top) * u);
    };
    svg.addEventListener('wheel', onWheel, { passive: false });
    return () => svg.removeEventListener('wheel', onWheel);
  });

  const onPointerDown = (event: React.PointerEvent<SVGSVGElement>) => {
    if ((event.target as Element).closest('[data-diagram-node]')) return;
    drag.current = { px: event.clientX, py: event.clientY, x: view.x, y: view.y };
    event.currentTarget.setPointerCapture?.(event.pointerId);
  };
  const onPointerMove = (event: React.PointerEvent<SVGSVGElement>) => {
    const start = drag.current;
    if (!start) return;
    const u = unit();
    setView((v) => ({ ...v, x: start.x + (event.clientX - start.px) * u, y: start.y + (event.clientY - start.py) * u }));
  };
  const onPointerUp = () => {
    drag.current = null;
  };

  const choose = (n: DiagramNode) => {
    if (n.kind === 'libraries') {
      setFilters((f) => ({ ...f, libraries: 'shown' }));
      return;
    }
    if (n.kind === 'utilities') {
      setFilters((f) => ({ ...f, collapseUtilities: false }));
      return;
    }
    if (n.kind === 'composes') {
      setFilters((f) => ({ ...f, collapseComposes: false }));
      return;
    }
    if (n.kind === 'checks') {
      setFilters((f) => ({ ...f, collapseChecks: false }));
      return;
    }
    onSelect(n.id === selected ? null : n.id);
  };
  const onKey = (event: React.KeyboardEvent, n: DiagramNode) => {
    if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault();
      choose(n);
    }
  };
  const setLibraries = (libraries: LibrariesMode) => setFilters((f) => ({ ...f, libraries }));
  const toggle = (key: 'deployers' | 'ci' | 'infrastructure' | 'collapseUtilities' | 'collapseComposes' | 'collapseChecks') =>
    setFilters((f) => ({ ...f, [key]: !f[key] }));
  const toggleEdge = (kind: EdgeKind) => setFilters((f) => ({ ...f, edges: { ...f.edges, [kind]: !f.edges[kind] } }));

  return (
    <div className={styles.wrap} data-architecture>
      <div className={styles.toolbar}>
        <div className={styles.group} role="group" aria-label={t('libraries_label')}>
          <span className={styles.groupLabel}>{t('libraries_label')}</span>
          {(['collapsed', 'shown', 'hidden'] as const).map((m) => (
            <Button
              key={m}
              size="sm"
              variant={filters.libraries === m ? 'secondary' : 'ghost'}
              aria-pressed={filters.libraries === m}
              onClick={() => setLibraries(m)}
            >
              {t(`libraries_${m}`)}
            </Button>
          ))}
        </div>
        <div className={styles.group} role="group" aria-label={t('parts_label')}>
          {(['deployers', 'ci', 'infrastructure'] as const).map((key) => (
            <label key={key} className={styles.check}>
              <input type="checkbox" checked={filters[key]} onChange={() => toggle(key)} data-filter={key} />
              {t(`show_${key}`)}
            </label>
          ))}
          {(
            [
              ['collapseUtilities', 'collapse_utilities'],
              ['collapseComposes', 'collapse_composes'],
              ['collapseChecks', 'collapse_checks'],
            ] as const
          ).map(([key, label]) => (
            <label key={key} className={styles.check}>
              <input type="checkbox" checked={filters[key]} onChange={() => toggle(key)} data-filter={key} />
              {t(label)}
            </label>
          ))}
        </div>
        <div className={styles.group} role="group" aria-label={t('links_label')}>
          <span className={styles.groupLabel}>{t('links_label')}</span>
          {DIAGRAM_EDGE_KINDS.map((kind) => (
            <label key={kind} className={styles.check}>
              <input type="checkbox" checked={filters.edges[kind]} onChange={() => toggleEdge(kind)} data-filter-edge={kind} />
              {t(`edge_${kind}`)}
            </label>
          ))}
        </div>
        <div className={styles.group} role="group" aria-label={t('zoom_label')}>
          <Button size="sm" variant="outline" onClick={() => zoomBy(1 / 1.25)} aria-label={t('zoom_out')}>
            −
          </Button>
          <Button size="sm" variant="outline" onClick={() => zoomBy(1.25)} aria-label={t('zoom_in')}>
            +
          </Button>
          <Button size="sm" variant="outline" onClick={() => setView({ x: 0, y: 0, k: 1 })}>
            {t('fit')}
          </Button>
        </div>
      </div>
      {d.large && (
        <p className={styles.note} data-large>
          {t('diagram_large', { links, hidden: d.hiddenEdges })}
        </p>
      )}
      {d.nodes.length === 0 ? (
        <p className={styles.note} data-diagram-empty>
          {t('diagram_empty')}
        </p>
      ) : (
        <div className={styles.viewport}>
          <svg
            ref={svgRef}
            className={styles.svg}
            viewBox={`0 0 ${d.width} ${d.height}`}
            width={d.width}
            height={d.height}
            role="group"
            aria-label={t('diagram_label')}
            onPointerDown={onPointerDown}
            onPointerMove={onPointerMove}
            onPointerUp={onPointerUp}
            onPointerLeave={onPointerUp}
          >
            <defs>
              {DIAGRAM_EDGE_KINDS.map((kind) => (
                <marker
                  key={kind}
                  id={`${marker}-${kind}`}
                  viewBox="0 0 10 10"
                  refX={9}
                  refY={5}
                  markerWidth={7}
                  markerHeight={7}
                  orient="auto-start-reverse"
                >
                  <path d="M0 0 L10 5 L0 10 z" className={`${styles.arrow} ${EDGE_CLASS[kind] ?? ''}`} />
                </marker>
              ))}
            </defs>
            <g transform={`translate(${view.x} ${view.y}) scale(${view.k})`}>
              {d.lanes.map((lane) => (
                <g key={lane.id} data-lane={lane.id}>
                  <rect className={styles.lane} x={4} y={lane.y} width={d.width - 8} height={lane.h} rx={8} />
                  <text className={styles.laneTitle} x={16} y={lane.y + 20}>
                    {laneTitle(lane, t)}
                  </text>
                </g>
              ))}
              {d.edges.map((e) => (
                <path
                  key={e.id}
                  d={e.path}
                  data-diagram-edge={e.id}
                  className={[
                    styles.edge,
                    EDGE_CLASS[e.kind] ?? '',
                    e.inferred ? styles.inferred : '',
                    box && !bright.edges.has(e.id) ? styles.dim : '',
                    box && bright.edges.has(e.id) ? styles.bright : '',
                  ].join(' ')}
                  strokeWidth={Math.min(1 + Math.log2(e.count), 4)}
                  markerEnd={`url(#${marker}-${e.kind})`}
                >
                  <title>{`${t(`edge_${e.kind}`)}${e.inferred ? ` (${t('edge_inferred')})` : ''}: ${e.vias.join('; ')}`}</title>
                </path>
              ))}
              {d.nodes.map((n) => (
                <g
                  key={n.id}
                  className={[
                    styles.node,
                    KIND_CLASS[n.kind] ?? '',
                    box && !bright.nodes.has(n.id) ? styles.dim : '',
                  ].join(' ')}
                  transform={`translate(${n.x} ${n.y})`}
                  role="button"
                  tabIndex={0}
                  aria-pressed={n.id === box}
                  aria-label={`${nodeLabel(n, t)}, ${t(`kind_${n.kind}`)}`}
                  data-diagram-node={n.id}
                  onClick={() => choose(n)}
                  onKeyDown={(event) => onKey(event, n)}
                >
                  <title>{nodeTitle(n, t)}</title>
                  <Shape kind={n.kind} w={n.w} h={n.h} />
                  <text className={styles.nodeLabel} x={16} y={n.h / 2 - 5}>
                    {ellipsize(nodeLabel(n, t), 25)}
                  </text>
                  <text className={styles.nodeSub} x={16} y={n.h / 2 + 11}>
                    {ellipsize(nodeSub(n, t), n.uses.length > 0 ? 25 : 31)}
                  </text>
                  <UsesBadge n={n} t={t} />
                </g>
              ))}
            </g>
          </svg>
        </div>
      )}
      <p className={styles.note}>{t('diagram_hint')}</p>
      <Legend t={t} />
    </div>
  );
};

ArchitectureDiagram.displayName = 'ArchitectureDiagram';

const Legend: React.FC<{ t: Text }> = ({ t }) => (
  <div className={styles.legend} aria-label={t('legend')} data-legend>
    <div className={styles.legendRow}>
      <span className={styles.groupLabel}>{t('legend_parts')}</span>
      {DIAGRAM_NODE_KINDS.map((kind) => (
        <span key={kind} className={styles.legendItem}>
          <svg width={40} height={22} viewBox="-2 -6 44 30" aria-hidden="true">
            <g className={`${styles.node} ${KIND_CLASS[kind] ?? ''}`}>
              <Shape kind={kind} w={38} h={20} />
            </g>
          </svg>
          {t(`kind_${kind}`)}
        </span>
      ))}
    </div>
    <div className={styles.legendRow}>
      <span className={styles.groupLabel}>{t('legend_links')}</span>
      {DIAGRAM_EDGE_KINDS.map((kind) => (
        <span key={kind} className={styles.legendItem}>
          <svg width={40} height={12} aria-hidden="true">
            <line x1={2} y1={6} x2={38} y2={6} className={`${styles.edge} ${EDGE_CLASS[kind] ?? ''}`} />
          </svg>
          {t(`edge_${kind}`)}
        </span>
      ))}
      <span className={styles.legendItem}>
        <svg width={40} height={12} aria-hidden="true">
          <line x1={2} y1={6} x2={38} y2={6} className={`${styles.edge} ${styles.edgeCalls} ${styles.inferred}`} />
        </svg>
        {t('edge_inferred')}
      </span>
    </div>
  </div>
);
