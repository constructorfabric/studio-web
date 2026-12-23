/**
 * What the Gears matcher kit's screens share: where Gear match is mounted (the
 * project, its workspace and organization, the bridge), the gear's own words
 * for a refusal, and the prototype's small UI pieces (`ui-standard.tsx`:
 * StatusChip, EmptyState, the row of tabs) drawn with the UI kit.
 *
 * Copied from the Project product kit's `src/screens/common.tsx`
 * (kits/project-product/mfe), where these screens were drawn until they
 * became this kit's own MFE: a kit's MFE imports nothing of another kit's.
 * Only what these screens use; change the two together where they still
 * agree.
 */

import React, { createContext, useContext, useMemo, type ReactNode } from 'react';
import type { ChildMfeBridge } from '@gears-frontx/react';
import {
  Badge,
  Button,
  Empty,
  EmptyActions,
  EmptyDescription,
  EmptyHeader,
  EmptyTitle,
} from '@gears-frontx/ui-kit';
import { errorMessage, refusalText } from '@constructor-studio/mfe-shared';
import { matcherApiFor, type MatcherApi } from '../api/client';
import styles from './page.module.css';

/** The gear's own words for a refusal, else the error's message (the prototype's `errText`). */
export const errText = (e: unknown): string => refusalText(e) ?? errorMessage(e);

/** Where a screen is mounted. */
export interface Scope {
  projectId: string;
  workspaceId: string | null;
  /** The organization on screen; null when the shell has not said. */
  orgId: string | null;
  /** The screen's language, for dates. */
  language: string;
  bridge: ChildMfeBridge;
  /** Where dialogs portal: inside the themed shadow root. */
  container: React.RefObject<HTMLDivElement | null>;
}

export const ScopeContext = createContext<Scope | null>(null);

export function useScope(): Scope {
  const scope = useContext(ScopeContext);
  if (!scope) throw new Error('useScope outside the Gears matcher kit');
  return scope;
}

/**
 * The kit's calls, naming the organization of this screen's scope: the shell's
 * context reaches every request through here, not through state kept in a
 * module, so a switch of organization never sends one under the one before.
 */
export function useMatcherApi(): MatcherApi {
  const { orgId } = useScope();
  return useMemo(() => matcherApiFor(orgId), [orgId]);
}

/** The prototype's six tones. */
export type Tone = 'ok' | 'warn' | 'danger' | 'info' | 'neutral' | 'running';

const VARIANT: Record<Tone, 'success' | 'warning' | 'danger' | 'info' | 'secondary'> = {
  ok: 'success',
  warn: 'warning',
  danger: 'danger',
  info: 'info',
  neutral: 'secondary',
  running: 'info',
};

/** A state as a pill (the prototype's StatusChip); a button when it does something. */
export function StatusChip({
  tone = 'neutral',
  onClick,
  title,
  children,
  ...rest
}: {
  tone?: Tone;
  onClick?: () => void;
  title?: string;
  children: ReactNode;
} & Record<`data-${string}`, string | undefined>) {
  const badge = (
    <Badge variant={VARIANT[tone]} dot={tone === 'running'} title={onClick ? undefined : title} {...(onClick ? {} : rest)}>
      {children}
    </Badge>
  );
  if (!onClick) return badge;
  return (
    <button type="button" className={styles.chipButton} onClick={onClick} title={title} {...rest}>
      {badge}
    </button>
  );
}

/** Nothing here yet, and what to do about it (the prototype's EmptyState). */
export function EmptyState({ title, body, action }: { title: ReactNode; body?: ReactNode; action?: ReactNode }) {
  return (
    <Empty>
      <EmptyHeader>
        <EmptyTitle>{title}</EmptyTitle>
        {body && <EmptyDescription>{body}</EmptyDescription>}
      </EmptyHeader>
      {action && <EmptyActions>{action}</EmptyActions>}
    </Empty>
  );
}

/** A row of tabs: one is on (the prototype's `.doc-views`). */
export function Segmented<T extends string>({
  items,
  value,
  onChange,
  label,
  dataAttr,
}: {
  items: { id: T; label: ReactNode; title?: string; state?: string; dot?: Tone; disabled?: boolean }[];
  value: T;
  onChange: (id: T) => void;
  label: string;
  /** The data attribute each tab carries its id in, for tests and probes. */
  dataAttr?: string;
}) {
  return (
    <div className={styles.tabs} role="tablist" aria-label={label}>
      {items.map((it) => (
        <Button
          key={it.id}
          type="button"
          role="tab"
          size="sm"
          variant={value === it.id ? 'secondary' : 'ghost'}
          aria-selected={value === it.id}
          disabled={it.disabled}
          title={it.title}
          onClick={() => onChange(it.id)}
          {...(dataAttr ? { [dataAttr]: it.id } : {})}
          data-flow-state={it.state}
        >
          {it.dot && <span className={`${styles.dot} ${styles[`dot_${it.dot}`]}`} aria-hidden />}
          {it.label}
        </Button>
      ))}
    </div>
  );
}
