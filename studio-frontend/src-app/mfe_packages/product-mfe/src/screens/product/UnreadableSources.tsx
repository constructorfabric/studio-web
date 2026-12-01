/**
 * The project's sources the engine could not read, said where the product is
 * made. A source of gears the server has not cloned is dropped from the
 * engine's catalogue without a word, and every gear it declares comes back as
 * "names a gear that is not in the catalogue" (Studio-web on the stand,
 * 2026-11-30: 42 of 48 errors, all gone once the source was synced). Read from
 * the engine's status (`unreadable`), this project's only; Sources is where a
 * source is synced.
 */

import { useEffect, useState } from 'react';
import { Button } from '@gears-frontx/ui-kit';
import type { UnreadableSource } from '../../api/types';
import { useProductTranslations } from '../../i18n';
import { openTab, useProductApi, useScope } from '../common';
import page from '../product.module.css';

/** The engine status's unreadable sources that are this project's. */
export function unreadableOf(all: readonly UnreadableSource[] | undefined, projectId: string): UnreadableSource[] {
  return (all ?? []).filter((u) => u.project_id === projectId);
}

export function UnreadableSources({ round }: { round: number }) {
  const productApi = useProductApi();
  const { projectId, bridge } = useScope();
  const { t } = useProductTranslations();
  const [items, setItems] = useState<UnreadableSource[]>([]);
  useEffect(() => {
    let live = true;
    // Inside the promise: a status that cannot be read shows nothing, never a crash.
    Promise.resolve()
      .then(() => productApi.gearboxStatus())
      .then((s) => live && setItems(unreadableOf(s.unreadable, projectId)))
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [projectId, productApi, round]);
  if (items.length === 0) return null;
  return (
    <div className={`${page.card} ${page.warnCard}`} role="alert" data-product-unreadable={items.length}>
      <b>{t('unreadable_title', { count: String(items.length) })}</b>
      {items.map((u) => (
        <span key={u.source} className={page.small} data-product-unreadable-source={u.source}>
          <code className={page.code}>{u.source}</code> — {u.reason}
        </span>
      ))}
      <span className={`${page.small} ${page.muted}`}>{t('unreadable_why')}</span>
      <span className={page.row}>
        <Button type="button" size="sm" onClick={() => openTab(bridge, 'sources')} data-product-unreadable-open>
          {t('unreadable_open')}
        </Button>
      </span>
    </div>
  );
}
