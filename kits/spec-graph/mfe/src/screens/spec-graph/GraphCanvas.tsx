/**
 * A picture of part of the spec graph, or all of it, drawn by sigma.js (WebGL):
 * nodes keep their size on screen at every zoom, labels are laid out on a grid
 * so they never pile up and more appear as one zooms in, and only the centre and
 * the best-linked nodes are labelled until then. Hovering a node shows what it is
 * at once and lights up its neighbours (model/picture focusOf); a chosen node lights
 * up the same way while nothing is hovered. Dragging pans, and a click (a press that
 * did not drag) opens the node. Depth is laid out by ForceAtlas2 around the centre;
 * the whole graph as islands, one per Louvain community (model/picture).
 * For the keyboard, the drawn nodes are also a list: focusing one lights it as a hover does,
 * Enter opens it as a click does.
 */

import React, { useEffect, useMemo, useRef, useState } from 'react';
import type Sigma from 'sigma';
import { Button } from '@gears-frontx/ui-kit';
import type { Picture } from '../../api/types';
import {
  apart,
  clusters as findClusters,
  colourBy,
  focusLabel,
  focusOf,
  labelPlace,
  layoutAround,
  layoutWhole,
  leaders,
  toGraph,
  type Cluster,
  FAMILIES,
  SMALL,
  type EdgeAttrs,
  type NodeAttrs,
} from '../../model/picture';
import { colourOf } from '../../model/look';
import { useSpecGraphTranslations } from '../../i18n';
import styles from './SpecGraphScreen.module.css';

type Text = ReturnType<typeof useSpecGraphTranslations>['t'];

export type Colouring = 'type' | 'cluster' | 'finding';

/**
 * What the hover card says about a node: what it is, where, what about, and what a click does.
 * A picture may describe its nodes itself (the findings graph); otherwise its name, type and file.
 */
export interface NodeTip {
  title: string;
  /** A short tag before the title (a finding's gate), with a colour square (its rule family). */
  badge?: string;
  colour?: string;
  lines?: string[];
  /** One sentence of what it says (a judge's explanation), quoted. */
  gist?: string;
  /** What a click does; none where a click does nothing. */
  hint?: string | null;
}

interface Hovered {
  key: string;
  x: number;
  y: number;
  /** The canvas's size then, to keep the card inside it. */
  w: number;
  h: number;
}

/** Whether a computed colour (`rgb(…)`) is light: the text of a dark theme. */
const isLight = (colour: string) => {
  const [r, g, b] = (colour.match(/[\d.]+/g) ?? []).map(Number);
  return colour.startsWith('rgb') && (r * 299 + g * 587 + b * 114) / 1000 > 140;
};

/** The graph and its communities, laid out once per picture. */
function useLaidOut(picture: Picture, layout: 'around' | 'islands', centre?: string) {
  return useMemo(() => {
    if (layout === 'islands') return layoutWhole(picture);
    const g = toGraph(picture);
    const found = findClusters(g);
    layoutAround(g, centre);
    return { g, found };
  }, [picture, layout, centre]);
}

/** The list has the best-linked of the nodes, not thousands of facts. */
const LISTED = 500;

/** A picture of so few nodes names each of them, however small they are drawn. */
const ALL_NAMED = 40;

/** A node's name beside it, on the side with room for it; `lifted`: on a card, for the node in hand. */
function drawLabel(
  pen: CanvasRenderingContext2D,
  a: { x: number; y: number; size: number; label: string | null; color: string },
  s: { labelSize: number; labelFont: string; labelWeight: string; labelColor: { color?: string } },
  room: number,
  lifted = false,
) {
  pen.font = `${s.labelWeight} ${s.labelSize}px ${s.labelFont}`;
  let text = a.label ?? '';
  const full = pen.measureText(text).width;
  const { at, width } = labelPlace(a.x, a.size, full, room);
  if (width < full) {
    let n = Math.floor((text.length * width) / full);
    while (n > 0 && pen.measureText(`${text.slice(0, n)}…`).width > width) n -= 1;
    text = n > 0 ? `${text.slice(0, n)}…` : '';
  }
  if (lifted) {
    const half = s.labelSize / 2 + 3;
    pen.save();
    pen.fillStyle = '#fff';
    pen.shadowBlur = 8;
    pen.shadowColor = '#000';
    pen.beginPath();
    pen.arc(a.x, a.y, a.size + 2, 0, Math.PI * 2);
    if (text) pen.rect(at - 3, a.y - half, width + 6, half * 2);
    pen.fill();
    pen.restore();
  }
  if (!text) return;
  pen.fillStyle = lifted ? '#0f172a' : (s.labelColor.color ?? '#0f172a');
  pen.fillText(text, at, a.y + s.labelSize / 3);
}

