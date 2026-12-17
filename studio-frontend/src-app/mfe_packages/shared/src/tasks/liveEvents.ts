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
 * The project a run event names, when it names one: `project_id` on the event
 * or in its result. The task-run event itself carries no project today
 * (studio-backend `tasks/dispatch.rs`); only a handler that puts `project_id`
 * into its result (the gear match does) names one, so this is mostly null.
 */
export function runProjectId(event: StudioEvent): string | null {
  const payload = event.payload as
    | (Partial<StudioRunEvent> & { project_id?: unknown; result?: { project_id?: unknown } | null })
    | null;
  const id = payload?.project_id ?? payload?.result?.project_id;
  return typeof id === 'string' && id ? id : null;
}

/**
 * Studio's own housekeeping: task types whose successful ending changes
 * nothing an organization's or a project's screen shows — the retention sweep
 * of old runs (`tasks.retention_sweep`), the reap of idle sessions
 * (`session.reap`), the notice delivered after a run (`notify.deliver`).
 *
 * Named by task type, not by who queued the run: the scheduler also queues
 * work that does change a status — a scheduled `connector.graph_sync` or
 * `artifact.ingest` — and its ending is as much news as one a person asked
 * for, though `asked_by_person` is false on it. A housekeeping type missing
 * here only costs a screen one read too many; a work type wrongly here would
 * leave a status stale, so the list names only what is certainly housekeeping.
 */
export const HOUSEKEEPING_TASK_TYPES: readonly string[] = [
  'tasks.retention_sweep',
  'session.reap',
  'notify.deliver',
];

/**
 * Whether an event is the ending of a run that may have changed what an
 * organization's screens show: {@link isRunEnding}, less the successful
 * endings of Studio's housekeeping ({@link HOUSEKEEPING_TASK_TYPES}). A run
 * the scheduler queued for real work (a scheduled sync) still counts:
 * `asked_by_person` says who is waiting for the ending (the shell's bell,
 * `completedRunOf`), not whether it changed anything. A failed or cancelled
 * run is always news (the Overview counts failed runs of every type). The
 * channel is the organization's own already (the shell holds one stream per
 * organization on screen), so no other organization's run arrives here.
 */
export function isWorkRunEnding(event: StudioEvent): event is StudioEvent<StudioRunEvent> {
  if (!isRunEnding(event)) return false;
  const payload = event.payload as Partial<StudioRunEvent> | null;
  if (payload?.state !== 'succeeded') return true;
  return !HOUSEKEEPING_TASK_TYPES.includes(payload.task_type ?? '');
}

/**
 * A matcher for the endings that may have moved one project's status: a
 * {@link isWorkRunEnding} that names this project, or names none. Today
 * almost every run names none ({@link runProjectId}), so in practice a
 * project's screen reads again on any work run ending in the organization;
 * only an ending that names another project is skipped. Do not rely on it for
 * a per-project refresh until the run event carries its project.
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
