// @cpt-flow:cpt-studiofrontend-flow-editor-session-open:p1
// @cpt-flow:cpt-studiofrontend-flow-editor-session-retry:p1
// @cpt-algo:cpt-studiofrontend-algo-editor-session-launch:p1
// @cpt-algo:cpt-studiofrontend-algo-editor-session-wait:p1
// @cpt-dod:cpt-studiofrontend-dod-editor-session-reuse-or-launch:p1
// @cpt-dod:cpt-studiofrontend-dod-editor-session-ready:p1
// @cpt-dod:cpt-studiofrontend-dod-editor-session-retry:p1
// @cpt-dod:cpt-studiofrontend-dod-editor-session-switch:p1
// @cpt-dod:cpt-studiofrontend-dod-editor-session-address:p1
// @cpt-flow:cpt-studiofrontend-flow-editor-bridge-open:p1
// @cpt-dod:cpt-studiofrontend-dod-editor-bridge-answer:p1
// @cpt-dod:cpt-studiofrontend-dod-editor-bridge-init:p1
// @cpt-dod:cpt-studiofrontend-dod-editor-bridge-theme:p1
// @cpt-dod:cpt-studiofrontend-dod-editor-bridge-file:p1
// @cpt-dod:cpt-studiofrontend-dod-editor-bridge-component:p1

import { chooseSize, cancelSizeChoice } from '@/app/mfe/sessionSizeChoice';
import { apiRegistry, eventBus, type AuthSession, type FrontXApp } from '@gears-frontx/react';
import {
  AccountsApiService,
  ConnectorsApiService,
  PROJECT_CONFIG_TYPE,
  StudioEventsApiService,
  isEditorFrameUrlProperty,
  StudioTasksApiService,
  checkoutDirectory,
  createRunFollower,
  errorMessage,
  isNotFound,
  parseProblemDetails,
  readCursor,
  refusalReason,
  sessionSources,
  type ProjectConfig,
  type ProjectSource,
  type SessionSource,
  type StudioArtifact,
  type StudioRun,
  type StudioRunState,
} from '@constructor-studio/mfe-shared';
import { StudioSessionApiService, type StudioSession } from '@/app/api';
import { ideRefusedHere } from '@/app/config/constructBrowser';
import { env } from '@/app/config/env';
import { shellPort } from '@/app/ports/shellPorts';
import type { EditorChannel, EditorOpen, EditorRuntime, EditorTheme } from '@/app/ports/editorPort';
import { liveChannel } from '@/app/live/liveChannel';
import type { FrameHook } from '@/app/mfe/MfeHandlerIframe';
import { publishFrameUrl } from '@/app/mfe/sharedContext';
import type { ArtifactAddress } from '@/app/mfe/screenLevels';
import { readAppContext } from '@/app/slices/appContextSlice';
import { readSessionProfile } from '@/app/slices/appSessionSlice';
import { DEFAULT_THEME_ID } from '@/app/themes/default';
import { LIGHT_THEME_ID } from '@/app/themes/light';
import {
  editorSessionClones,
  editorSessionFailed,
  editorSessionLaunching,
  editorSessionReady,
  editorSessionReloaded,
  editorSessionReset,
  editorSessionRuntime,
  editorSessionShown,
  editorSessionStage,
  readEditorSession,
  type EditorLaunchStage,
  type EditorSessionFailure,
} from '@/app/slices/editorSessionSlice';
import { launchStageOf } from '@/app/mfe/editorLaunchSteps';

const POLL_INTERVAL_MS = 2_000;
/** How often the sources' clone status is read again while the session clones them and the loader shows it. */
const CLONE_POLL_MS = 5_000;
const RECORD_DEADLINE_MS = 3 * 60_000;
/** Consecutive reads of the run or the record that may fail (not 404) before the wait ends: ten seconds of 401, 403 or 5xx. */
const MAX_READ_FAILURES = 5;
/**
 * How long the IDE may stay silent after its frame loaded before the frame is
 * drawn again, once per launch, on a session asked for anew.
 *
 * Counted from the frame's own `load`, never from the address: the event
 * comes once the frame's document and its synchronous scripts are in, Theia's
 * bundle among them (21 MB, 5.8 MB gzipped, revalidated on every load). On a
 * slow link that alone took up to ~50 s; once it is in, the IDE's plugins
 * start 3–8 s later and it answers. A frame that has not loaded is still
 * downloading, and drawing it again would throw that progress away. A frame
 * still silent this long after its load sits on a session that went away
 * under it (a launch that reused one being stopped) or on a load the bridge
 * missed. The relaunch is the same idempotent `POST`: a live session comes
 * back as it is, a gone one is started again with a fresh address. A session
 * found gone under a frame that loaded is not waited on (`checkSessionUnder`).
 */
