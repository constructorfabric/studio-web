/**
 * Which documents a project's graph reads, as the setup form asks for them, and
 * the service's scope string they become (issue: the form used to take the
 * service's command-line flags as they are).
 *
 * Two layouts:
 * - **docs**: one documentation tree, every Markdown file under one directory,
 *   named by a label (`--docs-root docs --name insight .`);
 * - **gears**: a repository laid out by gears, each with its own `docs/`
 *   (`gears/a gears/b`); each gear's directory names its documents.
 *
 * And how the project traces requirements to design (`--trace`, service 0.1.9+): `auto` lets the
 * service read it from the repository; `strict` (by CPT id), `mixed` (ids, labels, prose: the
 * trace rules are advice) or `none` (no CPT: the graph and the rules leave the CPT layer out).
 */

export type Layout = 'docs' | 'gears';
export type TraceMode = 'auto' | 'strict' | 'mixed' | 'none';
export const TRACE_MODES: TraceMode[] = ['auto', 'strict', 'mixed', 'none'];

export interface Documents {
  layout: Layout;
  /** docs: the directory, relative to the repository's root. */
  root: string;
  /** docs: the label its nodes and findings carry. */
  name: string;
  /** gears: the gear directories, one per line or space-separated. */
  gears: string;
  /** How requirements are traced to design; auto when absent. */
  trace?: TraceMode;
}

const clean = (s: string) => s.trim().replace(/^\.?\/+|\/+$/g, '');

/** A label the service accepts: letters, digits, `.`, `_`, `-`. */
export const labelOf = (s: string) =>
  s
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9._-]+/g, '-')
    .replace(/^-+|-+$/g, '');

/** The gear directories, in order, once each. */
export function gearList(raw: string): string[] {
  return [
    ...new Set(
      raw
        .split(/[\s,]+/)
        .map(clean)
        .filter(Boolean),
    ),
  ];
}

/** What is missing, as a translation key; null when the documents can be read. */
export function invalid(d: Documents): string | null {
  if (d.layout === 'gears') return gearList(d.gears).length ? null : 'setup_need_gears';
  if (!clean(d.root)) return 'setup_need_root';
  if (!labelOf(d.name)) return 'setup_need_name';
  return null;
}

/** The scope string the service reads (`specq`'s arguments). */
export function scopeOf(d: Documents): string {
  const trace = d.trace && d.trace !== 'auto' ? `--trace ${d.trace} ` : '';
  if (d.layout === 'gears') return trace + gearList(d.gears).join(' ');
  return `${trace}--docs-root ${clean(d.root)} --name ${labelOf(d.name)} .`;
}

/** A scope string read back into the form (a project set up before, or by MCP). */
export function documentsOf(scope: string | undefined, fallbackName = 'docs'): Documents {
  const raw = (scope ?? '').trim();
  const asked = /--trace\s+(\S+)/.exec(raw)?.[1] as TraceMode | undefined;
  const trace: TraceMode = asked && TRACE_MODES.includes(asked) ? asked : 'auto';
  const s = raw.replace(/--trace\s+\S+\s*/, '').trim();
  const root = /--docs-root\s+(\S+)/.exec(s)?.[1];
  if (root || !s) {
    return {
      layout: 'docs',
      root: root ?? 'docs',
      name: /--name\s+(\S+)/.exec(s)?.[1] ?? fallbackName,
      gears: '',
      trace,
    };
  }
  return { layout: 'gears', root: 'docs', name: fallbackName, gears: s.split(/\s+/).join('\n'), trace };
}
