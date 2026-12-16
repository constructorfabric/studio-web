/**
 * The shell's live channel, read from inside a micro-frontend.
 *
 * The shell holds ONE `studio-events` subscription for the signed-in person
 * and relays every frame through the shared property
 * `STUDIO_SHARED_PROPERTY_LIVE_EVENT` (docs/studio-events.md, "The shell's
 * channel"). A screen that only needs "something changed, read again" uses
 * {@link useStudioEventRefresh} instead of opening a stream of its own: one
 * connection per tab, however many screens listen — the prototype learned
 * that a stream per widget took all six of the browser's connections.
 *
 * Declare the property in the entry's `requiredProperties` to read it.
 */

import { useEffect, useRef } from 'react';
import { useSharedProperty, type ChildMfeBridge } from '@gears-frontx/react';
import { STUDIO_SHARED_PROPERTY_LIVE_EVENT } from '../host/hostProperties';
import type { StudioEvent, StudioRunEvent } from './StudioEventsApiService';

/** How long a burst of events is gathered into one refresh. */
export const LIVE_REFRESH_DELAY_MS = 300;

/** Whether a value is an event as the channel carries it. */
export function isStudioEvent(value: unknown): value is StudioEvent {
  if (typeof value !== 'object' || value === null) return false;
  const event = value as Partial<StudioEvent>;
  return (
    typeof event.seq === 'number' &&
    typeof event.kind === 'string' &&
    typeof event.subject_type === 'string' &&
    typeof event.subject_id === 'string'
  );
}

/** Whether an event is a transition of a `studio-tasks` run. */
export function isRunEvent(event: StudioEvent): event is StudioEvent<StudioRunEvent> {
  return event.subject_type === 'task_run';
}

/**
 * Whether an event is a run's ending — succeeded, failed or cancelled: what
 * changes a status a screen shows (a sync that read the sources, a build),
 * where a run's every progress report would only make the screen read again
 * for nothing.
 */
export function isRunEnding(event: StudioEvent): event is StudioEvent<StudioRunEvent> {
  if (!isRunEvent(event)) return false;
  const state = (event.payload as Partial<StudioRunEvent> | null)?.state;
  return state === 'succeeded' || state === 'failed' || state === 'cancelled';
}

/**
 * Whether an event is a run's transition (queued, running, an ending) rather
 * than one of its progress reports (`task.progress`): what changes which runs
 * a list holds and in what state, where a progress report only moves a phase
 * line. A run that reports several times a second would otherwise make a
 * list read again every few hundred milliseconds.
 */
export function isRunTransition(event: StudioEvent): event is StudioEvent<StudioRunEvent> {
  return isRunEvent(event) && event.kind !== 'task.progress';
}

/**
 * Studio's housekeeping: runs whose successful ending changes no
 * organization's or project's status — a notice delivered (queued after every
 * run a person asked for, so it would double each refresh), the retention
 * sweep, the reap of idle sessions, the image and preview sweeps, the
 * components catalogue's registry refresh. A type not named here counts as
 * work; a failed or cancelled housekeeping run counts too (the Overview
 * counts failed runs of every type).
 *
 * The ids are the backend's task types, by constant: `notify::handler::
 * TASK_TYPE`, `tasks::sweep::TASK_TYPE`, `studio_session::reap_task::
 * TASK_TYPE`, `environments::image_tasks::SWEEP_TASK_TYPE`,
 * `environments::preview::SWEEP_TASK_TYPE`, `components_catalog::
 * registry_task::TASK_TYPE`. A rename there must be made here too.
 * `catalog.sync` is not here: a person queues it for a project's catalogue.
 */
const HOUSEKEEPING_TASK_TYPES: ReadonlySet<string> = new Set([
  'notify.deliver',
  'tasks.retention_sweep',
  'session.reap',
  'environments.image_sweep',
  'environments.previews.sweep',
  'catalog.registry',
]);

/** The project a run event names, when it names one (`project_id`, on the event or in its result). */
export function runProjectId(event: StudioEvent): string | null {
  const payload = event.payload as
    | (Partial<StudioRunEvent> & { project_id?: unknown; result?: { project_id?: unknown } | null })
    | null;
  const id = payload?.project_id ?? payload?.result?.project_id;
  return typeof id === 'string' && id ? id : null;
}