const RELOAD_AFTER_LOAD_MS = 30_000;
/**
 * How long the IDE may stay silent after its frame's latest load before it
 * fails as unanswered. The backend calls a session ready when its gate takes a
 * connection, which is before Theia is serving: the gate's splash, refreshing
 * itself every two seconds, is a load too, and the next one may be the IDE.
 */
const ANSWER_DEADLINE_MS = 2 * 60_000;
/**
 * The longest the IDE in one frame may stay silent, loaded or not, from when
 * the wait on it began: the frame made, its address published again, or the
 * IDE in it reloading. It ends the wait on a frame that never loads, and on
 * one that keeps loading without an answer (the gate's splash over a Theia that
 * never binds its port), while giving a slow link its time.
 */
const FRAME_DEADLINE_MS = 5 * 60_000;

/**
 * The frame the editor's bridge attaches to: the one whose address is the
 * editor's frame-url property, which this shell publishes, under its id or the
 * one it had before (a kit bundle built before it). The shell names the
 * property, its own port, and not the kit whose entry declares it (ADR-0079).
 */
export const isEditorFrame = (entry: { urlProperty?: string }): boolean => isEditorFrameUrlProperty(entry.urlProperty);

/** The portal's light themes; the IDE has one light theme, and every other portal theme is dark there. */
const LIGHT_THEMES: ReadonlySet<string> = new Set([DEFAULT_THEME_ID, LIGHT_THEME_ID]);

export interface EditorScope {
  projectId: string | null;
  orgId: string | null;
  editor: boolean;
  /**
   * Whether this Studio has an editor screen at all (a kit declares one): a
   * project opened elsewhere then starts its session in the background, so
   * Open IDE finds it up. Left out: no background start.
   */
  ide?: boolean;
  /** What the editor shows; told to the IDE when its kind is one the editor opens. */
  artifact: StudioArtifact | null;
  /**
   * The kinds the editor opens and how the IDE addresses each, as the editor's
   * kit declares them (`presentation.opens`, ADR-0079); empty off the editor.
   */
  opens: ReadonlyMap<string, ArtifactAddress>;
}

export interface EditorSession {
  sync(scope: EditorScope): void;
  retry(): void;
  /** A fresh frame on the same session: the IDE reloads, the session keeps running. */
  reload(): void;
  /** Stops the project's session (DELETE) and releases what it holds; Try again starts a new one. */
  stop(): Promise<void>;
  /** `MfeHandlerIframe`'s `onFrame`: attaches the bridge to the editor's frame. */
  frame: FrameHook;
}

type Outcome = { ready: true } | { ready: false; failure: EditorSessionFailure };
type Launched = { ready: true; url: string; sessionId: string } | { ready: false; failure: EditorSessionFailure };
/** What the IDE is told to open: a file by its path, or an item with the workspace that addresses it. */
type Opened = { artifact: StudioArtifact; workspaceId?: string };

const sleep = (ms: number): Promise<void> => new Promise((resolve) => setTimeout(resolve, ms));

function runOutcome(state: StudioRunState, error: string | null | undefined): Outcome | null {
  if (state === 'succeeded') return { ready: true };
  if (state === 'failed' || state === 'cancelled') {
    return { ready: false, failure: { kind: 'run', error: error ?? null } };
  }
  return null;
}

const RUN_GONE: Outcome = { ready: false, failure: { kind: 'run', error: null } };
const UNREADABLE: Outcome = { ready: false, failure: { kind: 'read' } };

function endOf(read: StudioRun | 'gone' | null): Outcome | null {
  if (read === 'gone') return RUN_GONE;
  return read ? runOutcome(read.state, read.last_error) : null;
}


/** The backend's refusal of a browser it does not open IDEs in (`studio_session/device.rs`). */
const DEVICE_NOT_TRUSTED = 'DEVICE_NOT_TRUSTED';

function launchRefusal(error: unknown): EditorSessionFailure {
  if (isNotFound(error)) return { kind: 'unavailable' };
  if (refusalReason(error) === DEVICE_NOT_TRUSTED) return { kind: 'device' };
  return { kind: 'refused', detail: parseProblemDetails(error).detail };
}

