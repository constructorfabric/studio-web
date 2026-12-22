/**
 * The Components kit's section of Objects (the shell's `admin.objects.content`
 * slot): the prototype's `ObjectTypes` (`object-types.tsx`) carried over
 * (ADR-0069) — every type the graph holds for this organization, and which of
 * them are components. Tick one and it becomes a component (the Components
 * page lists its nodes); untick it and it leaves. The nodes are untouched
 * either way: a mark is an opinion about a type.
 *
 * The Objects screen draws its title and the anchor; this kit draws the rest,
 * so the screen names no kit and shows none of it where the kit is not
 * installed. The counts come after the list, and a count nothing took stays a
 * dash — never a zero. The list is `ObjectTypesGrid`, on the kit's DataGrid.
 */

import { useCallback, useEffect, useMemo, useState } from 'react';
import { apiRegistry } from '@gears-frontx/react';
import { Badge, Card, CardContent } from '@gears-frontx/ui-kit';
import { useHostChrome, useOrganizationId, type ScreenText } from '@constructor-studio/mfe-shared';
import { GridFailed } from '@constructor-studio/mfe-shared/grid';
import { ComponentsApiService } from '../../api/ComponentsApiService';
import type { CatalogType, TypeCount } from '../../api/types';
import { LENSES, inLens, shortName, titleize, type Lens } from '../../model/object-types';
import { useObjectTypesTranslations } from '../../i18n';
import { errText } from '../components/common';
import { ObjectTypesGrid } from './ObjectTypesGrid';
import styles from './ObjectTypes.module.css';

export function ObjectTypes() {
  const { containerRef, dataTheme, language } = useHostChrome();
  const { t, loading } = useObjectTypesTranslations();
  // The screen asks for an organization itself; with none in scope, nothing is drawn here.
  const orgId = useOrganizationId();
  return (
    <div ref={containerRef} className={styles.root} data-theme={dataTheme} data-object-types-root>
      {!loading && orgId && <Types key={orgId} orgId={orgId} t={t} language={language} />}
    </div>
  );
}

function Types({ orgId, t, language }: { orgId: string; t: ScreenText; language: string }) {
  const api = apiRegistry.getService(ComponentsApiService);
  const [types, setTypes] = useState<CatalogType[] | null>(null);
  // `gts_id -> title`, from the types-registry: the catalogue of meaning (ADR-0013).
  const [titles, setTitles] = useState<Record<string, string>>({});
  const [objectCounts, setObjectCounts] = useState<Record<string, TypeCount> | null>(null);
  /** Why the types could not be read; a failed toggle is `err`, above the list. */
  const [readError, setReadError] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [tick, setTick] = useState(0);

  useEffect(() => {
    let live = true;
    api
      .catalogTypes({ orgId })
      .fetch({ staleTime: 0 })
      .then(
        ({ types: list }) => {
          if (!live) return;
          setTypes(list ?? []);
          setReadError(null);
        },
        (e: unknown) => {
          if (!live) return;
          setReadError(errText(e));
          setTypes([]);
        }
      );
    return () => {
      live = false;
    };
  }, [api, orgId, tick]);

  useEffect(() => {
    let live = true;
    api
      .typeCounts({ orgId })
      .fetch({ staleTime: 0 })
      .then(
        ({ counts }) => {
          if (!live) return;
          const next: Record<string, TypeCount> = {};
          for (const c of counts ?? []) next[c.leaf_id] = c;
          setObjectCounts(next);
        },
        // A count that cannot be taken leaves the column blank: zero would be a claim nothing checked.
        () => live && setObjectCounts(null)
      );
    return () => {
      live = false;
    };
  }, [api, orgId]);

  useEffect(() => {
    let live = true;
    api.gtsTypeTitles.fetch({ staleTime: 0 }).then(
      ({ entities }) => {
        if (!live) return;
        const next: Record<string, string> = {};
        for (const e of entities ?? []) {
          const title = e.content?.title?.trim();
          if (title) next[e.gts_id] = title;
        }
        setTitles(next);
      },
      // A registry that will not answer costs the names, not the page.
      () => live && setTitles({})
    );
    return () => {
      live = false;
    };
  }, [api]);

  const nameOf = useCallback(
    (ct: CatalogType) => titles[ct.leaf_id] ?? titles[ct.type_id] ?? titleize(shortName(ct.leaf_id)),
    [titles]
  );

  const toggle = useCallback(
    async (ct: CatalogType) => {
      setBusy(ct.leaf_id);
      setErr(null);
      try {
        await api.setTypeComponent(orgId, ct.leaf_id).fetch({ component: !ct.component });
        // The server prunes a mark that agrees with what the tenant inherits: read it back.
        setTick((n) => n + 1);
      } catch (e) {
        setErr(errText(e));
      } finally {
        setBusy(null);
      }
    },
    [api, orgId]
  );
  const onToggle = useCallback((ct: CatalogType) => void toggle(ct), [toggle]);

  const counts = useMemo(() => {
    const all = types ?? [];
    return Object.fromEntries(LENSES.map((l) => [l, all.filter((ct) => inLens(ct, l)).length])) as Record<Lens, number>;
  }, [types]);

  return (
    <>
      {types !== null && (
        <div className={styles.chips} data-object-types-status>
          <span className={styles.sub}>{t.count('types', counts.all)}</span>
          <Badge variant={counts.components > 0 ? 'success' : 'secondary'}>{t.count('components', counts.components)}</Badge>
        </div>
      )}
      <div className={styles.about}>
        <p>{t('about')}</p>
        <p>{t('about_counts')}</p>
      </div>

      {err && (
        <p role="alert" className={styles.error}>
          {err}
        </p>
      )}

      <Card data-objects>
        <CardContent className={styles.cardBody}>
          {types === null ? (
            <p className={styles.muted}>{t('reading')}</p>
          ) : readError ? (
            <GridFailed message={readError} retry={t('retry')} onRetry={() => setTick((n) => n + 1)} />
          ) : (
            <ObjectTypesGrid
              types={types}
              counts={counts}
              t={t}
              language={language}
              busy={busy}
              objectCounts={objectCounts}
              nameOf={nameOf}
              onToggle={onToggle}
            />
          )}
        </CardContent>
      </Card>
    </>
  );
}
