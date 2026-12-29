import type { Finding } from '../../api/types';
import { familyColour, familyOf, ruleOf, type NodeAttrs } from '../../model/picture';
import { useSpecGraphTranslations } from '../../i18n';
import { kindName } from './kinds';
import type { NodeTip } from './GraphCanvas';

type Text = ReturnType<typeof useSpecGraphTranslations>['t'];

/** A finding's card on hover: what it is, what about, where, and the first sentence of why. */
export function findingTip(a: NodeAttrs, f: { path: string | null; finding: Finding } | undefined, t: Text): NodeTip {
  const rule = f?.finding.rule ?? ruleOf(a.label);
  // the name is `rule: subject[: A vs B]`
  const rest = a.label.slice(rule.length + 1).trim();
  const subject = rest.includes(' vs ') ? rest.split(': ').slice(0, -1).join(': ') : rest;
  const places = f
    ? [{ path: f.path ?? '', anchor: f.finding.anchor }, ...f.finding.related]
        .filter((p) => p.path)
        .map((p) => `${p.path.split('/').pop()}${p.anchor.line_start ? `:${p.anchor.line_start}` : ''}`)
    : [];
  const first = f?.finding.message.split(/(?<=[.!?])\s/)[0] ?? '';
  return {
    title: f?.finding.title ?? rule,
    badge: [kindName(rule, t), f && t(f.finding.gate === 'block' ? 'gate_block' : 'gate_advise')].filter(Boolean).join(' · '),
    colour: familyColour(familyOf(rule)),
    lines: [subject, places.join('  ↔  ')],
    gist: first.length > 160 ? `${first.slice(0, 159)}…` : first || undefined,
    hint: t('tip_open_finding'),
  };
}