export const GraphCanvas: React.FC<{
  picture: Picture;
  layout: 'around' | 'islands';
  centre?: string;
  colouring: Colouring;
  onOpen: (key: string) => void;
  t: Text;
  /** Label every node and every edge (a small picture: the ontology). */
  labelAll?: boolean;
  /** A node chosen outside the picture (the findings panel's): it and its neighbours lit, the rest dimmed. */
  selected?: string | null;
  /** Lit with the chosen node, or alone when what is chosen is not on the picture. */
  lit?: ReadonlySet<string> | null;
  /** The hover card of a node; null for the default (name, type, file). */
  describe?: (key: string, a: NodeAttrs) => NodeTip | null;
  /** What a click on a node does, said on the default card; null where it does nothing. */
  clickHint?: string | null;
  /** The nodes the picture's own filters hide; with them the legend below is not drawn. */
  hide?: ReadonlySet<string>;
  /** A click beside every node. */
  onClear?: () => void;
  /** Moves the camera to the chosen node and what it is linked to, each time the number grows. */
  reveal?: number;
}> = ({
  picture,
  layout,
  centre,
  colouring,
  onOpen,
  t,
  labelAll = false,
  selected = null,
  lit = null,
  describe,
  clickHint,
  hide,
  onClear,
  reveal = 0,
}) => {
  const selectedRef = useRef(selected);
  const litRef = useRef(lit);
  const describeRef = useRef(describe);
  useEffect(() => {
    describeRef.current = describe;
  }, [describe]);
  const { g, found } = useLaidOut(picture, layout, centre);
  const box = useRef<HTMLDivElement | null>(null);
  const frame = useRef<HTMLDivElement | null>(null);
  const sigma = useRef<Sigma<NodeAttrs, EdgeAttrs> | null>(null);
  const hoverRef = useRef<string | null>(null);
  // zoomed out (ratio near 1) the best-linked nodes are always labelled; zoomed in, the label grid decides
  const ratioRef = useRef(1);
  // of those, the ones whose labels cover no other on the screen now; null until first drawn
  const apartRef = useRef<Set<string> | null>(null);
  // the same for the focus: which of its labels show without covering a more important one
  const focusApartRef = useRef<Set<string> | null>(null);
  // recounts both once sigma draws; a no-op before
  const spreadRef = useRef<() => void>(() => undefined);
  // the node types the person chose to hide (the legend's switches); every type shows at first
  const [hidden, setHidden] = useState<Set<string>>(() => new Set());
  // whether a node is hidden: by the picture's own filters, else by its legend's switch
  const isHidden = (key: string, a: NodeAttrs) => (hide ? hide.has(key) : hidden.has(a.cat ?? a.kind));
  const hiddenRef = useRef(isHidden);
  const [hovered, setHovered] = useState<Hovered | null>(null);
  // the renderer did not load, or has no WebGL to draw with
  const [failed, setFailed] = useState(false);
  // the drawn nodes as a list of buttons (the keyboard's way to them), shown on demand
  const [listing, setListing] = useState(false);
  const open = useRef(onOpen);
  useEffect(() => {
    open.current = onOpen;
  }, [onOpen]);
  const clear = useRef(onClear);
  useEffect(() => {
    clear.current = onClear;
  }, [onClear]);
  // the last `reveal` the camera answered; the renderer loads late, so it may answer after the first draw
  const revealed = useRef(0);
  const revealRef = useRef(reveal);
  const show = () => {
    const s = sigma.current;
    const focus = focusRef.current;
    if (!s || !focus || revealed.current === revealRef.current) return;
    revealed.current = revealRef.current;
    const at = [...focus].map((k) => s.getNodeDisplayData(k)).filter((d) => !!d);
    if (!at.length) return;
    // it is below the controls: the page may show none of it
    box.current?.scrollIntoView?.({ block: 'nearest', behavior: 'smooth' });
    const span = (v: number[]) => ({ mid: (Math.min(...v) + Math.max(...v)) / 2, size: Math.max(...v) - Math.min(...v) });
    const x = span(at.map((d) => d.x));
    const y = span(at.map((d) => d.y));
    // near enough to read its labels, far enough to see where in the graph it is
    const ratio = Math.min(1, Math.max(0.25, Math.max(x.size, y.size) * 1.6));
    void s.getCamera().animate({ x: x.mid, y: y.mid, ratio }, { duration: 400 });
  };

  // colours and legend categories, set before the legend reads them; sigma redraws after
  const coloured = useMemo(() => {
    colourBy(g, colouring, found);
    return colouring;
  }, [g, found, colouring]);
  useEffect(() => {
    sigma.current?.refresh();
  }, [coloured]);

  // what lights up: around the hovered node, else around the chosen one; null when neither
  const focusRef = useRef<Set<string> | null>(null);
  const refocus = () => {
    const at = hoverRef.current ?? selectedRef.current;
    const focus = at && g.hasNode(at) ? focusOf(g, at) : new Set<string>();
    if (!hoverRef.current) for (const k of litRef.current ?? []) if (g.hasNode(k)) focus.add(k);
    focusRef.current = focus.size ? focus : null;
    spreadRef.current();
  };

  useEffect(() => {
    selectedRef.current = selected;
    litRef.current = lit;
    refocus();
    sigma.current?.refresh({ skipIndexation: true });
    revealRef.current = reveal;
    show();
  }, [selected, lit, reveal, g]); // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => {
    hiddenRef.current = isHidden;
    sigma.current?.refresh({ skipIndexation: true });
  }, [hidden, hide]); // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => {
    const el = box.current;
    if (!el) return undefined;
    colourBy(g, colouring, found);
    // labelled while zoomed out: each cluster's lead document (whole graph), or the best-linked few (depth)
    // and every node of a small picture, as far as the names do not run over each other
    const few = g.order <= ALL_NAMED;
    const shown = labelAll || few
      ? new Set(g.nodes())
      : layout === 'islands'
        ? new Set(found.filter((c) => c.size >= 4).map((c) => c.lead))
        : leaders(g, 8, centre);
    const ink = getComputedStyle(el).color || '#0f172a';
    // a node out of the focus: near the background's own tone, light or dark
    const shade = isLight(ink) ? '#334155' : '#e2e8f0';
    let r: Sigma<NodeAttrs, EdgeAttrs> | null = null;
    let live = true;
    // a new renderer starts with a new camera: its zoom, not the last one's
    ratioRef.current = 1;
    // the label pass's refresh, put off to the next frame: cancelled with the renderer
    let pending = 0;
    // loaded when a picture is drawn: the tab opens without it, and it touches WebGL as it loads
    void import('sigma')
      .then(({ default: SigmaClass }) => {
        if (!live) return;
        try {
          r = new SigmaClass<NodeAttrs, EdgeAttrs>(g, el, {
            labelDensity: 0.35,
            labelGridCellSize: 160,
            labelRenderedSizeThreshold: 10,
            labelSize: 12,
            labelFont: 'Inter Variable, Inter, ui-sans-serif, system-ui, sans-serif',
            labelColor: { color: ink },
            defaultDrawNodeLabel: (pen, a, s) => drawLabel(pen, a, s, el.clientWidth),
            defaultDrawNodeHover: (pen, a, s) => drawLabel(pen, a, s, el.clientWidth, true),
            zIndex: true,
            renderEdgeLabels: labelAll,
            edgeLabelSize: 11,
            edgeLabelColor: { color: '#64748b' },
            // a small picture has nothing between its nodes to come so near to
            minCameraRatio: few ? 0.25 : 0.03,
            // it cannot be dragged out of sight
            cameraPanBoundaries: true,
            maxCameraRatio: 3,
            defaultEdgeColor: '#cbd5e1',
            nodeReducer: (key, a) => {
              if (hiddenRef.current(key, a)) return { ...a, hidden: true };
              const hover = hoverRef.current;
              const chosen = key === selectedRef.current;
              const focus = focusRef.current;
              if (!focus) {
                const far = ratioRef.current > 0.5;
                const lead =
                  shown.has(key) &&
                  (labelAll || few || key === centre || far) &&
                  (labelAll || (apartRef.current?.has(key) ?? true));
                // zoomed out only the chosen labels show (sigma's own would cover them); zoomed in, its grid decides
                if (!lead && far && !labelAll) return { ...a, label: '', zIndex: 0 };
                return { ...a, forceLabel: lead, zIndex: lead ? 1 : 0 };
              }
              if (focus.has(key)) {
                // the card names the hovered node when the picture describes its nodes
                const named = !(key === hover && describeRef.current) && (focusApartRef.current?.has(key) ?? true);
                return {
                  ...a,
                  forceLabel: named,
                  zIndex: chosen ? 3 : 2,
                  highlighted: key === hover || chosen,
                  label: named ? focusLabel(a) : '',
                };
              }
              return { ...a, color: shade, label: '', zIndex: 0 };
            },
            edgeReducer: (key, a) => {
              const focus = focusRef.current;
              if (focus && !(focus.has(g.source(key)) && focus.has(g.target(key)))) return { ...a, hidden: true };
              return a;
            },
          });
        } catch {
          setFailed(true); // no WebGL here
          return;
        }
        const s = r;
        const where = (node: string) => {
          const d = s.getNodeDisplayData(node);
          return d ? s.framedGraphToViewport({ x: d.x, y: d.y }) : { x: 0, y: 0 };
        };
        // the always-shown labels, thinned so none covers another at the current zoom: the centre
        // first, then the best-linked; recounted as the camera moves
        const pen = document.createElement('canvas').getContext('2d');
        if (pen) pen.font = '12px Inter Variable, Inter, ui-sans-serif, system-ui, sans-serif';
        const widthOf = (text: string) => (pen ? pen.measureText(text).width : text.length * 7);
        const ranked = [...shown]
          .filter((k) => g.hasNode(k))
          .sort((a, b) => (a === centre ? -1 : b === centre ? 1 : g.degree(b) - g.degree(a)));
        const boxes = (keys: string[], text: (k: string) => string) =>
          keys.map((k) => {
            const p = where(k);
            const d = s.getNodeDisplayData(k);
            return { key: k, x: p.x, y: p.y, r: d ? s.scaleSize(d.size) : 4, width: widthOf(text(k)) };
          });
        // in the focus: the hovered or chosen node first, then documents, findings, the rest
        const RANK: Record<string, number> = { document: 1, finding: 2 };
        const focusOrder = (focus: Set<string>) => {
          const at = hoverRef.current ?? selectedRef.current;
          const rank = (k: string) => (k === at ? 0 : (RANK[g.getNodeAttribute(k, 'kind')] ?? 3));
          return [...focus].sort((a, b) => rank(a) - rank(b) || g.degree(b) - g.degree(a));
        };
        const same = (a: Set<string> | null, b: Set<string> | null) =>
          a === b || (!!a && !!b && a.size === b.size && [...a].every((k) => b.has(k)));
        let far = ratioRef.current > 0.5;
        // recount the labels to show; true when they changed
        const recount = () => {
          const leads = labelAll ? null : apart(boxes(ranked, (k) => g.getNodeAttribute(k, 'label')), undefined, el.clientWidth);
          const focus = focusRef.current;
          const focused = focus ? apart(boxes(focusOrder(focus), (k) => focusLabel(g.getNodeAttributes(k))), undefined, el.clientWidth) : null;
          const changed = !same(leads, apartRef.current) || !same(focused, focusApartRef.current);
          apartRef.current = leads;
          focusApartRef.current = focused;
          return changed;
        };
        const spread = () => {
          const nowFar = ratioRef.current > 0.5;
          if (recount() || nowFar !== far) {
            far = nowFar;
            cancelAnimationFrame(pending);
            pending = requestAnimationFrame(() => {
              if (live) s.refresh({ skipIndexation: true });
            });
          }
        };
        spreadRef.current = () => void recount();
        // sigma drew its first frame as it was made; then after every frame, as the canvas can change
        // size without the camera moving (a refresh follows only a change)
        spread();
        s.on('afterRender', spread);
        s.on('enterNode', ({ node }) => {
          hoverRef.current = node;
          refocus();
          setHovered({ key: node, ...where(node), w: el.clientWidth, h: el.clientHeight });
          s.refresh({ skipIndexation: true });
          el.style.cursor = 'pointer';
        });
        s.on('leaveNode', () => {
          hoverRef.current = null;
          refocus();
          setHovered(null);
          s.refresh({ skipIndexation: true });
          el.style.cursor = '';
        });
        s.on('clickNode', ({ node }) => open.current(node));
        s.on('clickStage', () => clear.current?.());
        s.getCamera().on('updated', (state) => {
          ratioRef.current = state.ratio;
          spread();
          const h = hoverRef.current;
          if (h) setHovered({ key: h, ...where(h), w: el.clientWidth, h: el.clientHeight });
        });
        sigma.current = s;
        setFailed(false);
        show();
      })
      .catch(() => live && setFailed(true));
    // the wheel scrolls the page, which the graph is only a part of: over it, it would zoom into the
    // space between the nodes. With Ctrl or ⌘ (a pinch too), and in full screen, it zooms.
    const wheel = (e: WheelEvent) => {
      if (e.ctrlKey || e.metaKey) e.preventDefault();
      else if (!document.fullscreenElement) e.stopPropagation();
    };
    el.addEventListener('wheel', wheel, { capture: true, passive: false });
    return () => {
      live = false;
      el.removeEventListener('wheel', wheel, { capture: true });
      cancelAnimationFrame(pending);
      spreadRef.current = () => undefined;
      apartRef.current = null;
      focusApartRef.current = null;
      sigma.current = null;
      hoverRef.current = null;
      setHovered(null);
      refocus();
      r?.kill();
    };
  }, [g, found, layout, centre, labelAll]); // eslint-disable-line react-hooks/exhaustive-deps

  // a node in focus from the list: lit and described as when hovered; null lets go
  const point = (key: string | null) => {
    const s = sigma.current;
    const el = box.current;
    hoverRef.current = key;
    refocus();
    if (key && s && el) {
      const d = s.getNodeDisplayData(key);
      const p = d ? s.framedGraphToViewport({ x: d.x, y: d.y }) : { x: 0, y: 0 };
      setHovered({ key, ...p, w: el.clientWidth, h: el.clientHeight });
    } else setHovered(null);
    s?.refresh({ skipIndexation: true });
  };

  const zoom = (k: number) => {
    const cam = sigma.current?.getCamera();
    if (cam) void cam.animate({ ratio: cam.getState().ratio / k }, { duration: 200 });
  };
  const fit = () => void sigma.current?.getCamera().animatedReset({ duration: 200 });
  const full = () => {
    const f = frame.current;
    if (!f) return;
    if (document.fullscreenElement) void document.exitFullscreen();
    else void f.requestFullscreen?.();
  };

  const h = hovered && g.hasNode(hovered.key) ? g.getNodeAttributes(hovered.key) : null;
  // the legend's switches: node types, or (colouring by finding) the findings' rule families first
  const catCounts = new Map<string, { colour: string; count: number }>();
  g.forEachNode((_, a) => {
    const key = a.cat ?? a.kind;
    const had = catCounts.get(key);
    catCounts.set(key, { colour: had?.colour ?? a.color, count: (had?.count ?? 0) + 1 });
  });
  const familyRank = (k: string) => FAMILIES.findIndex((f) => f.key === k);
  const cats = [...catCounts.entries()]
    .map(([key, v]) => ({ key, ...v, family: colouring === 'finding' && familyRank(key) >= 0 }))
    .sort(
      (x, y) =>
        Number(y.family) - Number(x.family) || familyRank(x.key) - familyRank(y.key) || x.key.localeCompare(y.key),
    );
  // the list: the shown nodes, the centre and the chosen one first, then the best-linked
  const listed = listing
    ? g
        .filterNodes((k, a) => !isHidden(k, a))
        .sort(
          (a, b) =>
            Number(b === centre || b === selected) - Number(a === centre || a === selected) || g.degree(b) - g.degree(a),
        )
        .slice(0, LISTED)
    : [];
  const filtered = hide ? hide.size > 0 : hidden.size > 0;
  const showing = filtered ? g.filterNodes((k, a) => !isHidden(k, a)).length : g.order;
  const toggle = (type: string) =>
    setHidden((h) => {
      const next = new Set(h);
      if (next.has(type)) next.delete(type);
      else next.add(type);
      return next;
    });
  return (
    <div className={styles.picture} ref={frame}>
      <div className={styles.chips}>
        <Button size="sm" variant="outline" onClick={() => zoom(1.5)} aria-label={t('graph_zoom_in')}>
          +
        </Button>
        <Button size="sm" variant="outline" onClick={() => zoom(1 / 1.5)} aria-label={t('graph_zoom_out')}>
          −
        </Button>
        <Button size="sm" variant="ghost" onClick={fit}>
          {t('graph_fit')}
        </Button>
        <Button size="sm" variant="ghost" onClick={full}>
          {t('graph_full_screen')}
        </Button>
        <Button size="sm" variant="ghost" aria-expanded={listing} onClick={() => setListing((v) => !v)}>
          {t('graph_list')}
        </Button>
        <span className={styles.muted}>
          {filtered
            ? t('graph_showing', { shown: showing, nodes: g.order })
            : t('graph_size', { nodes: g.order, edges: g.size })}
          {layout === 'islands' ? ` · ${t('graph_clusters', { count: found.filter((c) => c.size >= 4).length })}` : ''}
          {` · ${t('graph_wheel')}`}
        </span>
      </div>
      {failed && <p className={styles.error}>{t('graph_failed')}</p>}
      <div className={styles.canvasWrap}>
        <div ref={box} className={styles.canvas} role="img" aria-label={t('graph_map')} data-nodes={g.order} />
        {h &&
          hovered &&
          (() => {
            const tip: NodeTip = describe?.(hovered.key, h) ?? {
              title: h.label,
              lines: [[h.kind, h.path ? `${h.path}${h.line ? `:${h.line}` : ''}` : null].filter(Boolean).join(' · ')],
              hint: clickHint === undefined ? t('tip_open_node') : clickHint,
            };
            // the card opens to the left of the pointer near the right edge, and above it near the bottom
            const w = hovered.w;
            const hgt = hovered.h;
            const left = hovered.x > w - 440 ? Math.max(4, hovered.x - 434) : hovered.x + 14;
            const top = hovered.y > hgt - 180 ? Math.max(4, hovered.y - 170) : hovered.y + 14;
            return (
              <div className={styles.tooltip} style={{ left, top }} role="tooltip">
                <strong className={styles.tipTitle}>
                  {tip.colour && (
                    <span className={styles.swatch} style={{ background: tip.colour, borderColor: tip.colour }} />
                  )}
                  {tip.badge && <span className={styles.tipBadge}>{tip.badge}</span>}
                  {tip.title}
                </strong>
                {(tip.lines ?? []).filter(Boolean).map((l) => (
                  <span key={l}>{l}</span>
                ))}
                {tip.gist && <span className={styles.tipGist}>«{tip.gist}»</span>}
                {tip.hint && <span className={styles.muted}>{tip.hint}</span>}
              </div>
            );
          })()}
      </div>
      {listing && (
        <div className={styles.nodeList} role="list" aria-label={t('graph_list')}>
          {listed.map((k) => {
            const a = g.getNodeAttributes(k);
            return (
              <div role="listitem" key={k}>
                <button
                  type="button"
                  className={styles.hit}
                  onFocus={() => point(k)}
                  onBlur={() => point(null)}
                  onClick={() => open.current(k)}
                >
                  <span>{describe?.(k, a)?.title ?? a.label}</span>
                  <span className={styles.muted}>{a.kind}</span>
                </button>
              </div>
            );
          })}
        </div>
      )}
      {!hide && (<TypeFilter
        cats={cats.map((c) => ({
          key: c.key,
          label: c.family ? t(`family_${c.key}`) : c.key,
          colour: colouring === 'finding' ? c.colour : colourOf(c.key),
          count: colouring === 'type' ? (picture.counts?.[c.key] ?? c.count) : c.count,
        }))}
        hidden={hidden}
        onToggle={toggle}
        onAll={() => setHidden(new Set())}
        t={t}
      />)}
      {colouring === 'cluster' && <ClusterLegend found={found} t={t} />}
    </div>
  );
};