/**
 * Whether an event is the ending of a run that may have changed what an
 * organization's screens show: {@link isRunEnding}, less the successful
 * endings of Studio's housekeeping. The channel is the organization's own already (the shell
 * holds one stream per organization on screen), so no other organization's
 * run arrives here.
 */
export function isWorkRunEnding(event: StudioEvent): event is StudioEvent<StudioRunEvent> {
  if (!isRunEnding(event)) return false;
  const payload = event.payload as Partial<StudioRunEvent> | null;
  // A failure is always news: the Overview counts failed runs of every type.
  if (payload?.state !== 'succeeded') return true;
  const type = payload?.task_type;
  return !(type && HOUSEKEEPING_TASK_TYPES.has(type));
}

/**
 * A matcher for the endings that may have moved one project's status: a
 * {@link isWorkRunEnding} that names this project, or names none (a run
 * event carries no project of its own today, so one that says nothing may be
 * this project's). An ending that names another project is not news here.
 */
export function isRunEndingFor(projectId: string): (event: StudioEvent) => boolean {
  return (event) => {
    if (!isWorkRunEnding(event)) return false;
    const project = runProjectId(event);
    return project === null || project === projectId;
  };
}

/**
 * A matcher for domain changes (ADR-0066, the prototype's `useDomainRefresh`):
 * objects of one of `types` were written, deleted or related
 * (`domain.objects_changed`), or — with `model` — the model itself changed
 * (`domain.model_changed`). Events are prompts, not data: read again.
 */
export function domainChanged(
  types: readonly string[],
  { model = false }: { model?: boolean } = {}
): (event: StudioEvent) => boolean {
  return (event) => {
    if (event.kind === 'domain.model_changed') return model;
    if (event.kind !== 'domain.objects_changed') return false;
    const entity = (event.payload as { entity?: string } | null)?.entity ?? event.subject_id;
    return types.includes(entity);
  };
}

/** The newest event the shell relayed, or `null` before the first one (or outside the shell). */
export function useLiveStudioEvent(options?: { bridge?: ChildMfeBridge }): StudioEvent | null {
  const value = useSharedProperty<unknown>(STUDIO_SHARED_PROPERTY_LIVE_EVENT, options);
  return isStudioEvent(value) ? value : null;
}

/**
 * Calls `refresh` after an event `matches` arrives — a burst gathered into one
 * call, `delayMs` after its first event. The event that was already there when
 * the screen mounted is not news and refreshes nothing.
 *
 * A gathered refresh is not restarted by the events behind it: a run that
 * reports progress several times a second still refreshes the list every
 * `delayMs`, rather than never.
 */
export function useStudioEventRefresh(
  matches: (event: StudioEvent) => boolean,
  refresh: () => void,
  options: { bridge?: ChildMfeBridge; delayMs?: number } = {}
): void {
  const { bridge, delayMs = LIVE_REFRESH_DELAY_MS } = options;
  const event = useLiveStudioEvent(bridge ? { bridge } : undefined);
  // The newest seq handled; what was there at mount counts as handled.
  const handled = useRef(event?.seq ?? 0);
  const pending = useRef<ReturnType<typeof setTimeout> | null>(null);
  const latest = useRef({ matches, refresh });

  useEffect(() => {
    latest.current = { matches, refresh };
  });

  useEffect(() => {
    // `null` after an event: the shell switched to another organization's
    // stream, whose seq starts over — whatever comes next is news.
    if (!event) {
      handled.current = 0;
      return;
    }
    if (event.seq <= handled.current) return;
    handled.current = event.seq;
    if (!latest.current.matches(event) || pending.current) return;
    pending.current = setTimeout(() => {
      pending.current = null;
      latest.current.refresh();
    }, delayMs);
  }, [event, delayMs]);

  useEffect(
    () => () => {
      if (pending.current) clearTimeout(pending.current);
      pending.current = null;
    },
    []
  );
}
