// @cpt-state:cpt-studiofrontend-state-editor-session:p1
// @cpt-dod:cpt-studiofrontend-dod-editor-session-address:p1
/**
 * Editor Session Slice — what the editor's session is doing, for the status
 * over the editor's slot.
 */

import { createSlice, type FrontXApp, type ReducerPayload } from '@gears-frontx/react';
import type { EditorRuntime } from '@/app/ports/editorPort';

export type EditorSessionPhase = 'idle' | 'launching' | 'ready' | 'failed';

export type EditorSessionFailure =
  /** The project's sources or the organization's connections could not be read; nothing was launched. */
  | { kind: 'sources' }
  /** The launch was refused; a 503's `detail` says whether sessions are off or there is no capacity. */
  | { kind: 'refused'; detail: string | null }
  /** 404: the member no longer reaches the project. */
  | { kind: 'unavailable' }
  /**
   * 403 `DEVICE_NOT_TRUSTED`: this deployment opens an IDE only in Construct
   * Browser (the backend reads `Construct/` in the User-Agent; demo-grade).
   */
  | { kind: 'device' }
  /** The readiness run failed or was cancelled. */
  | { kind: 'run'; error: string | null }
  | { kind: 'stopped' }
  /** The person stopped it from the editor's bar; Try again starts a new one. */
  | { kind: 'ended' }
  /** No run, and the record did not say running within one probe attempt. */
  | { kind: 'timeout' }
  /** The run or the record could not be read several times in a row (401, 403, 5xx); the console has the first. */
  | { kind: 'read' }
  /**
   * The session is up, but the IDE in the frame said nothing two minutes after
   * the frame's latest load, or five after the frame was made; a late answer
   * still opens it.
   */
  | { kind: 'unanswered' }
  /** The portal itself threw while launching; the console has the error. */
  | { kind: 'unexpected' };

/**
 * A project source whose last clone or fetch failed (as the kit filling the shell's `editor.cloneProblems` port reports it, #1071): the IDE opens
 * without it, or not at all, so the status over the editor says which and why while it waits.
 */
export interface EditorCloneProblem {
  /** `owner/repo`. */
  repository: string;
  /** `branch_not_found`, `provider_refused`, …; the backend's sentence when the portal has no words for it. */
  cause: string | null;
  causeText: string | null;
  action: string | null;
  actionText: string | null;
  /** The branch, for `branch_not_found`; the host's answer otherwise. */
  detail: string | null;
}

/** A project source with its last clone or fetch: done, failed (and why), or not yet. */
export interface EditorSourceClone extends EditorCloneProblem {
  state: 'cloned' | 'failed' | 'never';
}

/**
 * How far the session is on its way up, for the loader: the workspace (the
 * Pod placed on a node), its volume attached, the editor booting in it, then
 * the IDE in the frame opening. `null` before the backend has said.
 */
export type EditorLaunchStage = 'workspace' | 'volume' | 'editor' | 'opening';

export interface EditorSessionState {
  phase: EditorSessionPhase;
  failure: EditorSessionFailure | null;
  shown: boolean;
  /** The project's sources, each with its last clone, as last read. */
  clones: EditorSourceClone[];
  /** Where the launch is, while launching; kept through a failure for what it reached. */
  stage: EditorLaunchStage | null;
  /**
   * The IDE the session runs and what it can do (ADR-0080 §2), as its launch
   * answered; `null` until then, and for a backend that does not say.
   */
  runtime: EditorRuntime | null;
  /**
   * The IDE in the frame did not answer in time, or its session was gone
   * under it, and the frame was drawn again once on a session asked for anew:
   * the loader says so while it waits. Cleared by an answer and a new launch.
   */
  reloaded: boolean;
}

const SLICE_KEY = 'app/editor-session' as const;

const initialState: EditorSessionState = {
  phase: 'idle',
  failure: null,
  shown: false,
  clones: [],
  stage: null,
  runtime: null,
  reloaded: false,
};

const {
  slice,
  editorSessionReset,
  editorSessionLaunching,
  editorSessionReady,
  editorSessionFailed,
  editorSessionShown,
  editorSessionClones,
  editorSessionRuntime,
  editorSessionStage,
  editorSessionReloaded,
} = createSlice({
  name: SLICE_KEY,
  initialState,
  reducers: {
    editorSessionReset: (state: EditorSessionState) => {
      state.phase = 'idle';
      state.failure = null;
      state.clones = [];
      state.stage = null;
      state.runtime = null;
      state.reloaded = false;
    },
    editorSessionReloaded: (state: EditorSessionState, action: ReducerPayload<boolean>) => {
      state.reloaded = action.payload;
    },
    editorSessionRuntime: (state: EditorSessionState, action: ReducerPayload<EditorRuntime | null>) => {
      state.runtime = action.payload;
    },
    editorSessionClones: (state: EditorSessionState, action: ReducerPayload<EditorSourceClone[]>) => {
      state.clones = action.payload;
    },
    editorSessionStage: (state: EditorSessionState, action: ReducerPayload<EditorLaunchStage | null>) => {
      state.stage = action.payload;
    },
    editorSessionLaunching: (state: EditorSessionState) => {
      state.phase = 'launching';
      state.failure = null;
    },
    editorSessionReady: (state: EditorSessionState) => {
      state.phase = 'ready';
      state.failure = null;
      state.reloaded = false;
    },
    editorSessionFailed: (state: EditorSessionState, action: ReducerPayload<EditorSessionFailure>) => {
      state.phase = 'failed';
      state.failure = action.payload;
    },
    editorSessionShown: (state: EditorSessionState, action: ReducerPayload<boolean>) => {
      state.shown = action.payload;
    },
  },
});

export function readEditorSession(app: Pick<FrontXApp, 'store'>): EditorSessionState {
  return (
    ((app.store.getState() as Record<string, unknown>)[SLICE_KEY] as EditorSessionState | undefined) ??
    initialState
  );
}

export const editorSessionSlice = slice;
export {
  editorSessionStage,
  editorSessionReloaded,
  editorSessionReset,
  editorSessionLaunching,
  editorSessionReady,
  editorSessionFailed,
  editorSessionShown,
  editorSessionClones,
  editorSessionRuntime,
};
export const EDITOR_SESSION_SLICE_KEY = SLICE_KEY;

export default slice.reducer;
