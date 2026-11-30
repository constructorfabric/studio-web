/**
 * How Project › Product works, where the person is in it, and what to do
 * next: four steps -- assemble, check, save a revision, publish -- each with
 * the project's own state, and the three "products" the page shows (the
 * working record, the revisions Studio keeps, product.gdl in the repository).
 *
 * Open on a first visit; folded to one line after, the choice remembered per
 * browser. A step's button goes where that step is done.
 */

import { useState } from 'react';
import { Button } from '@gears-frontx/ui-kit';
import type { ProductSummary } from '../../model/product-sections';
import { useProductTranslations } from '../../i18n';
import page from '../product.module.css';

const KEY = 'studio.product.guide';

type StepState = 'done' | 'todo' | 'failed';

export interface GuideStep {
  id: 'assemble' | 'check' | 'save' | 'publish';
  state: StepState;
  /** The project's own fact, for the step's line. */
  fact: { key: string; params?: Record<string, string> };
}

/** The four steps as the summary stands; pure, for its test. */
export function guideSteps(s: ProductSummary): GuideStep[] {
  const assembled = s.gears > 0;
  const check: GuideStep = !s.preview
    ? { id: 'check', state: 'todo', fact: { key: assembled ? 'guide_check_stale' : 'guide_check_nothing' } }
    : s.preview.ok
      ? { id: 'check', state: 'done', fact: { key: 'guide_check_ok' } }
      : { id: 'check', state: 'failed', fact: { key: 'guide_check_errors', params: { count: String(s.preview.errors) } } };
  return [
    {
      id: 'assemble',
      state: assembled ? 'done' : 'todo',
      fact: assembled ? { key: 'guide_assemble_gears', params: { count: String(s.gears) } } : { key: 'guide_assemble_none' },
    },
    check,
    {
      id: 'save',
      state: s.revision !== null ? 'done' : 'todo',
      fact: s.revision !== null ? { key: 'guide_save_rev', params: { revision: String(s.revision) } } : { key: 'guide_save_none' },
    },
    {
      id: 'publish',
      state: s.saved ? 'done' : 'todo',
      fact: s.saved ? { key: 'guide_publish_done' } : { key: 'guide_publish_none' },
    },
  ];
}

function readOpen(): boolean {
  try {
    return localStorage.getItem(KEY) !== 'folded';
  } catch {
    return true;
  }
}

const MARK: Record<StepState, string> = { done: '✓', todo: '○', failed: '✕' };

export function ProductGuide({
  summary,
  onCheck,
  onSave,
}: {
  summary: ProductSummary | null;
  /** Where the product is checked: the Backend section's Check it. */
  onCheck: () => void;
  /** The strip's Save step, which saves a revision and publishes it. */
  onSave: () => void;
}) {
  const { t } = useProductTranslations();
  const [open, setOpen] = useState(readOpen);
  if (!summary) return null;
  const steps = guideSteps(summary);
  const next = steps.find((s) => s.state !== 'done');
  const toggle = () => {
    const now = !open;
    setOpen(now);
    try {
      localStorage.setItem(KEY, now ? 'open' : 'folded');
    } catch {
      // A browser that keeps nothing opens it again next time.
    }
  };
  const act = (id: GuideStep['id']) => (id === 'check' ? onCheck() : id === 'save' || id === 'publish' ? onSave() : undefined);
  return (
    <details className={`${page.card} ${page.fold}`} open={open} data-product-guide>
      <summary
        onClick={(e) => {
          e.preventDefault();
          toggle();
        }}
      >
        <b>{t('guide_title')}</b>
        <span className={`${page.small} ${page.muted}`}>
          {steps.map((s) => `${MARK[s.state]} ${t(`guide_${s.id}`)}`).join('  ·  ')}
        </span>
      </summary>
      <div className={page.stack}>
        <span className={page.small}>{t('guide_intro')}</span>
        <ol className={page.stack} style={{ margin: 0, paddingLeft: '1.25rem' }}>
          {steps.map((s) => (
            <li key={s.id} data-product-guide-step={s.id} data-state={s.state}>
              <span className={page.row}>
                <b>
                  {MARK[s.state]} {t(`guide_${s.id}`)}
                </b>
                <span className={`${page.small} ${s.state === 'failed' ? page.error : page.muted}`}>
                  {t(s.fact.key, s.fact.params)}
                </span>
                {s.id !== 'assemble' && s === next && (
                  <Button type="button" size="sm" variant="outline" onClick={() => act(s.id)} data-product-guide-go={s.id}>
                    {t(`guide_go_${s.id}`)}
                  </Button>
                )}
              </span>
              <span className={`${page.small} ${page.muted}`}>{t(`guide_${s.id}_how`)}</span>
            </li>
          ))}
        </ol>
        <span className={`${page.small} ${page.muted}`}>{t('guide_three')}</span>
      </div>
    </details>
  );
}
