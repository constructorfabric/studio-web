/**
 * One section of Project › Overview's sidebar (the `project.overview.side`
 * slot, and the screen's own About and Repositories): a small heading, an
 * optional link to the tab it summarises, and a thin rule above it, as a
 * repository home page's sidebar draws About, Releases or Languages. Every
 * block in the sidebar draws itself with this, so a kit's section and the
 * shell's read as one column although each sits in its own shadow root.
 */

import React, { useId } from 'react';
import styles from './OverviewSideSection.module.css';

export interface OverviewSideSectionProps {
  title: string;
  /** A link to the tab the section summarises, e.g. "Releases" opening /releases. */
  link?: { label: string; onOpen: () => void } | null;
  /** The first section of the column draws no rule above it. */
  first?: boolean;
  children: React.ReactNode;
  /** Data attributes for tests and for the page's own hooks. */
  [data: `data-${string}`]: string | boolean | undefined;
}

export function OverviewSideSection({ title, link, first = false, children, ...data }: OverviewSideSectionProps) {
  const id = useId();
  return (
    <section className={first ? `${styles.section} ${styles.first}` : styles.section} aria-labelledby={id} {...data}>
      <div className={styles.head}>
        <h2 id={id} className={styles.title}>
          {title}
        </h2>
        {link && (
          <button type="button" className={styles.link} onClick={link.onOpen}>
            {link.label}
          </button>
        )}
      </div>
      {children}
    </section>
  );
}

/** A muted line in a side section: "Not synced yet", "Nobody on the team yet". */
export function OverviewSideNote({ children, ...data }: { children: React.ReactNode; [data: `data-${string}`]: string | boolean | undefined }) {
  return (
    <p className={styles.note} {...data}>
      {children}
    </p>
  );
}

/** The classes a side section's body may use for its rows (name, then a muted detail). */
export const overviewSideClasses = {
  list: styles.list,
  row: styles.row,
  name: styles.name,
  detail: styles.detail,
} as const;
