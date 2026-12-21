/**
 * How the product is assembled (ADR-0072, ADR-0074), on Project › Product
 * beside its header's action: the strategy the project uses and where that
 * comes from (its own choice, the organization's default, the kits'), the
 * choice itself, and "Propose gears", which asks the chosen strategy for picks.
 * The strategies offered are the ones the installed kits provide:
 *
 * - `spec_mapping` (the Spec mapping kit): what spec-mapping's plan offers for
 *   the capabilities no pick answers yet;
 * - `gears_matcher` (the Gears matcher kit): what the latest finished gear
 *   match proposes (its Project › Gear match runs it); usable only where the
 *   service is configured, otherwise the server falls back and this says why.
 *
 * With neither kit the product is assembled by hand in the configurator: no
 * proposals, and the panel says so and points to Kits. With one, it is the
 * strategy, with nothing to choose.
 *
 * Either way the proposals go through the engine's completion first, and into
 * the product only when the person confirms them (nothing applied silently).
 */

import { useEffect, useState } from 'react';
import { Badge, Button } from '@gears-frontx/ui-kit';
import { type GearConfig, type ProductChange, type ProjectProduct } from '../../../api/client';
import {
  isFinished,
  matcherProposals,
  isServiceStrategy,
  matcherUnavailable,
  offeredStrategies,
  strategyName,
  organizationStrategy,
  projectChoice,
  specMappingProposals,
  specMappingSkipped,
  matcherSkipped,
  type Skipped,
  configOf,
  replacement,
  type AssemblyStrategy,
  type ProjectChoice,
  type Proposal,
  type StrategyId,
  type StrategyUsed,
} from '../../../model/assembly';
import { isRunning } from '../../../model/gear-match';
import { useAssemblyTranslations } from '../../../i18n';
import { openScreen, useScreenLanguage } from '@constructor-studio/mfe-shared';
import { errText, openTab, Segmented, StatusChip, useScope, useProductApi } from '../../common';
import { catalogueNames, indexCatalogue, pickNames } from '../../../model/product-configurator';
import page from '../../product.module.css';
import { ComparisonTable } from './ComparisonTable';

/** What the strategy proposed, completed by the engine, waiting for the person. */
interface Pending {
  strategy: StrategyId;
  items: Proposal[];
  record: ProjectProduct | null;
  gears: string[];
  config: GearConfig;
  changes: ProductChange[];
  /** Assembled from scratch: the proposals replace the product's gears, not add to them. */
  fresh: boolean;
  /** From scratch: the saved gears the new set no longer has. */
  removed: string[];
  /** From scratch: the proposals the product already has. */
  kept: string[];
  /** What the strategy found and left out, and why. */
  skipped: Skipped[];
  /** Weak candidates were taken too. */
  weak: boolean;
  /** The product's gears when it was proposed. */
  saved: string[];
  /** One name per gear, whichever spelling (id or crate) a list uses. */
  key: (gear: string) => string;
}

/** Each strategy's product from scratch, beside the saved one. */
interface Comparison {
  columns: { strategy: StrategyId; pending?: Pending; note?: string }[];
  saved: string[];
  key: (gear: string) => string;
}

/** Project › Kits, where a project installs a strategy kit for itself. */
const PROJECT_KITS_ROUTE = '/project-kits';