/**
 * The legend is the filter: one switch per node type, its colour square filled while the type
 * shows and hollow once hidden; every type shows at first. A judge's edge is explained, not a switch.
 */
const TypeFilter: React.FC<{
  cats: { key: string; label: string; colour: string; count: number }[];
  hidden: Set<string>;
  onToggle: (type: string) => void;
  onAll: () => void;
  t: Text;
}> = ({ cats, hidden, onToggle, onAll, t }) => (
  <div className={styles.legend} role="group" aria-label={t('graph_filter')}>
    {cats.map(({ key: type, label, colour, count }) => {
      const on = !hidden.has(type);
      return (
        <button
          key={type}
          type="button"
          className={styles.typeSwitch}
          aria-pressed={on}
          title={on ? t('graph_filter_hide', { type: label }) : t('graph_filter_show', { type: label })}
          onClick={() => onToggle(type)}
        >
          <span
            className={styles.swatch}
            style={on ? { background: colour, borderColor: colour } : { borderColor: colour }}
            aria-hidden
          />
          <span className={on ? undefined : styles.off}>{label}</span>
          <span className={styles.muted}>({count})</span>
        </button>
      );
    })}
    {hidden.size > 0 && (
      <button type="button" className={styles.typeSwitch} onClick={onAll}>
        {t('graph_filter_all')}
      </button>
    )}
    <span className={styles.legendItem}>
      <span className={styles.swatch} style={{ background: '#7c3aed', height: 2, borderColor: '#7c3aed' }} />
      {t('graph_judged_edge')}
    </span>
  </div>
);

/** In cluster colours: which colour is which community, and the rest in grey. */
const ClusterLegend: React.FC<{ found: Cluster[]; t: Text }> = ({ found, t }) => (
  <div className={styles.legend}>
    {found
      .filter((c) => c.colour !== SMALL)
      .map((c) => (
        <span key={c.id} className={styles.legendItem} title={c.name}>
          <span className={styles.swatch} style={{ background: c.colour, borderColor: c.colour }} />
          {c.name.length > 60 ? `${c.name.slice(0, 59)}…` : c.name} <span className={styles.muted}>({c.size})</span>
        </span>
      ))}
    {found.some((c) => c.colour === SMALL) && (
      <span className={styles.legendItem}>
        <span className={styles.swatch} style={{ background: SMALL, borderColor: SMALL }} />
        {t('graph_other_clusters', { count: found.filter((c) => c.colour === SMALL).length })}
      </span>
    )}
  </div>
);