export function createEditorSession(app: FrontXApp): EditorSession {
  const dispatch = app.store.dispatch;
  const events = () => apiRegistry.getService(StudioEventsApiService);
  const sessions = () => apiRegistry.getService(StudioSessionApiService);
  const tasks = () => apiRegistry.getService(StudioTasksApiService);

  let project: string | null = null;
  let org: string | null = null;
  /** The editor is on screen and its session was asked for; a file switch inside it asks nothing. */
  let entered = false;
  let generation = 0;
  let inFlight = false;
  /** Ends the wait in flight at once, closing its stream. */
  let stopWait: (() => void) | null = null;
  /** The project's sources as last read: where each repository is checked out. */
  let projectSources: readonly ProjectSource[] = [];
  /** The file or item the editor shows, told to the IDE when it changes and to every new frame. */
  let opened: Opened | null = null;
  /** The channel to the editor's frame (the `editor.connect` port's), and whether the IDE in it has answered. */
  let bridge: EditorChannel | null = null;
  /** The IDE the live session runs, as its launch said; told to the channel of every frame. */
  let runtime: EditorRuntime | null = null;
  let answered = false;
  let answerTimer: ReturnType<typeof setTimeout> | undefined;
  let reloadTimer: ReturnType<typeof setTimeout> | undefined;
  /** This launch has drawn its frame again once already (`RELOAD_AFTER_LOAD_MS`); never twice. */
  let reloadedOnce = false;
  /** The editor's frame has loaded since it was made (its `load` event): what is left is the IDE starting. */
  let frameLoaded = false;
  /** When the wait on the editor's frame began, for `FRAME_DEADLINE_MS`. */
  let waitingSince = 0;
  let token: string | undefined;
  /** The session the frame shows, and its address: kept for Reload and Stop, never in the store. */
  let live: { sessionId: string; url: string } | null = null;

  /** `gone` for a 404; `null` for any other failure, its message kept for the one log line. */
  let lastReadError: string | null = null;
  const readRun = async (runId: string): Promise<StudioRun | 'gone' | null> => {
    try {
      return await tasks().run({ runId }).fetch({ staleTime: 0 });
    } catch (error) {
      if (isNotFound(error)) return 'gone';
      lastReadError = errorMessage(error);
      return null;
    }
  };

  const readSources = async (
    projectId: string,
    orgId: string
  ): Promise<{ repos: SessionSource[]; sources: readonly ProjectSource[] }> => {
    const [config, connections] = await Promise.all([
      apiRegistry
        .getService(AccountsApiService)
        .getTenantMetadata<ProjectConfig>({ tenantId: projectId, metadataType: PROJECT_CONFIG_TYPE })
        .fetch(),
      apiRegistry.getService(ConnectorsApiService).connections({ tenantId: orgId }).fetch(),
    ]);
    const sources = config?.value?.sources ?? [];
    return { repos: sessionSources(sources, connections.items), sources };
  };

  /** What the launch in flight does with the readiness run's phase: the loader's step. */
  let runPhase: (phase: string | null | undefined) => void = () => undefined;
  let cloneTimer: ReturnType<typeof setTimeout> | undefined;
  const stopCloneReads = (): void => {
    clearTimeout(cloneTimer);
    cloneTimer = undefined;
  };

  /**
   * The project's sources with their last clone, into the status, from the
   * kit that fills `editor.cloneStatus`; best effort: no such kit, or a
   * failed read, says nothing. Read again every few seconds while the
   * session is cloning (its container runs) and a source has no outcome yet.
   */
  const readClones = async (projectId: string, superseded: () => boolean): Promise<void> => {
    const read = shellPort('editor.cloneStatus');
    if (!read) return;
    stopCloneReads();
    try {
      const clones = await read(projectId);
      if (superseded()) return;
      dispatch(editorSessionClones(clones));
      const { phase, stage } = readEditorSession(app);
      const cloning = phase === 'launching' && (stage === 'editor' || stage === 'opening');
      if (cloning && clones.some((clone) => clone.state === 'never')) {
        cloneTimer = setTimeout(() => void readClones(projectId, superseded), CLONE_POLL_MS);
      }
    } catch (error) {
      console.warn('[editor-session] clone status unreadable:', errorMessage(error));
    }
  };

  /** The step the loader shows; a new one reads the sources' clone status again. */
  const advance = (stage: EditorLaunchStage | null, projectId: string, superseded: () => boolean): void => {
    if (!stage || superseded() || readEditorSession(app).stage === stage) return;
    dispatch(editorSessionStage(stage));
    void readClones(projectId, superseded);
  };

  /** The run on the stream from `cursor`; read every two seconds when the stream cannot answer */
  const waitForRun = (runId: string, cursor: number | null, superseded: () => boolean): Promise<Outcome | null> =>
    new Promise((resolve) => {
      let settled = false;
      const follower = createRunFollower({
        events: events(),
        tasks: tasks(),
        onRun: ({ state, error, phase }) => {
          if (!settled && !superseded()) runPhase(phase);
          answer(state, error);
        },
        onLost: (_runId, error) => settle(isNotFound(error) ? RUN_GONE : UNREADABLE),
        onReadFailed: (_runId, error, failures) => {
          // Not a deadline on the run: reads that keep failing would otherwise spin here unseen.
          if (failures === 1) console.warn('[editor-session] run unreadable:', errorMessage(error));
        },
      });
      const settle = (outcome: Outcome | null): void => {
        if (settled) return;
        settled = true;
        if (stopWait === stop) stopWait = null;
        follower.stop();
        resolve(outcome);
      };
      const stop = (): void => settle(null);
      stopWait = stop;

      const answer = (state: StudioRunState, error: string | null | undefined): void => {
        // A late event or read, after the answer or a switch, is nobody's.
        if (settled) return;
        if (superseded()) return settle(null);
        const outcome = runOutcome(state, error);
        if (outcome) settle(outcome);
      };

      follower.follow([runId], cursor);
    });

  const waitForRecord = async (sessionId: string, superseded: () => boolean): Promise<Outcome | null> => {
    const deadline = Date.now() + RECORD_DEADLINE_MS;
    let failures = 0;
    while (Date.now() < deadline) {
      await sleep(POLL_INTERVAL_MS);
      if (superseded()) return null;
      try {
        // The read itself probes the container.
        const record = await sessions().session({ sessionId }).fetch({ staleTime: 0 });
        failures = 0;
        if (record.state === 'running') return { ready: true };
        if (record.state === 'stopped') return { ready: false, failure: { kind: 'stopped' } };
      } catch (error) {
        if (isNotFound(error)) return { ready: false, failure: { kind: 'stopped' } };
        failures += 1;
        if (failures === 1) console.warn('[editor-session] session record unreadable:', errorMessage(error));
        if (failures >= MAX_READ_FAILURES) return UNREADABLE;
      }
    }
    return { ready: false, failure: { kind: 'timeout' } };
  };

  const followRun = async (
    runId: string,
    cursor: number | null,
    retrying: boolean,
    superseded: () => boolean
  ): Promise<Outcome | null> => {
    let read = await readRun(runId);
    if (read === null) console.warn('[editor-session] run unreadable before the wait:', lastReadError);
    // Try again needs this read: a run that ended is put back on the queue here, and the poll below would only report it.
    for (let failures = 1; read === null && retrying && failures < MAX_READ_FAILURES; failures += 1) {
      await sleep(POLL_INTERVAL_MS);
      if (superseded()) return null;
      read = await readRun(runId);
    }
    if (superseded()) return null;
    // Unreadable is not "not ended yet": the run may have ended before the cursor, and the stream would never say. Poll.
    if (read === null) return waitForRun(runId, null, superseded);
    if (read !== 'gone') runPhase(read.progress);
    const ended = endOf(read);
    if (!ended) return waitForRun(runId, cursor, superseded);
    if (ended.ready || !retrying || ended === RUN_GONE) return ended;

    const from = await readCursor(events(), 'editor-session');
    if (superseded()) return null;
    try {
      await tasks().retry(runId).fetch(undefined);
    } catch {
      // Refused: somebody else put it back, or it ended meanwhile. The run says which.
      const now = await readRun(runId);
      if (superseded()) return null;
      const answered = now === null ? ended : endOf(now);
      if (answered) return answered;
    }
    if (superseded()) return null;
    return waitForRun(runId, from, superseded);
  };

  const reuseOrLaunch = async (
    projectId: string,
    orgId: string,
    retrying: boolean,
    superseded: () => boolean
  ): Promise<Launched | null> => {
    // The backend would refuse this browser (`DEVICE_NOT_TRUSTED`): say so without asking it.
    if (ideRefusedHere()) return { ready: false, failure: { kind: 'device' } };
    const cursor = await readCursor(events(), 'editor-session');
    let read: Awaited<ReturnType<typeof readSources>>;
    try {
      read = await readSources(projectId, orgId);
    } catch (error) {
      // A session launched without its sources would be reused as it is.
      console.warn('[editor-session] sources unreadable:', errorMessage(error));
      return { ready: false, failure: { kind: 'sources' } };
    }
    if (superseded()) return null;
    projectSources = read.sources;
    // Beside the launch, not before it: a source that cannot be cloned is opened without, and the status says why.
    void readClones(projectId, superseded);

    let session: StudioSession;
    try {
      // @cpt-dod:cpt-studiofrontend-dod-editor-session-per-project:p1
      // The session is the project's (backend, 2026-09-29): its tenant id is the workspace id.
      const sizes = await sessions().sizes?.({ id: projectId }).fetch({ staleTime: 0 });
      if (superseded()) return null;
      const size = sizes?.items.length ? await chooseSize(sizes.items) : undefined;
      if (superseded()) return null;
      session = await sessions().launch.fetch({ workspace_id: projectId, repos: read.repos, ...(size ? { size } : {}) });
    } catch (error) {
      return { ready: false, failure: launchRefusal(error) };
    }
    if (superseded()) return null;
    runtime = session.ide ?? null;
    dispatch(editorSessionRuntime(runtime));

    const { url } = session;
    const sessionId = session.id;
    if (session.state === 'running') return { ready: true, url, sessionId };
    if (session.state !== 'starting') return { ready: false, failure: { kind: 'stopped' } };
    dispatch(editorSessionLaunching());
    advance('workspace', projectId, superseded);
    runPhase = (phase) => advance(launchStageOf(phase), projectId, superseded);
    const waited = session.ready_run_id
      ? await followRun(session.ready_run_id, cursor, retrying, superseded)
      : await waitForRecord(session.id, superseded);
    if (!waited) return null;
    return waited.ready ? { ready: true, url, sessionId } : waited;
  };

  const launch = async (projectId: string, orgId: string, retrying: boolean, reloading = false): Promise<void> => {
    if (!apiRegistry.has(StudioSessionApiService)) return;
    // A launch somebody asked for may reload its frame once again; the reload's own launch may not.
    if (!reloading) {
      reloadedOnce = false;
      if (readEditorSession(app).reloaded) dispatch(editorSessionReloaded(false));
    }
    generation += 1;
    const mine = generation;
    const superseded = (): boolean => generation !== mine;
    inFlight = true;
    // A new launch starts its steps over.
    if (readEditorSession(app).stage !== null) dispatch(editorSessionStage(null));
    // Drawn at once only when somebody is waiting on an answer; otherwise from the address on, until the IDE answers.
    if (retrying || readEditorSession(app).phase === 'failed') dispatch(editorSessionLaunching());
    try {
      const outcome = await reuseOrLaunch(projectId, orgId, retrying, superseded);
      if (!outcome || superseded()) return;
      if (outcome.ready) {
        // The kit that brings the IDE may add what its IDE reads off the
        // address (its layout on this edition); reload keeps the same address.
        const editorUrl = shellPort('editor.url');
        live = { sessionId: outcome.sessionId, url: editorUrl ? editorUrl(outcome.url, env.edition) : outcome.url };
        // The session is up: what is left is the IDE in the frame loading and answering.
        advance('opening', projectId, superseded);
        publishFrameUrl(app, live.url);
        // Up for the backend; ready once the IDE in the frame says so.
        awaitAnswer();
      } else {
        clearAnswerTimer();
        dispatch(editorSessionFailed(outcome.failure));
      }
    } catch (error) {
      // The portal's own fault — a bug, a malformed answer — not the backend giving up.
      console.error('[editor-session] launch failed:', error);
      if (!superseded()) {
        clearAnswerTimer();
        dispatch(editorSessionFailed({ kind: 'unexpected' }));
      }
    } finally {
      if (!superseded()) inFlight = false;
    }
  };

  const clearAnswerTimer = (): void => {
    clearTimeout(answerTimer);
    clearTimeout(reloadTimer);
  };

  /**
   * Once per launch: the frame is taken away, the session asked for again
   * (the launch `POST` is idempotent: a live one answers as it is, a gone one
   * starts anew with a fresh address and token), and a new frame drawn on
   * what comes back. The loader says so. Before this, a frame on a session
   * that went away under it showed "Opening" until the deadline, and a frame
   * whose first load the bridge missed was never greeted at all.
   */
  const reloadOnce = (why: string): void => {
    if (answered || inFlight || reloadedOnce || !project || !org) return;
    reloadedOnce = true;
    console.warn(`[editor-session] ${why}; opening the IDE once more`);
    dispatch(editorSessionReloaded(true));
    publishFrameUrl(app, null);
    void launch(project, org, false, true);
  };

  const armDeadline = (ms: number): void => {
    clearTimeout(answerTimer);
    answerTimer = setTimeout(() => {
      // A launch in flight speaks for itself, and waits again once it publishes.
      if (answered || inFlight) return;
      // The wait ends here: no reload after it.
      clearTimeout(reloadTimer);
      dispatch(editorSessionFailed({ kind: 'unanswered' }));
    }, ms);
  };

  /**
   * The frame has loaded: its IDE has `RELOAD_AFTER_LOAD_MS` to answer before
   * the frame is drawn again (once), and `ANSWER_DEADLINE_MS` before it fails,
   * within `FRAME_DEADLINE_MS` of the wait's start. Every load before the
   * answer starts both over.
   */
  const armAfterLoad = (): void => {
    const left = waitingSince + FRAME_DEADLINE_MS - Date.now();
    armDeadline(Math.max(0, Math.min(ANSWER_DEADLINE_MS, left)));
    clearTimeout(reloadTimer);
    if (!reloadedOnce) {
      reloadTimer = setTimeout(
        () => reloadOnce(`no answer from the IDE ${RELOAD_AFTER_LOAD_MS / 1000} s after its frame loaded`),
        RELOAD_AFTER_LOAD_MS
      );
    }
  };

  /**
   * The wait on the editor's frame starts (again) now. A frame still loading
   * is left to load, however long it takes, up to `FRAME_DEADLINE_MS`; one
   * that has loaded is waited on as from a load now.
   */
  const armAnswerTimer = (): void => {
    clearAnswerTimer();
    waitingSince = Date.now();
    if (frameLoaded) armAfterLoad();
    else armDeadline(FRAME_DEADLINE_MS);
  };

  /**
   * A frame that loaded without its IDE answering: whether its session is
   * still there. A 404 or a stopped record means the frame shows the proxy's
   * "no such IDE session" or "upstream unreachable", which no wait mends.
   */
  const checkSessionUnder = async (sessionId: string, mine: () => boolean): Promise<void> => {
    let gone = false;
    try {
      const record = await sessions().session({ sessionId }).fetch({ staleTime: 0 });
      gone = record?.state === 'stopped';
    } catch (error) {
      gone = isNotFound(error);
    }
    if (gone && mine() && !answered) reloadOnce('the session under the frame is gone');
  };

  // @cpt-begin:cpt-studiofrontend-flow-editor-bridge-open:p1:inst-3
  /** Launching until the IDE in the frame answers; the bridge keeps asking, so a late answer still wins. */
  const awaitAnswer = (): void => {
    if (answered) {
      dispatch(editorSessionReady());
      return;
    }
    dispatch(editorSessionLaunching());
    // Nobody waits on a hidden editor: coming back mounts a frame, and the frame arms its own.
    if (readEditorSession(app).shown) armAnswerTimer();
  };
  // @cpt-end:cpt-studiofrontend-flow-editor-bridge-open:p1:inst-3

  const abandon = (): void => {
    generation += 1;
    cancelSizeChoice();
    inFlight = false;
    runPhase = () => undefined;
    stopWait?.();
    clearAnswerTimer();
    stopCloneReads();
  };

  /** Projects whose session this tab has started (or opened) already: one background start each. */
  const warmed = new Set<string>();

  /**
   * Starts the project's session without opening it, so Open IDE attaches to
   * one that is up instead of waiting for a Pod and a cold IDE. The launch is
   * the same idempotent `POST` the editor makes; the backend serializes two
   * that race. Silent: a refusal (sessions off, no capacity, terms pending) is
   * the editor's to explain when it is opened. One left unopened is stopped
   * by the backend's idle reaper (`idle_session_secs`).
   */
  const prewarm = (projectId: string, orgId: string): void => {
    if (warmed.has(projectId)) return;
    warmed.add(projectId);
    if (!apiRegistry.has(StudioSessionApiService) || ideRefusedHere()) return;
    void (async () => {
      try {
        const { repos } = await readSources(projectId, orgId);
        const sizes = await sessions().sizes?.({ id: projectId }).fetch({ staleTime: 0 });
        if (sizes?.items.length) return;
        await sessions().launch.fetch({ workspace_id: projectId, repos });
      } catch (error) {
        console.info('[editor-session] background start skipped:', errorMessage(error));
      }
    })();
  };

  /** What the IDE is asked to open, as `{ kind, ref }` and how the editor addresses the kind; the kit says it. */
  const openTarget = ({ artifact, workspaceId }: Opened): EditorOpen => {
    if (workspaceId) {
      return {
        kind: artifact.kind,
        ref: artifact.artifactId,
        address: 'workspace',
        workspaceId,
        ...(artifact.path ? { title: artifact.path } : {}),
      };
    }
    // Without its directory the IDE looks in every root and one level below, and the first match wins.
    const directory = checkoutDirectory(projectSources, artifact.repository);
    return { kind: artifact.kind, ref: directory ? `${directory}/${artifact.path}` : artifact.path, address: 'path' };
  };

  // @cpt-begin:cpt-studiofrontend-flow-editor-bridge-open:p1:inst-5
  const showArtifact = (artifact: StudioArtifact | null, opens: ReadonlyMap<string, ArtifactAddress>): void => {
    let next: Opened | null = null;
    const address = artifact ? opens.get(artifact.kind) : undefined;
    if (artifact && address === 'path' && artifact.path) next = { artifact };
    // The IDE addresses such an item by the workspace the project's lists read it from. A link opened in a
    // fresh tab may not have that workspace yet, so the item waits for it: held before, it would be taken
    // as told by the pass that brings the workspace.
    const workspaceId = readAppContext(app).workspace?.id;
    if (artifact && address === 'workspace' && workspaceId) next = { artifact, workspaceId };
    // An item is the same one by its kind, id and workspace (its title is no address), a file by where it
    // sits. The workspace can move under the same item: a link that names the project alone starts on the
    // shell's default workspace, then moves to the project's own.
    const [now, was] = [next?.artifact, opened?.artifact];
    const same =
      next?.workspaceId !== undefined || opened?.workspaceId !== undefined
        ? now?.kind === was?.kind && now?.artifactId === was?.artifactId && next?.workspaceId === opened?.workspaceId
        : now?.repository === was?.repository && now?.path === was?.path;
    if (same) return;
    opened = next;
    if (next) bridge?.open(openTarget(next));
  };
  // @cpt-end:cpt-studiofrontend-flow-editor-bridge-open:p1:inst-5

  /**
   * Who the IDE is working for, and what to call the workspace: an empty name
   * would rename it "workspace". Read when a message goes out: the profile is
   * in the store long before an IDE answers (bootstrap reads it), and one that
   * came later would reach the IDE with the next token.
   */
  const person = () => {
    const profile = readSessionProfile(app);
    return {
      viewer: profile ? { sub: profile.id, name: profile.displayName, email: profile.email, kind: 'person' as const } : undefined,
      workspaceName: readAppContext(app).project?.name || undefined,
    };
  };

  const theme = (): EditorTheme => (LIGHT_THEMES.has(app.themeRegistry.getCurrent()?.id ?? '') ? 'light' : 'dark');

  const adoptToken = (session: AuthSession | null | undefined): void => {
    const next = session?.kind === 'bearer' ? session.token : undefined;
    if (next === token) return;
    token = next;
    // With the viewer, always: a token without one makes the IDE forget who is at the keyboard.
    // A session that ends is not told: the bridge has no message that takes a token back, and the
    // sign-in screen that follows replaces the shell, the frame with it.
    if (next) {
      const { viewer, workspaceName } = person();
      bridge?.token(next, viewer, workspaceName);
    }
  };

  // @cpt-begin:cpt-studiofrontend-flow-editor-bridge-open:p1:inst-4
  const frame: FrameHook = (element, entry) => {
    if (!isEditorFrame(entry)) return undefined;
    bridge?.dispose();
    bridge = null;
    answered = false;
    frameLoaded = false;
    const connect = shellPort('editor.connect');
    if (!connect || !project) {
      // No kit talks to this frame: there is nobody to wait for an answer from.
      answered = true;
      clearAnswerTimer();
      dispatch(editorSessionReady());
      return undefined;
    }
    const projectId = project;
    const mine = connect({
      frame: element,
      projectId,
      runtime,
      greeting: () => ({
        theme: theme(),
        workspaceId: project ?? '',
        ...(token ? { apiToken: token } : {}),
        ...person(),
      }),
      // A disposed bridge reports nothing, so these come from the current frame only.
      onAnswer: () => {
        answered = true;
        reloadedOnce = false;
        clearAnswerTimer();
        stopCloneReads();
        dispatch(editorSessionReady());
      },
      // The frame loaded again after an answer: a new wait, from this load.
      onReload: () => {
        answered = false;
        frameLoaded = true;
        dispatch(editorSessionLaunching());
        armAnswerTimer();
      },
      // The IDE asks for an artifact: opened as any artifact-open is, on the screen that declares its kind.
      onOpenArtifact: (kind, ref) => {
        if (bridge !== mine) return;
        eventBus.emit('app/context/artifact/requested', { projectId, kind, artifactId: ref, repository: '', path: ref });
      },
      listen: (listener) =>
        liveChannel()?.subscribe((event) =>
          listener({ kind: event.kind, subjectType: event.subject_type, subjectId: event.subject_id, payload: event.payload })
        ) ?? (() => undefined),
    });
    bridge = mine;
    if (opened) mine.open(openTarget(opened));
    const unsubscribeTheme = app.themeRegistry.subscribe(() => mine.theme(theme()));
    // Every renewal; the read only until one is heard, and only for this frame.
    let heard = false;
    const unsubscribeAuth = app.auth?.subscribe?.((event) => {
      heard = true;
      adoptToken(event.state === 'authenticated' ? event.session : null);
    });
    void app.auth?.getSession().then(
      (session) => {
        if (!heard && bridge === mine) adoptToken(session);
      },
      (error: unknown) => console.warn('[editor-session] no session for the editor:', errorMessage(error))
    );
    // A frame that has just been made has not answered yet, and is loading.
    dispatch(editorSessionLaunching());
    armAnswerTimer();
    // Each load before the answer: the IDE's page is in, and the wait on its
    // start begins (the handler tells this hook of the frame before it loads,
    // so no load is missed). Is the session the frame shows still there?
    const shownSession = live?.sessionId;
    const onLoad = (): void => {
      if (answered || bridge !== mine) return;
      frameLoaded = true;
      // A wait that has failed stays failed until an answer or Try again.
      if (readEditorSession(app).phase !== 'failed') armAfterLoad();
      if (shownSession) void checkSessionUnder(shownSession, () => bridge === mine);
    };
    element.addEventListener('load', onLoad);

    return () => {
      element.removeEventListener('load', onLoad);
      unsubscribeTheme();
      unsubscribeAuth?.();
      mine.dispose();
      if (bridge !== mine) return;
      bridge = null;
      answered = false;
      frameLoaded = false;
      clearAnswerTimer();
    };
  };
  // @cpt-end:cpt-studiofrontend-flow-editor-bridge-open:p1:inst-4

  const sync = ({ projectId, orgId, editor, ide = false, artifact, opens }: EditorScope): void => {
    if (projectId !== project) {
      if (project !== null) publishFrameUrl(app, null);
      live = null;
      runtime = null;
      abandon();
      project = projectId;
      entered = false;
      reloadedOnce = false;
      dispatch(editorSessionReset());
    }
    org = orgId;
    const shown = editor && projectId !== null;
    if (readEditorSession(app).shown !== shown) dispatch(editorSessionShown(shown));
    if (!shown) {
      entered = false;
      // Any other screen of a project: its session starts in the background, once per tab.
      if (ide && projectId && orgId && !inFlight && !live) prewarm(projectId, orgId);
      return;
    }
    showArtifact(artifact, opens);
    if (entered || !projectId || !orgId) return;
    entered = true;
    // Opened for real: no background start for it after this.
    warmed.add(projectId);
    if (!inFlight) void launch(projectId, orgId, false);
  };

  const retry = (): void => {
    if (!project || !org || inFlight) return;
    // A new frame for whatever comes back: the one that failed may hold an IDE that never answered.
    publishFrameUrl(app, null);
    void launch(project, org, true);
  };

  const reload = (): void => {
    if (!live) return;
    // The frame handler draws a new frame for an address after `null`.
    publishFrameUrl(app, null);
    publishFrameUrl(app, live.url);
  };

  const stop = async (): Promise<void> => {
    if (!live) return;
    const { sessionId } = live;
    abandon();
    live = null;
    publishFrameUrl(app, null);
    try {
      await sessions().stop(sessionId).fetch(undefined);
    } finally {
      // Stopped or not, this frame is gone; the person starts the next one.
      dispatch(editorSessionFailed({ kind: 'ended' }));
    }
  };

  return { sync, retry, reload, stop, frame };
}