export function AssemblyPanel({ round, onChanged }: { round: number; onChanged: () => void }) {
  const productApi = useProductApi();
  const { projectId, bridge } = useScope();
  const { t } = useAssemblyTranslations();
  const language = useScreenLanguage();
  const [a, setA] = useState<AssemblyStrategy | null>(null);
  const [readError, setReadError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [pending, setPending] = useState<Pending | null>(null);
  const [comparison, setComparison] = useState<Comparison | null>(null);
  /** Left out by a proposal that proposed nothing: shown with the note. */
  const [skippedOnly, setSkipped] = useState<{ list: Skipped[]; fresh: boolean } | null>(null);
  /** "Clear the product" asked: what it would take out, waiting for the person. */
  const [clearing, setClearing] = useState<{ record: ProjectProduct; gears: number; screens: number } | null>(null);

  useEffect(() => {
    let live = true;
    productApi.assemblyStrategy(projectId).then(
      (r) => {
        if (!live) return;
        setA(r);
        setReadError(null);
      },
      (e: unknown) => live && setReadError(errText(e))
    );
    return () => {
      live = false;
    };
  }, [projectId, round, productApi]);

  // A server without the strategy (an older backend) leaves the page as it was.
  if (readError && !a) return null;
  if (!a) return null;

  const choose = async (choice: ProjectChoice) => {
    setBusy('choose');
    setErr(null);
    try {
      setA(await productApi.setAssemblyStrategy(projectId, choice === 'default' ? null : choice));
      setPending(null);
      setNote(null);
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(null);
    }
  };

  /**
   * What `strategy` proposes, completed by the engine: a pending change, or
   * the sentence saying why there is none. `fresh`: as if the product had no
   * gears yet, so the strategy proposes the whole product and the person sees
   * what would stay, come and go before it replaces the saved set.
   */
  const assemble = async (
    strategy: StrategyId,
    fresh: boolean,
    weak = false
  ): Promise<Pending | { note: string; skipped: Skipped[] }> => {
    // The catalogue the product reads: a gear outside it cannot be picked.
    // Unreadable, nothing is held back on its account.
    const [record, index] = await Promise.all([
      productApi.projectProduct(projectId),
      productApi
        .gearboxCatalogue()
        .then((r) => indexCatalogue(r.catalogue, r, projectId))
        .catch(() => null),
    ]);
    const names = index ? catalogueNames(index) : null;
    const saved = record?.gears ?? [];
    // Compared under every spelling (id or crate); what is saved stays as it was.
    const picks = fresh ? [] : pickNames(saved, index);
    const same = (gear: string) => pickNames([gear], index);
    let items: Proposal[];
    // What the strategy found and left out: said, never dropped silently.
    let skipped: Skipped[] = [];
    if (isServiceStrategy(a, strategy)) {
      // The latest *finished* match of this strategy (newest first): a run
      // that is still going, failed or was stopped since does not hide the
      // one before it. Any service strategy's, the shipped matcher's or an
      // organization kit's (ADR-0074).
      const runs = (await productApi.gearMatches(projectId, strategy)).items;
      const finished = runs.find((m) => isFinished(m.state));
      if (!finished) {
        return {
          skipped: [],
          note:
            runs.length === 0
              ? t(strategy === 'gears_matcher' ? 'no_match' : 'no_match_service', { strategy: strategyLabel(strategy) })
              : runs.some((m) => isRunning(m.state))
                ? t('match_not_finished')
                : t('no_finished_match', { state: t(`run_${runs[0].state}`) }),
        };
      }
      const match = await productApi.gearMatch(projectId, finished.match_id, strategy);
      items = matcherProposals(match, picks, names);
      skipped = matcherSkipped(match, picks, names);
      if (items.length === 0)
        return { skipped, note: t('nothing_from_match', { date: new Date(finished.created_at).toLocaleString(language) }) };
    } else {
      const plan = (await productApi.projectPlan(projectId)).items;
      items = specMappingProposals(plan, picks, names, weak);
      skipped = specMappingSkipped(plan, picks, names).filter((x) => !(weak && x.takeable));
    }
    if (items.length === 0) return { skipped, note: t(fresh ? 'nothing_fresh' : 'nothing_to_propose') };
    const proposed = items.map((p) => p.gear);
    // From scratch the saved gears are not a base, and only the settings of
    // the gears that stay go to the completion.
    const base = fresh ? proposed : [...saved, ...proposed];
    const config = fresh ? configOf(record?.config ?? {}, proposed, same) : (record?.config ?? {});
    const done = await productApi.completeProduct(base, config);
    return {
      strategy,
      items,
      record,
      gears: done.gears,
      config: fresh ? configOf(done.config, done.gears, same) : done.config,
      changes: done.changes,
      fresh,
      // What goes: the saved gears the new set lacks. What stays, said per
      // proposal: the proposals the product already has.
      removed: fresh ? replacement(saved, done.gears, same).removed : [],
      kept: fresh ? replacement(proposed, saved, same).kept : [],
      saved,
      key: (gear: string) => index?.find(gear)?.id ?? gear,
      skipped,
      weak,
    };
  };

  const propose = async (fresh = false, weak = false) => {
    if (a.strategy === 'manual') return;
    setBusy(fresh ? 'fresh' : 'propose');
    setErr(null);
    setNote(null);
    setPending(null);
    setComparison(null);
    setSkipped(null);
    try {
      const out = await assemble(a.strategy, fresh, weak);
      if ('note' in out) {
        setNote(out.note);
        setSkipped(out.skipped.length ? { list: out.skipped, fresh } : null);
      } else setPending(out);
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(null);
    }
  };

  /** Every strategy that can be used here, each assembling the product from scratch, beside the saved one. */
  const compare = async () => {
    setBusy('compare');
    setErr(null);
    setNote(null);
    setPending(null);
    setComparison(null);
    setSkipped(null);
    try {
      const usable = offeredStrategies(a).filter((k) => k.offered).map((k) => k.id);
      const ids = usable.length ? usable : a.strategies;
      const columns = await Promise.all(
        ids.map(async (strategy) => {
          try {
            const out = await assemble(strategy, true);
            if (!('note' in out)) return { strategy, pending: out };
            // Only weak candidates (no contract, declaration or confirmation):
            // compared anyway, and marked, rather than an empty column
            // (spec mapping on Dev, 2026-12-01: 8 categories, all weak).
            if (out.skipped.some((s) => s.takeable)) {
              const weak = await assemble(strategy, true, true);
              if (!('note' in weak)) return { strategy, pending: weak, weak: true };
            }
            return { strategy, note: out.note };
          } catch (e) {
            return { strategy, note: errText(e) };
          }
        })
      );
      const first = columns.find((c) => c.pending)?.pending;
      setComparison({ columns, saved: first?.saved ?? [], key: first?.key ?? ((g: string) => g) });
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(null);
    }
  };

  /** Ask before clearing: say how much goes. */
  const askClear = async () => {
    setErr(null);
    setNote(null);
    setPending(null);
    setComparison(null);
    setSkipped(null);
    try {
      const record = await productApi.projectProduct(projectId);
      const gears = record?.gears?.length ?? 0;
      const screens = record?.frontend?.mfes?.length ?? 0;
      if (!record || (gears === 0 && screens === 0)) {
        setNote(t('clear_nothing'));
        return;
      }
      setClearing({ record, gears, screens });
    } catch (e) {
      setErr(errText(e));
    }
  };

  /**
   * Every gear and its settings out, and every screen out of the shell; the
   * shell stays, so the product is still the same app to build up again.
   * The saved revisions are untouched: clearing is a change to compose and
   * save like any other.
   */
  const clear = async () => {
    if (!clearing) return;
    setBusy('clear');
    setErr(null);
    try {
      const r = clearing.record;
      await productApi.saveProjectProduct(projectId, {
        ...(r.product_id ? { product_id: r.product_id } : {}),
        ...(r.name ? { name: r.name } : {}),
        gears: [],
        config: {},
        ...(r.frontend ? { frontend: { ...r.frontend, mfes: [], libraries: [] } } : {}),
      });
      setNote(t('cleared', { gears: String(clearing.gears), screens: String(clearing.screens) }));
      setClearing(null);
      onChanged();
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(null);
    }
  };

  /** Run a match of an organization kit's strategy; the Gear match tab runs the shipped one's. */
  const runMatch = async () => {
    if (a.strategy === 'manual') return;
    setBusy('run');
    setErr(null);
    try {
      await productApi.startGearMatch(projectId, {}, a.strategy);
      setNote(t('match_started', { strategy: strategyLabel(a.strategy) }));
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(null);
    }
  };

  const confirm = async () => {
    if (!pending) return;
    setBusy('confirm');
    setErr(null);
    try {
      const r = pending.record;
      await productApi.saveProjectProduct(projectId, {
        ...(r?.product_id ? { product_id: r.product_id } : {}),
        ...(r?.name ? { name: r.name } : {}),
        gears: pending.gears,
        config: pending.config,
      });
      // Nothing proposed is lost on the way: the product read back holds every
      // proposal, or says which it does not.
      const back = await productApi.projectProduct(projectId).catch(() => null);
      const held = new Set((back?.gears ?? []).map(pending.key));
      const lost = back ? pending.items.map((p) => p.gear).filter((g) => !held.has(pending.key(g))) : [];
      if (lost.length > 0) setErr(t('lost_after_save', { gears: lost.join(', ') }));
      // The matcher's proposals that went in are accepted, as Gear match's "Add" does.
      if (isServiceStrategy(a, pending.strategy)) {
        await Promise.all(
          pending.items.flatMap((p) =>
            p.decisions.map((d) => productApi.putGearMatchDecision(projectId, { ...d, decision: 'accepted' }).catch(() => undefined))
          )
        );
      }
      // The engine's verdict on the set as it now is: without it the header
      // and the map would speak of the gears before this change.
      const productId = r?.product_id ?? null;
      if (productId && pending.gears.length > 0) {
        void productApi
          .previewProduct(projectId, { product_id: productId, name: r?.name ?? productId, gears: pending.gears, config: pending.config })
          .then(onChanged, () => undefined);
      }
      setNote(
        pending.fresh
          ? t('replaced', { count: String(pending.gears.length), removed: String(pending.removed.length) })
          : t('added', { count: String(pending.items.length) })
      );
      setPending(null);
      onChanged();
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(null);
    }
  };

  const kits = offeredStrategies(a);
  const strategyLabel = (s: StrategyUsed) => strategyName(s, t, kits);
  // Why the matcher cannot be chosen, said under the choice rather than only
  // in the disabled button's tooltip, which a pointer-less reader never sees.
  // Only where its kit is installed: a strategy whose kit is not is not offered.
  const unavailable = a.strategies.includes('gears_matcher') ? matcherUnavailable(a) : null;
  const unavailableText = unavailable
    ? t(`unavailable_${unavailable}`, { reason: a.gears_matcher.missing ?? '' })
    : null;
  // The installed strategies; a project's earlier choice whose kit went stays
  // visible, disabled, so the fallback reads against something.
  const listed: StrategyId[] = [...a.strategies];
  const own = a.project ?? null;
  if (own && !listed.includes(own)) listed.push(own);
  // One item a strategy: the organization's default is marked on its own
  // strategy rather than offered as a second item for the same thing.
  // Picking it follows the default (a later change of the default follows too).
  const orgDefault = organizationStrategy(a);
  const choices: { id: ProjectChoice; label: string; title?: string; disabled?: boolean }[] = [
    ...listed.map((s) => {
      const kit = kits.find((k) => k.id === s);
      return {
        id: s as ProjectChoice,
        label: s === orgDefault ? t('choice_default_mark', { strategy: strategyLabel(s) }) : strategyLabel(s),
        title:
          kit && !kit.offered
            ? (kit.reason ?? unavailableText ?? t('not_offered'))
            : s === 'spec_mapping' || s === 'gears_matcher'
              ? t(`hint_${s}`)
              : (kit?.description ?? ''),
        // Not usable here: still shown, so the person sees it exists and why not.
        disabled: (!kit || !kit.offered) && projectChoice(a) !== s,
      };
    }),
  ];
  // What the control shows: the project's own choice, else the default it follows.
  const shownChoice: ProjectChoice = projectChoice(a) === 'default' ? orgDefault : projectChoice(a);
  // With no strategy kit: by hand, and where to get one.
  if (a.strategies.length === 0 && a.strategy === 'manual') {
    return (
      <div className={page.card} data-product-assembly="manual">
        <div className={page.row}>
          <b>{t('title')}</b>
          <StatusChip tone="neutral" data-product-assembly-effective="manual">
            {strategyLabel('manual')}
          </StatusChip>
          <Button type="button" size="sm" variant="ghost" onClick={() => openScreen(bridge, PROJECT_KITS_ROUTE)} data-product-assembly-kits>
            {t('open_kits')}
          </Button>
        </div>
        <span className={`${page.small} ${page.muted}`} data-product-assembly-manual>
          {t('manual_no_kits')}
        </span>
        {a.fallback && (
          <span className={`${page.small} ${page.error}`} data-product-assembly-fallback={a.fallback.code}>
            {t('fallback_manual', { chosen: strategyLabel(a.chosen), reason: a.fallback.reason })}
          </span>
        )}
      </div>
    );
  }
  /** What a strategy found and left out, each with why; the weak ones can be taken anyway. */
  const leftOut = (list: Skipped[], fresh: boolean, weak: boolean) =>
    list.length > 0 && (
      <div className={page.stack} data-product-assembly-skipped={list.length}>
        <span className={page.small}>{t('skipped_title', { count: String(list.length) })}</span>
        {list.map((x) => (
          <span key={`${x.gear ?? ''}:${x.answers.join(',')}`} className={`${page.small} ${page.muted}`} data-product-assembly-skip={x.gear ?? ''} data-why={x.why}>
            {x.gear ? <b>{x.gear}</b> : <i>{t('skip_no_gear')}</i>} — {t(`skip_${x.why}`)} · {x.answers.join(', ')}
          </span>
        ))}
        {!weak && list.some((x) => x.takeable) && (
          <span className={page.row}>
            <Button
              type="button"
              size="sm"
              variant="outline"
              onClick={() => void propose(fresh, true)}
              disabled={busy !== null}
              data-product-assembly-take-weak
            >
              {t('skipped_take_weak', { count: String(list.filter((x) => x.takeable).length) })}
            </Button>
          </span>
        )}
      </div>
    );

  // What the completion did beyond the proposals, with the engine's reason,
  // and which gears it kept that still want settings: confirming saves them
  // as they are, and the product will not resolve until they are given.
  const added = pending?.changes.filter((c) => c.added && !c.needs?.length) ?? [];
  const needs = pending?.changes.filter((c) => c.needs?.length) ?? [];

  return (
    <div className={page.card} data-product-assembly={a.strategy}>
      <div className={page.row}>
        <b>{t('title')}</b>
        <StatusChip tone={a.fallback ? 'warn' : 'neutral'} data-product-assembly-effective={a.strategy}>
          {strategyLabel(a.strategy)}
        </StatusChip>
        <span className={`${page.small} ${page.muted}`} data-product-assembly-source={a.source}>
          {t(`source_${a.source}`)}
        </span>
        {a.strategy !== 'manual' && (
          <Button
            type="button"
            size="sm"
            variant="outline"
            onClick={() => void propose()}
            disabled={busy !== null}
            data-product-assembly-propose
          >
            {busy === 'propose' ? t('proposing') : t('propose')}
          </Button>
        )}
        {a.strategy !== 'manual' && (
          <Button
            type="button"
            size="sm"
            variant="ghost"
            onClick={() => void propose(true)}
            disabled={busy !== null}
            title={t('propose_fresh_hint')}
            data-product-assembly-propose-fresh
          >
            {busy === 'fresh' ? t('proposing') : t('propose_fresh')}
          </Button>
        )}
        {a.strategies.length > 1 && (
          <Button
            type="button"
            size="sm"
            variant="ghost"
            onClick={() => void compare()}
            disabled={busy !== null}
            title={t('compare_hint')}
            data-product-assembly-compare
          >
            {busy === 'compare' ? t('proposing') : t('compare')}
          </Button>
        )}
        <Button
          type="button"
          size="sm"
          variant="ghost"
          onClick={() => void askClear()}
          disabled={busy !== null}
          title={t('clear_hint')}
          data-product-assembly-clear
        >
          {t('clear')}
        </Button>
        {a.strategy === 'gears_matcher' && (
          <Button type="button" size="sm" variant="ghost" onClick={() => openTab(bridge, 'gearMatch')}>
            {t('open_gear_match')}
          </Button>
        )}
        {a.strategy !== 'gears_matcher' && isServiceStrategy(a, a.strategy) && (
          <Button
            type="button"
            size="sm"
            variant="ghost"
            onClick={() => void runMatch()}
            disabled={busy !== null}
            data-product-assembly-run={a.strategy}
          >
            {busy === 'run' ? t('running_match') : t('run_match')}
          </Button>
        )}
      </div>
      {a.fallback && (
        <span className={`${page.small} ${page.error}`} data-product-assembly-fallback={a.fallback.code}>
          {a.strategy === 'manual'
            ? t('fallback_manual', { chosen: strategyLabel(a.chosen), reason: a.fallback.reason })
            : t('fallback', { chosen: strategyLabel(a.chosen), used: strategyLabel(a.strategy), reason: a.fallback.reason })}
        </span>
      )}
      {a.settable && listed.length > 1 && (
        <Segmented
          label={t('choice_label')}
          value={shownChoice}
          onChange={(c) => void choose(c === orgDefault ? 'default' : c)}
          dataAttr="data-product-assembly-choice"
          items={choices.map((c) => ({ ...c, disabled: c.disabled || busy !== null }))}
        />
      )}
      {unavailableText && !a.fallback && (
        <span className={`${page.small} ${page.muted}`} data-product-assembly-unavailable={unavailable ?? ''}>
          {t('unavailable', { strategy: strategyLabel('gears_matcher'), reason: unavailableText })}
        </span>
      )}
      {clearing && (
        <div className={page.row} data-product-assembly-clearing>
          <span className={`${page.small} ${page.error}`}>
            {t('clear_confirm', { gears: String(clearing.gears), screens: String(clearing.screens) })}
          </span>
          <Button type="button" size="sm" variant="destructive" onClick={() => void clear()} disabled={busy !== null} data-product-assembly-clear-confirm>
            {busy === 'clear' ? t('clearing') : t('clear_do')}
          </Button>
          <Button type="button" size="sm" variant="ghost" onClick={() => setClearing(null)} disabled={busy !== null}>
            {t('discard')}
          </Button>
        </div>
      )}
      {comparison && !pending && <ComparisonTable comparison={comparison} label={strategyLabel} onUse={setPending} onClose={() => setComparison(null)} />}
      {pending && (
        <div className={page.stack} data-product-assembly-pending={pending.fresh ? 'fresh' : 'add'}>
          <span className={page.small}>
            {t(pending.fresh ? 'pending_fresh' : 'pending', { strategy: strategyLabel(pending.strategy) })}
          </span>
          {pending.items.map((p) => (
            <span key={p.gear} className={page.row} data-product-assembly-proposal={p.gear}>
              <Badge variant="info">{p.gear}</Badge>
              {pending.kept.includes(p.gear) && (
                <span className={`${page.small} ${page.muted}`} data-product-assembly-kept={p.gear}>
                  {t('fresh_kept')}
                </span>
              )}
              <span className={`${page.small} ${page.muted}`}>{p.answers.join(', ')}</span>
            </span>
          ))}
          {leftOut(pending.skipped, pending.fresh, pending.weak)}
          {pending.removed.map((gear) => (
            <span key={gear} className={`${page.small} ${page.error}`} data-product-assembly-removed={gear}>
              {t('fresh_removes', { gear })}
            </span>
          ))}
          {added.map((c) => (
            <span key={c.gear} className={`${page.small} ${page.muted}`} data-product-assembly-change={c.gear}>
              {t('completion_adds', { gear: c.gear, reason: c.reason })}
            </span>
          ))}
          {needs.map((c) => (
            <span key={c.gear} className={`${page.small} ${page.error}`} data-product-assembly-needs={c.gear}>
              {t('completion_needs', { gear: c.gear, settings: (c.needs ?? []).join(', ') })}
            </span>
          ))}
          <span className={page.row}>
            <Button type="button" size="sm" onClick={() => void confirm()} disabled={busy !== null} data-product-assembly-confirm>
              {busy === 'confirm'
                ? t(pending.fresh ? 'replacing' : 'adding')
                : pending.fresh
                  ? t('confirm_fresh', { count: String(pending.gears.length), removed: String(pending.removed.length) })
                  : t('confirm', { count: String(pending.items.length) })}
            </Button>
            <Button type="button" size="sm" variant="ghost" onClick={() => setPending(null)} disabled={busy !== null}>
              {t('discard')}
            </Button>
          </span>
        </div>
      )}
      {note && <span className={`${page.small} ${page.muted}`}>{note}</span>}
      {skippedOnly && !pending && leftOut(skippedOnly.list, skippedOnly.fresh, false)}
      {err && <span className={`${page.small} ${page.error}`}>{err}</span>}
    </div>
  );
}
