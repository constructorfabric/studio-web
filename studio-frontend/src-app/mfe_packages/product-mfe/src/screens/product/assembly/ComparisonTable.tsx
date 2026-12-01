/**
 * Each strategy's product from scratch beside the saved one: one row a gear,
 * one column a product (now, then each strategy). Folded to one line that
 * counts each product; open, it shows the rows where they differ (all of
 * them on request) in a box of its own height, so seventy gears do not
 * stretch the page; under each strategy's column, how far it
 * is from now and "Use this", which opens the same confirmation as
 * "Propose from scratch" -- nothing is replaced until the person confirms.
 */

import { useState } from "react";
import { Button } from "@gears-frontx/ui-kit";
import { useAssemblyTranslations } from "../../../i18n";
import type { StrategyId, StrategyUsed } from "../../../model/assembly";
import page from "../../product.module.css";
import styles from "./Comparison.module.css";

export interface ComparedProduct {
  gears: string[];
  removed: string[];
}

export interface ComparisonView<P extends ComparedProduct> {
  /** `weak`: the strategy had no strong candidate, so its column is built
   *  from the weak ones (no contract, declaration or confirmation). */
  columns: { strategy: StrategyId; pending?: P; note?: string; weak?: boolean }[];
  saved: string[];
  key: (gear: string) => string;
}

/** The rows: every gear any product has, by one name, those that differ first. */
export function comparisonRows<P extends ComparedProduct>(
  c: ComparisonView<P>,
): { gear: string; has: boolean[]; differs: boolean }[] {
  const sets = [
    c.saved,
    ...c.columns.filter((col) => col.pending).map((col) => col.pending!.gears),
  ].map((gears) => new Set(gears.map(c.key)));
  const all = [...new Set(sets.flatMap((s) => [...s]))];
  return all
    .map((gear) => {
      const has = sets.map((s) => s.has(gear));
      return { gear, has, differs: has.some((h) => h !== has[0]) };
    })
    .sort(
      (x, y) =>
        Number(y.differs) - Number(x.differs) || x.gear.localeCompare(y.gear),
    );
}

export function ComparisonTable<P extends ComparedProduct>({
  comparison,
  label,
  onUse,
  onClose,
}: {
  comparison: ComparisonView<P>;
  label: (s: StrategyUsed) => string;
  onUse: (p: P) => void;
  onClose: () => void;
}) {
  const { t } = useAssemblyTranslations();
  const [all, setAll] = useState(false);
  const shown = comparison.columns.filter((c) => c.pending);
  const rows = comparisonRows(comparison);
  const differing = rows.filter((r) => r.differs);
  const visible = all ? rows : differing;
  const now = new Set(comparison.saved.map(comparison.key));
  return (
    <details className={styles.box} open data-product-assembly-comparison>
      <summary className={styles.summary}>
        <b>{t("compare_title")}</b>
        <span className={page.muted}>
          {[
            t("compare_count", {
              name: t("compare_now"),
              count: String(comparison.saved.length),
            }),
            ...shown.map((c) =>
              t("compare_count", {
                name: label(c.strategy),
                count: String(c.pending!.gears.length),
              }),
            ),
          ].join(" · ")}
        </span>
        <Button
          type="button"
          size="sm"
          variant="ghost"
          onClick={(e) => {
            e.preventDefault();
            onClose();
          }}
          data-product-assembly-compare-close
        >
          {t("compare_close")}
        </Button>
      </summary>
      <div className={styles.body}>
        <span className={`${page.small} ${page.muted}`}>
          {t("compare_intro")}
        </span>
        {comparison.columns
          .filter((c) => !c.pending)
          .map((c) => (
            <span
              key={c.strategy}
              className={`${page.small} ${page.muted}`}
              data-product-assembly-compare-note={c.strategy}
            >
              {t("compare_none", {
                strategy: label(c.strategy),
                reason: c.note ?? "",
              })}
            </span>
          ))}
        {shown
          .filter((c) => c.weak)
          .map((c) => (
            <span
              key={c.strategy}
              className={`${page.small} ${page.muted}`}
              data-product-assembly-compare-weak={c.strategy}
            >
              {t("compare_weak_note", { strategy: label(c.strategy) })}
            </span>
          ))}
        {shown.length > 0 && rows.length > differing.length && (
          <button
            type="button"
            className={styles.link}
            onClick={() => setAll(!all)}
            data-product-assembly-compare-all
          >
            {all
              ? t("compare_only_differing", { count: String(differing.length) })
              : t("compare_show_all", { count: String(rows.length) })}
          </button>
        )}
        {shown.length > 0 && (
          <div className={styles.scroll}>
            <table className={styles.table}>
              <thead>
                <tr>
                  <th>{t("compare_gear")}</th>
                  <th>{t("compare_now")}</th>
                  {shown.map((c) => (
                    <th key={c.strategy}>
                      {label(c.strategy)}
                      {c.weak && ` · ${t("compare_weak")}`}
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {visible.map((r) => (
                  <tr
                    key={r.gear}
                    className={r.differs ? styles.differs : undefined}
                    data-compare-row={r.gear}
                    data-differs={r.differs || undefined}
                  >
                    <td>{r.gear}</td>
                    {r.has.map((h, i) => (
                      <td key={i} className={h ? undefined : styles.no}>
                        {h ? "●" : "–"}
                      </td>
                    ))}
                  </tr>
                ))}
              </tbody>
              <tfoot>
                <tr>
                  <td className={`${page.small} ${page.muted}`}>
                    {t("compare_total")}
                  </td>
                  <td className={page.small}>{comparison.saved.length}</td>
                  {shown.map((c) => {
                    const p = c.pending!;
                    const added = p.gears.filter(
                      (g) => !now.has(comparison.key(g)),
                    ).length;
                    return (
                      <td key={c.strategy} className={page.small}>
                        <div>
                          {t("compare_delta", {
                            count: String(p.gears.length),
                            added: String(added),
                            removed: String(p.removed.length),
                          })}
                        </div>
                        <Button
                          type="button"
                          size="sm"
                          variant="outline"
                          onClick={() => onUse(p)}
                          data-product-assembly-use={c.strategy}
                        >
                          {t("compare_use")}
                        </Button>
                      </td>
                    );
                  })}
                </tr>
              </tfoot>
            </table>
          </div>
        )}
      </div>
    </details>
  );
}
