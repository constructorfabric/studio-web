/** Pure helpers of Project › Spec graph: what the screen draws from the gear's answers. */

import type { Anchor, DocumentFindings, Finding } from '../api/types';

/** `path:line` (or `path:start–end`), or the path alone. */
export function place(path: string | null, a: Anchor | null | undefined): string {
  const p = path ?? '';
  if (!a || a.line_start == null) return p;
  const end = a.line_end != null && a.line_end !== a.line_start ? `–${a.line_end}` : '';
  return `${p}:${a.line_start}${end}`;
}

/** Blocking findings first, then by rule, so a document's list reads the same every time. */
export function ordered(findings: Finding[]): Finding[] {
  return [...findings].sort(
    (x, y) => Number(x.gate !== 'block') - Number(y.gate !== 'block') || x.rule.localeCompare(y.rule),
  );
}

/** Documents with at least one finding, the ones with blocking findings first. */
export function documentsInOrder(docs: DocumentFindings[]): DocumentFindings[] {
  const blocking = (d: DocumentFindings) => d.findings.some((f) => f.gate === 'block');
  return docs
    .filter((d) => d.findings.length > 0)
    .map((d) => ({ ...d, findings: ordered(d.findings) }))
    .sort((a, b) => Number(blocking(b)) - Number(blocking(a)) || (a.path ?? '').localeCompare(b.path ?? ''));
}

export function counts(docs: DocumentFindings[]): { total: number; blocking: number; documents: number } {
  const all = docs.flatMap((d) => d.findings);
  return {
    total: all.length,
    blocking: all.filter((f) => f.gate === 'block').length,
    documents: docs.filter((d) => d.findings.length > 0).length,
  };
}

/** The finding left out after a decision, until the next read says otherwise. */
export function without(docs: DocumentFindings[], fingerprint: string): DocumentFindings[] {
  return docs.map((d) => ({ ...d, findings: d.findings.filter((f) => f.id !== fingerprint) }));
}

/**
 * A review thread's body as text to read on the screen: the Markdown CI posts,
 * without its machine parts (the `specq:` markers, the footer, the HTML of the
 * folded reasons) and with links reduced to their text.
 */
export function plainThread(body: string): string {
  return body
    .replace(/<!--[\s\S]*?-->/g, '')
    .replace(/<sub>[\s\S]*?<\/sub>/g, '')
    .replace(/<details><summary>([\s\S]*?)<\/summary>/g, '$1:')
    .replace(/<\/?details>/g, '')
    .replace(/\[([^\]]+)\]\([^)]+\)/g, '$1')
    .replace(/```suggestion\n([\s\S]*?)\n```/g, '$1')
    .replace(/\*\*/g, '')
    .replace(/\n{3,}/g, '\n\n')
    .trim();
}

/** Each rule's findings among the documents, most first. */
export function ruleCounts(docs: readonly DocumentFindings[]): { rule: string; gate: string; count: number }[] {
  const m = new Map<string, { rule: string; gate: string; count: number }>();
  for (const d of docs)
    for (const f of d.findings) {
      const had = m.get(f.rule);
      m.set(f.rule, { rule: f.rule, gate: f.gate, count: (had?.count ?? 0) + 1 });
    }
  return [...m.values()].sort((a, b) => b.count - a.count || a.rule.localeCompare(b.rule));
}

/** The documents with only the findings of the chosen rules and gates (none chosen: every one); empty documents leave. */
export function onlyRules(
  docs: readonly DocumentFindings[],
  rules: ReadonlySet<string>,
  gates: ReadonlySet<string>,
): DocumentFindings[] {
  if (!rules.size && !gates.size) return [...docs];
  return docs
    .map((d) => ({
      ...d,
      findings: d.findings.filter((f) => (!rules.size || rules.has(f.rule)) && (!gates.size || gates.has(f.gate))),
    }))
    .filter((d) => d.findings.length > 0);
}

/**
 * A finding's group: the service's (`group`), else the same key it would give: the rule, the
 * document, and the message without code spans and numbers (stored findings, an older service).
 */
export function groupKey(path: string | null, f: Finding): string {
  if (f.group) return f.group;
  const cause = f.message
    .replace(/`[^`]*`/g, '')
    .replace(/\d+/g, '#')
    .replace(/\s+/g, ' ')
    .trim();
  return `${f.rule}|${path ?? ''}|${cause}`;
}

/** One row of a document's list: a finding, or the findings of one group. */
export interface Row {
  key: string;
  items: { path: string | null; finding: Finding }[];
}

/**
 * The documents as rows: the findings of one group make one row, in the document of its first
 * finding (an island of documents is one row); a document whose findings all went to another
 * document's row leaves. Order is kept.
 */
export function grouped(docs: readonly DocumentFindings[]): { path: string | null; rows: Row[] }[] {
  const rows = new Map<string, Row>();
  const out: { path: string | null; rows: Row[] }[] = [];
  for (const d of docs) {
    const mine: Row[] = [];
    for (const f of d.findings) {
      const key = groupKey(d.path, f);
      const had = rows.get(key);
      if (had) had.items.push({ path: d.path, finding: f });
      else {
        const row = { key, items: [{ path: d.path, finding: f }] };
        rows.set(key, row);
        mine.push(row);
      }
    }
    if (mine.length) out.push({ path: d.path, rows: mine });
  }
  // inside a row: its first document's places first, each document's by line
  const at = new Map(docs.map((d, i) => [d.path, i]));
  for (const row of rows.values())
    row.items.sort(
      (a, b) =>
        (at.get(a.path) ?? 0) - (at.get(b.path) ?? 0) ||
        (a.finding.anchor.line_start ?? 0) - (b.finding.anchor.line_start ?? 0),
    );
  return out;
}
