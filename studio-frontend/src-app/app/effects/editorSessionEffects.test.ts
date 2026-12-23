import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { eventBus, type AuthSession, type AuthStateEvent, type FrontXApp } from '@gears-frontx/react';

const { mockHas, mockGetService, publishFrameUrl, showNotice } = vi.hoisted(() => ({
  mockHas: vi.fn(),
  mockGetService: vi.fn(),
  publishFrameUrl: vi.fn(),
  showNotice: vi.fn(),
}));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: { has: mockHas, getService: mockGetService },
}));
vi.mock('@/app/mfe/sharedContext', () => ({ publishFrameUrl }));
vi.mock('@/app/mfe/notifyAction', () => ({ showNotice }));

import {
  AccountsApiService,
  ConnectorsApiService,
  onFrameMessage,
  StudioEventsApiService,
  StudioTasksApiService,
  type StudioArtifact,
  type StudioEvent,
  type StudioRunState,
} from '@constructor-studio/mfe-shared';
import { stubFrame } from '@frontx-test-utils/stubFrame';
import type { MfeEntryIframe } from '@/app/mfe/MfeHandlerIframe';
import { APP_CONTEXT_SLICE_KEY } from '@/app/slices/appContextSlice';
import { APP_SESSION_SLICE_KEY } from '@/app/slices/appSessionSlice';
import { StudioSessionApiService, type StudioSessionState } from '@/app/api';
import { env } from '@/app/config/env';
import { resetShellPorts, shellPortsContext } from '@/app/ports/shellPorts';
import type {
  EditorConnect,
  EditorGreeting,
  EditorOpen,
  EditorTheme,
  EditorViewer,
} from '@constructor-studio/shell-sdk/ports';
import { DARK_THEME_ID } from '@/app/themes/dark';
import { DEFAULT_THEME_ID } from '@/app/themes/default';
import { DRACULA_THEME_ID } from '@/app/themes/dracula';
import { DRACULA_LARGE_THEME_ID } from '@/app/themes/dracula-large';
import { LIGHT_THEME_ID } from '@/app/themes/light';
import reducer, {
  EDITOR_SESSION_SLICE_KEY,
  type EditorSessionPhase,
  type EditorSessionState,
} from '@/app/slices/editorSessionSlice';
import { createEditorSession, isEditorFrame } from './editorSessionEffects';

/** `space-mfe`'s entry (`kits/ide/mfe/mfe.json`, the IDE kit's), the editor's frame. */
const EDITOR_FRAME_ENTRY =
  'gts.frontx.mfes.mfe.entry.v1~constructor_studio.mfes.mfe.entry_iframe.v1~constructor_studio.space.mfe.main.v1';

/** What the fake kit's clone status answers for a source. */
interface FakeCloneStatus {
  full_path: string;
  state: 'cloned' | 'failed' | 'never';
  cause?: string | null;
  cause_text?: string | null;
  action?: string | null;
  action_text?: string | null;
  detail?: string | null;
}

/** What the shell told the IDE in one frame, through the `editor.connect` port. */
type Told =
  | { greeting: EditorGreeting }
  | { open: EditorOpen }
  | { theme: EditorTheme }
  | { token: string; viewer?: EditorViewer; workspaceName?: string };

/** What each frame was told, by the frame. */
const toldTo = new WeakMap<object, Told[]>();
/** The frames whose IDE answers as soon as it is greeted, and while it does. */
const answersOnLoad = new WeakMap<object, () => boolean>();
/** Any message from the frame is the IDE's answer; this one also asks the portal to open an artifact. */
const READY = { type: 'fake-ide.ready' };
const OPEN_ARTIFACT = 'fake-ide.openArtifact';

/**
 * A fake kit's `editor.connect` channel, over the port's own shape: it greets
 * on every load (after an answer, a load is a reload), takes the frame's first
 * message after it as the answer, and records what the shell tells it. The ide
 * kit's wire protocol (both versions, what waits for the answer, the latest
 * open only) is that kit's own, tested in kits/ide/shell/src/frameBridge.test.ts.
 */
const fakeConnect: EditorConnect = (connection) => {
  const { frame } = connection;
  const told: Told[] = [];
  toldTo.set(frame, told);
  let answered = false;
  const answer = (): void => {
    if (answered) return;
    answered = true;
    connection.onAnswer();
  };
  const onLoad = (): void => {
    if (answered) {
      answered = false;
      connection.onReload();
    }
    told.push({ greeting: connection.greeting() });
    if (answersOnLoad.get(frame)?.()) answer();
  };
  frame.addEventListener('load', onLoad);
  const stopListening = onFrameMessage(frame, new URL(frame.src).origin, (data) => {
    answer();
    const { type, kind, ref } = (data ?? {}) as { type?: unknown; kind?: unknown; ref?: unknown };
    if (type === OPEN_ARTIFACT && typeof kind === 'string' && typeof ref === 'string') connection.onOpenArtifact(kind, ref);
  });
  return {
    open(target) {
      told.push({ open: target });
    },
    theme(theme) {
      told.push({ theme });
    },
    token(token, viewer, workspaceName) {
      told.push({ token, viewer, workspaceName });
    },
    dispose() {
      frame.removeEventListener('load', onLoad);
      stopListening();
    },
  };
};

/** What the shell told the IDE in this frame, in order. */
const told = (stub: { frame: object } | undefined): Told[] => (stub ? (toldTo.get(stub.frame) ?? []) : []);
const greetings = (stub: { frame: object } | undefined): EditorGreeting[] =>
  told(stub).flatMap((t) => ('greeting' in t ? [t.greeting] : []));
const opens = (stub: { frame: object } | undefined): EditorOpen[] => told(stub).flatMap((t) => ('open' in t ? [t.open] : []));
/** Every token the frame was handed, renewed or in a greeting, in order. */
const tokens = (stub: { frame: object } | undefined): string[] =>
  told(stub).flatMap((t) => ('token' in t ? [t.token] : 'greeting' in t && t.greeting.apiToken ? [t.greeting.apiToken] : []));
/** A file opened by its path. */
const fileOpen = (ref: string): EditorOpen => ({ kind: 'file', ref, address: 'path' });
/** A Studio document opened in its workspace. */
const documentOpen = (workspaceId: string, ref: string, title?: string): EditorOpen => ({
  kind: 'document',
  ref,
  address: 'workspace',
  workspaceId,
  ...(title ? { title } : {}),
});

const PROJECT = 'p1';
const ORG = 'o1';
const RUN = 'run-1';
const ADDRESS = 'https://ide.test/studio/s1/?token=gate';
const REPOS = [{ name: 'web', kind: 'git', url: 'https://git.test/acme/web.git', token_ref: 'ref-1' }];
const FILE: StudioArtifact = { artifactId: 'a1', repository: 'acme/web', path: 'src/main.ts', kind: 'file' };
const WORKSPACE = 'w1';
/** A Studio document: no repository, and its title where a file has its path. */
const DOCUMENT: StudioArtifact = { artifactId: 'd1', repository: '', path: 'Payments PRD', kind: 'document' };
/** What the editor's kit declares it opens (space-mfe's `presentation.opens`). */
const OPENS: ReadonlyMap<string, 'path' | 'workspace'> = new Map([
  ['file', 'path'],
  ['document', 'workspace'],
]);
const PROFILE = { id: 'u1', displayName: 'Ada Lovelace', email: 'ada@acme.test' };
const VIEWER = { sub: 'u1', name: 'Ada Lovelace', email: 'ada@acme.test', kind: 'person' };
/** Silence after the frame's load after which the frame is drawn again, once, on a session asked for anew. */
const RELOAD_AFTER_LOAD_MS = 30_000;
/** Silence after the frame's latest load after which the IDE has not answered. */
const ANSWER_DEADLINE_MS = 2 * 60_000;
/** The longest wait on one frame, loaded or not. */
const FRAME_DEADLINE_MS = 5 * 60_000;
/** The whole wait on a frame that loads at once and never answers: the reload, then the deadline on the new frame. */
const NEVER_ANSWERS_MS = RELOAD_AFTER_LOAD_MS + ANSWER_DEADLINE_MS;

const EDITOR_URL_PROPERTY = 'gts.frontx.mfes.comm.shared_property.v1~constructor_studio.editor.session.frame_url.v1~';
/** The id the editor's frame-url property had before; a kit bundle built then still names it. */
const LEGACY_EDITOR_URL_PROPERTY = 'gts.frontx.mfes.comm.shared_property.v1~constructor_studio.space.mfe.frame_url.v1~';
const entry = (id: string, urlProperty = EDITOR_URL_PROPERTY): MfeEntryIframe => ({
  id,
  requiredProperties: [],
  actions: [],
  domainActions: [],
  urlProperty,
});

function refusal(status: number, detail?: string, reason?: string): Error {
  return Object.assign(new Error(`Request failed with status code ${status}`), {
    response: { status, data: { ...(detail ? { detail } : {}), ...(reason ? { context: { reason } } : {}) } },
  });
}

function session(state: StudioSessionState, readyRunId?: string) {
  return {
    id: 's1',
    workspace_id: PROJECT,
    state,
    url: ADDRESS,
    created_at_epoch_secs: 1_700_000_000,
    sources: [],
    ...(readyRunId ? { ready_run_id: readyRunId } : {}),
  };
}

function run(state: StudioRunState, lastError: string | null = null) {
  return { id: RUN, state, last_error: lastError, attempts: 1 };
}

function taskEvent(seq: number, kind: string, subjectId = RUN, payload: Record<string, unknown> = {}): StudioEvent {
  return {
    seq,
    at_ms: seq,
    kind,
    subject_type: 'task_run',
    subject_id: subjectId,
    source: 'studio-tasks',
    payload: { run_id: subjectId, state: kind.slice('task.'.length), ...payload },
  };
}

function deferred<T>() {
  let resolve: (value: T) => void = () => undefined;
  const promise = new Promise<T>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

function harness({ profile = PROFILE as typeof PROFILE | null, projectName = 'Web' } = {}) {
  let state: EditorSessionState = reducer(undefined, { type: '@@init' });
  const phases: EditorSessionPhase[] = [];
  let themeId: string | undefined = 'default';
  // Null until the organization's workspaces are read, as on a link opened in a fresh tab.
  let workspace: { id: string; name: string } | null = { id: WORKSPACE, name: 'Acme' };
  const themeListeners = new Set<() => void>();
  const authListeners = new Set<(event: AuthStateEvent) => void>();
  const getSession = vi.fn<() => Promise<AuthSession | null>>().mockResolvedValue({ kind: 'bearer', token: 'T1' });
  const app = {
    store: {
      dispatch: (action: unknown) => {
        state = reducer(state, action as never);
        phases.push(state.phase);
      },
      getState: () => ({
        [EDITOR_SESSION_SLICE_KEY]: state,
        [APP_CONTEXT_SLICE_KEY]: { workspace, project: { id: PROJECT, name: projectName } },
        [APP_SESSION_SLICE_KEY]: { profile },
      }),
    },
    themeRegistry: {
      getCurrent: () => (themeId === undefined ? undefined : { id: themeId }),
      subscribe: (listener: () => void) => {
        themeListeners.add(listener);
        return () => themeListeners.delete(listener);
      },
    },
    auth: {
      getSession,
      subscribe: (listener: (event: AuthStateEvent) => void) => {
        authListeners.add(listener);
        return () => authListeners.delete(listener);
      },
    },
    i18nRegistry: { t: (key: string) => key },
  } as unknown as FrontXApp;
  const setTheme = (id: string | undefined): void => {
    themeId = id;
    themeListeners.forEach((listener) => listener());
  };
  const setWorkspace = (next: typeof workspace): void => {
    workspace = next;
  };
  const authEvent = (event: AuthStateEvent): void => authListeners.forEach((listener) => listener(event));
  const renewToken = (token: string): void => authEvent({ state: 'authenticated', session: { kind: 'bearer', token } });

  const stream: { onEvent: ((event: StudioEvent) => void) | null; onComplete: (() => void) | null } = {
    onEvent: null,
    onComplete: null,
  };
  const disconnect = vi.fn();
  const events = {
    cursor: { fetch: vi.fn().mockResolvedValue({ events: [], latest_seq: 0 }) },
    streamFrom: vi.fn((_cursor: number) => ({
      key: ['/cf/studio-events/v1', 'SSE', '/stream'],
      connect: (onEvent: (event: StudioEvent) => void, onComplete?: () => void) => {
        stream.onEvent = onEvent;
        stream.onComplete = onComplete ?? null;
        return Promise.resolve('connection-1');
      },
      disconnect,
    })),
  };
  const launch = vi.fn();
  const stopFetch = vi.fn().mockResolvedValue(undefined);
  const sessions = { launch: { fetch: launch }, session: vi.fn(), stop: vi.fn(() => ({ fetch: stopFetch })) };
  const tasks = { run: vi.fn(), retry: vi.fn() };
  const accounts = {
    getTenantMetadata: vi.fn(() => ({
      fetch: () =>
        Promise.resolve({
          value: { sources: [{ connection_id: 'c1', full_path: 'acme/web', clone_url: 'https://git.test/acme/web.git' }] },
        }),
    })),
  };
  const connectors = {
    connections: vi.fn(() => ({
      fetch: () => Promise.resolve({ items: [{ id: 'c1', scope: 'organization', secret_ref: 'ref-1' }] }),
    })),
  };
  const cloneStatus = vi.fn(
    (_params: { projectId: string }): { fetch: () => Promise<unknown> } => ({
      fetch: () => Promise.resolve({ items: [], total: 0 }),
    })
  );
  resetShellPorts();
  // A fake kit's channel to the editor's frame: the port's own shape, no kit's protocol behind it.
  shellPortsContext.fill('fake-ide', 'editor.connect', fakeConnect);
  // A fake kit's clone status, over this stub: the port's own shape, no kit's read behind it.
  shellPortsContext.fill('fake-sources', 'editor.cloneStatus', async (projectId) => {
    const { items } = (await cloneStatus({ projectId }).fetch()) as { items: FakeCloneStatus[] };
    return items.map((s) => ({
      repository: s.full_path,
      state: s.state,
      cause: s.cause ?? null,
      causeText: s.cause_text ?? null,
      action: s.action ?? null,
      actionText: s.action_text ?? null,
      detail: s.detail ?? null,
    }));
  });
  const services = new Map<unknown, unknown>([
    [StudioEventsApiService, events],
    [StudioSessionApiService, sessions],
    [StudioTasksApiService, tasks],
    [AccountsApiService, accounts],
    [ConnectorsApiService, connectors],
  ]);
  mockHas.mockReturnValue(true);
  mockGetService.mockImplementation((service: unknown) => services.get(service));

  const editor = createEditorSession(app);
  const open = (projectId = PROJECT, artifact: StudioArtifact | null = FILE): void =>
    editor.sync({ projectId, orgId: ORG, editor: true, artifact, opens: OPENS });
  const leave = (projectId = PROJECT): void => editor.sync({ projectId, orgId: ORG, editor: false, artifact: null, opens: new Map() });

  // The iframe handler: one frame per address, told to the session's hook
  // before it loads; leaving the editor unmounts it, coming back mounts a new
  // one on the address still published, and nothing is drawn while it is away.
  // `loads: false` leaves each frame loading until the test calls its `load`.
  const ide = { answers: true, loads: true };
  const frames: ReturnType<typeof stubFrame>[] = [];
  let shown: string | null = null;
  let mounted = true;
  let release: (() => void) | undefined;
  const mountFrame = (url: string | null): void => {
    release?.();
    release = undefined;
    if (url === null) return;
    const stub = stubFrame(url);
    answersOnLoad.set(stub.frame, () => ide.answers);
    frames.push(stub);
    release = editor.frame(stub.frame, entry(EDITOR_FRAME_ENTRY));
    // The frame loads once it is in the page, after the handler returns.
    if (ide.loads) void Promise.resolve().then(stub.load);
  };
  publishFrameUrl.mockImplementation((_app: unknown, url: string | null) => {
    if (url === shown) return;
    shown = url;
    if (mounted) mountFrame(url);
  });
  const unmount = (): void => {
    mounted = false;
    release?.();
    release = undefined;
  };
  const mount = (): void => {
    mounted = true;
    mountFrame(shown);
  };

  return {
    editor,
    open,
    leave,
    ide,
    frames,
    mount,
    unmount,
    setTheme,
    setWorkspace,
    authEvent,
    renewToken,
    getSession,
    state: () => state,
    phases,
    events,
    stream,
    disconnect,
    launch,
    sessions,
    tasks,
    accounts,
    cloneStatus,
  };
}

const published = (): unknown[] => publishFrameUrl.mock.calls.map(([, url]) => url);
const settle = (): Promise<void> => new Promise((resolve) => setTimeout(resolve, 0));

describe('createEditorSession', () => {
  afterEach(() => {
    vi.clearAllMocks();
    // The console spies; `vi.fn()` mocks are left alone.
    vi.restoreAllMocks();
  });

  it('reuses a live session: reads the cursor first, launches once, publishes, follows nothing', async () => {
    const h = harness();
    h.launch.mockResolvedValue(session('running'));

    h.open();
    await vi.waitFor(() => expect(h.state().phase).toBe('ready'));

    expect(h.events.cursor.fetch).toHaveBeenCalledWith({ staleTime: 0 });
    expect(h.events.cursor.fetch.mock.invocationCallOrder[0]).toBeLessThan(h.launch.mock.invocationCallOrder[0] ?? 0);
    expect(h.launch).toHaveBeenCalledWith({ workspace_id: PROJECT, repos: REPOS });
    expect(published()).toEqual([ADDRESS]);
    expect(h.events.streamFrom).not.toHaveBeenCalled();
    expect(h.tasks.run).not.toHaveBeenCalled();
  });

  it("loads the address the kit's editor.url port gives, and the session's own where no kit fills it", async () => {
    const h = harness();
    const editorUrl = vi.fn((url: string, edition: string | undefined) => `${url}&layout=${edition}`);
    shellPortsContext.fill('ide', 'editor.url', editorUrl);
    h.launch.mockResolvedValue(session('running'));

    h.open();
    await vi.waitFor(() => expect(h.state().phase).toBe('ready'));

    expect(editorUrl).toHaveBeenCalledWith(ADDRESS, env.edition);
    expect(published()).toEqual([`${ADDRESS}&layout=${env.edition}`]);
  });

  it('Reload draws a fresh frame on the same session, and launches nothing', async () => {
    const h = harness();
    h.launch.mockResolvedValue(session('running'));
    h.open();
    await vi.waitFor(() => expect(h.state().phase).toBe('ready'));
    h.editor.reload();
    expect(published()).toEqual([ADDRESS, null, ADDRESS]);
    expect(h.launch).toHaveBeenCalledTimes(1);
    expect(h.frames).toHaveLength(2);
  });

  it('Stop ends the session it shows, takes the frame away and says so; Try again starts a new one', async () => {
    const h = harness();
    h.launch.mockResolvedValue(session('running'));
    h.open();
    await vi.waitFor(() => expect(h.state().phase).toBe('ready'));
    await h.editor.stop();
    expect(h.sessions.stop).toHaveBeenCalledWith('s1');
    expect(published()).toEqual([ADDRESS, null]);
    expect(h.state()).toMatchObject({ phase: 'failed', failure: { kind: 'ended' } });
    h.editor.retry();
    await vi.waitFor(() => expect(h.launch).toHaveBeenCalledTimes(2));
  });

  it('Reload and Stop do nothing before a session is up', async () => {
    const h = harness();
    h.editor.reload();
    await h.editor.stop();
    expect(published()).toEqual([]);
    expect(h.sessions.stop).not.toHaveBeenCalled();
  });

  it('launches: follows the run from the cursor, stays launching until task.succeeded, then publishes', async () => {
    const h = harness();
    h.launch.mockResolvedValue(session('starting', RUN));
    h.tasks.run.mockReturnValue({ fetch: vi.fn().mockResolvedValue(run('queued')) });

    h.open();
    await vi.waitFor(() => expect(h.stream.onEvent).not.toBeNull());
    expect(h.state().phase).toBe('launching');
    expect(h.events.streamFrom).toHaveBeenCalledWith(0);

    h.stream.onEvent?.(taskEvent(1, 'task.running', RUN, { attempts: 2 }));
    expect(h.state().phase).toBe('launching');
    expect(published()).toEqual([]);

    h.stream.onEvent?.(taskEvent(2, 'task.succeeded'));
    await vi.waitFor(() => expect(h.state().phase).toBe('ready'));
    expect(published()).toEqual([ADDRESS]);
    await vi.waitFor(() => expect(h.disconnect).toHaveBeenCalledWith('connection-1'));
  });

  it('says which source could not be cloned while it launches, from the clone status', async () => {
    const h = harness();
    h.cloneStatus.mockReturnValue({
      fetch: () =>
        Promise.resolve({
          items: [
            { clone_url: 'https://git.test/acme/web.git', full_path: 'acme/web', state: 'failed', cause: 'branch_not_found', action: 'pick_branch', detail: 'gone' },
            { clone_url: 'https://git.test/acme/api.git', full_path: 'acme/api', state: 'cloned' },
          ],
          total: 2,
        }),
    });
    h.launch.mockResolvedValue(session('starting', RUN));
    h.tasks.run.mockReturnValue({ fetch: vi.fn().mockResolvedValue(run('running')) });

    h.open();
    await vi.waitFor(() => expect(h.state().clones).toHaveLength(2));
    expect(h.cloneStatus).toHaveBeenCalledWith({ projectId: PROJECT });
    expect(h.state().clones[0]).toMatchObject({ repository: 'acme/web', state: 'failed', cause: 'branch_not_found', detail: 'gone' });
    expect(h.state().clones[1]).toMatchObject({ repository: 'acme/api', state: 'cloned' });
    expect(h.state().phase).toBe('launching');
  });

  it("shows the launch's steps from the readiness run's phase, then opening once the session is up", async () => {
    const h = harness();
    h.launch.mockResolvedValue(session('starting', RUN));
    h.tasks.run.mockReturnValue({ fetch: vi.fn().mockResolvedValue({ ...run('running'), progress: 'scheduling' }) });

    h.open();
    await vi.waitFor(() => expect(h.stream.onEvent).not.toBeNull());
    expect(h.state().stage).toBe('workspace');

    h.stream.onEvent?.(taskEvent(1, 'task.progress', RUN, { state: 'running', phase: 'attaching_volume' }));
    await vi.waitFor(() => expect(h.state().stage).toBe('volume'));
    h.stream.onEvent?.(taskEvent(2, 'task.progress', RUN, { state: 'running', phase: 'starting_editor' }));
    await vi.waitFor(() => expect(h.state().stage).toBe('editor'));
    // A phase this portal has no step for leaves the step where it was.
    h.stream.onEvent?.(taskEvent(3, 'task.progress', RUN, { state: 'running', phase: 'something_new' }));
    expect(h.state().stage).toBe('editor');

    h.stream.onEvent?.(taskEvent(4, 'task.succeeded'));
    await vi.waitFor(() => expect(h.state().stage).toBe('opening'));
    // Each new step reads the sources' clone status again.
    expect(h.cloneStatus.mock.calls.length).toBeGreaterThanOrEqual(4);
  });

  describe('starting the session ahead of Open IDE', () => {
    const elsewhere = (h: ReturnType<typeof harness>, projectId = PROJECT): void =>
      h.editor.sync({ projectId, orgId: ORG, editor: false, ide: true, artifact: null, opens: new Map() });

    it('starts the project session in the background when the project is opened, once per project', async () => {
      const h = harness();
      h.launch.mockResolvedValue(session('starting', RUN));

      elsewhere(h);
      await vi.waitFor(() => expect(h.launch).toHaveBeenCalledTimes(1));
      expect(h.launch).toHaveBeenCalledWith({
        workspace_id: PROJECT,
        repos: expect.any(Array),
      });
      // Nothing on screen: the editor is not shown, and its status untouched.
      expect(h.state().phase).toBe('idle');
      expect(published()).toEqual([]);

      elsewhere(h);
      elsewhere(h);
      await settle();
      expect(h.launch).toHaveBeenCalledTimes(1);
    });

    it('starts nothing where the Studio has no editor, or the browser would be refused it', async () => {
      const h = harness();
      h.launch.mockResolvedValue(session('starting', RUN));
      h.editor.sync({ projectId: PROJECT, orgId: ORG, editor: false, ide: false, artifact: null, opens: new Map() });
      await settle();
      expect(h.launch).not.toHaveBeenCalled();

      window.__STUDIO_ENV__ = { IDE_REQUIRES_CONSTRUCT: 'true' };
      vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Mozilla/5.0 Chrome/131.0.0.0 Safari/537.36');
      try {
        elsewhere(h, 'p-other');
        await settle();
        expect(h.launch).not.toHaveBeenCalled();
      } finally {
        delete window.__STUDIO_ENV__;
      }
    });

    it('is silent when the backend refuses it, and Open IDE then launches as always', async () => {
      const h = harness();
      const warn = vi.spyOn(console, 'info').mockImplementation(() => undefined);
      h.launch.mockRejectedValueOnce(new Error('sessions are off'));

      elsewhere(h);
      await vi.waitFor(() => expect(warn).toHaveBeenCalled());
      expect(h.state().phase).toBe('idle');
      warn.mockRestore();

      h.launch.mockResolvedValue(session('running'));
      h.open();
      await vi.waitFor(() => expect(h.launch).toHaveBeenCalledTimes(2));
    });
  });

  it('ends failed with the run error when the backend gives up, and stops listening', async () => {
    const h = harness();
    h.launch.mockResolvedValue(session('starting', RUN));
    h.tasks.run.mockReturnValue({ fetch: vi.fn().mockResolvedValue(run('running')) });

    h.open();
    await vi.waitFor(() => expect(h.stream.onEvent).not.toBeNull());
    h.stream.onEvent?.(taskEvent(9, 'task.failed', RUN, { error: 'session s1 still starting after 3 minutes' }));

    await vi.waitFor(() => expect(h.state().phase).toBe('failed'));
    expect(h.state().failure).toEqual({ kind: 'run', error: 'session s1 still starting after 3 minutes' });
    expect(published()).toEqual([]);
    await vi.waitFor(() => expect(h.disconnect).toHaveBeenCalled());
  });

  it('reads a run handed back once, and answers from it when it had already ended', async () => {
    const h = harness();
    const read = vi.fn().mockResolvedValue(run('succeeded'));
    h.launch.mockResolvedValue(session('starting', RUN));
    h.tasks.run.mockReturnValue({ fetch: read });

    h.open();
    await vi.waitFor(() => expect(h.state().phase).toBe('ready'));

    expect(h.tasks.run).toHaveBeenCalledWith({ runId: RUN });
    expect(read).toHaveBeenCalledTimes(1);
    expect(read).toHaveBeenCalledWith({ staleTime: 0 });
    expect(h.events.streamFrom).not.toHaveBeenCalled();
    expect(published()).toEqual([ADDRESS]);
  });

  describe('Try again', () => {
    it('puts a run that gave up back on the queue and follows it from a fresh cursor', async () => {
      const h = harness();
      h.launch.mockResolvedValue(session('starting', RUN));
      h.tasks.run.mockReturnValue({ fetch: vi.fn().mockResolvedValue(run('failed', 'gave up')) });
      h.open();
      await vi.waitFor(() => expect(h.state().phase).toBe('failed'));
      expect(h.state().failure).toEqual({ kind: 'run', error: 'gave up' });
      expect(h.tasks.retry).not.toHaveBeenCalled();

      h.tasks.retry.mockReturnValue({ fetch: vi.fn().mockResolvedValue(run('queued')) });
      h.events.cursor.fetch.mockResolvedValue({ events: [], latest_seq: 41 });
      h.editor.retry();
      await vi.waitFor(() => expect(h.stream.onEvent).not.toBeNull());

      expect(h.launch).toHaveBeenCalledTimes(2);
      expect(h.tasks.retry).toHaveBeenCalledWith(RUN);
      expect(h.events.streamFrom).toHaveBeenLastCalledWith(41);
      expect(h.state().phase).toBe('launching');

      h.stream.onEvent?.(taskEvent(42, 'task.succeeded'));
      await vi.waitFor(() => expect(h.state().phase).toBe('ready'));
      // Try again clears the frame first, so whatever comes back gets a new one.
      expect(published()).toEqual([null, ADDRESS]);
    });

    describe('with the clock held', () => {
      beforeEach(() => vi.useFakeTimers());
      afterEach(() => vi.useRealTimers());

      it('still puts the run back when the read before the wait fails once', async () => {
        vi.spyOn(console, 'warn').mockImplementation(() => undefined);
        const h = harness();
        h.launch.mockResolvedValue(session('starting', RUN));
        h.tasks.run.mockReturnValue({
          fetch: vi
            .fn()
            .mockResolvedValueOnce(run('failed', 'gave up'))
            .mockRejectedValueOnce(refusal(502))
            .mockResolvedValue(run('failed', 'gave up')),
        });
        h.tasks.retry.mockReturnValue({ fetch: vi.fn().mockResolvedValue(run('queued')) });
        h.open();
        await vi.waitFor(() => expect(h.state().phase).toBe('failed'));

        h.editor.retry();
        await vi.advanceTimersByTimeAsync(2_000);
        await vi.waitFor(() => expect(h.tasks.retry).toHaveBeenCalledWith(RUN));
        expect(h.state().phase).toBe('launching');
      });

      it('falls through to the poll after five unreadable reads, and gives up after five more', async () => {
        vi.spyOn(console, 'warn').mockImplementation(() => undefined);
        const h = harness();
        h.launch.mockResolvedValue(session('starting', RUN));
        const read = vi.fn().mockResolvedValueOnce(run('failed', 'gave up')).mockRejectedValue(refusal(502));
        h.tasks.run.mockReturnValue({ fetch: read });
        h.open();
        await vi.waitFor(() => expect(h.state().phase).toBe('failed'));

        h.editor.retry();
        // One read at once, four more two seconds apart: nothing is put back on a run nobody could read.
        await vi.advanceTimersByTimeAsync(8_000);
        expect(h.tasks.retry).not.toHaveBeenCalled();
        expect(h.state().phase).toBe('launching');
        expect(read).toHaveBeenCalledTimes(6);

        await vi.advanceTimersByTimeAsync(10_000);
        expect(h.state().failure).toEqual({ kind: 'read' });
        expect(h.events.streamFrom).not.toHaveBeenCalled();
      });
    });

    it('follows the run as it is when somebody else already put it back', async () => {
      const h = harness();
      h.launch.mockResolvedValue(session('starting', RUN));
      h.tasks.run.mockReturnValue({
        fetch: vi
          .fn()
          .mockResolvedValueOnce(run('failed', 'gave up'))
          .mockResolvedValueOnce(run('failed', 'gave up'))
          .mockResolvedValue(run('queued')),
      });
      h.tasks.retry.mockReturnValue({ fetch: vi.fn().mockRejectedValue(refusal(400, 'run run-1 is still queued')) });
      h.open();
      await vi.waitFor(() => expect(h.state().phase).toBe('failed'));

      h.editor.retry();
      await vi.waitFor(() => expect(h.stream.onEvent).not.toBeNull());
      expect(h.state().phase).toBe('launching');

      h.stream.onEvent?.(taskEvent(3, 'task.succeeded'));
      await vi.waitFor(() => expect(h.state().phase).toBe('ready'));
    });
  });

  describe('the fallback reads', () => {
    beforeEach(() => vi.useFakeTimers());
    afterEach(() => vi.useRealTimers());

    it('reads the run every two seconds once the stream cannot answer, and sets no deadline', async () => {
      const h = harness();
      const read = vi.fn().mockResolvedValue(run('running'));
      h.launch.mockResolvedValue(session('starting', RUN));
      h.tasks.run.mockReturnValue({ fetch: read });

      h.open();
      await vi.waitFor(() => expect(h.stream.onComplete).not.toBeNull());
      // The run is read until the stream mentions it (it may be filed under another tenant's stream)...
      await vi.advanceTimersByTimeAsync(2_000);
      expect(read).toHaveBeenCalledTimes(2);
      h.stream.onEvent?.(taskEvent(1, 'task.running'));
      await vi.advanceTimersByTimeAsync(10_000);
      // ...and while the stream answers, nothing more is polled.
      expect(read).toHaveBeenCalledTimes(2);

      h.stream.onComplete?.();
      await vi.advanceTimersByTimeAsync(4_000);
      expect(read).toHaveBeenCalledTimes(4);
      expect(read).toHaveBeenLastCalledWith({ staleTime: 0 });

      await vi.advanceTimersByTimeAsync(10 * 60_000);
      expect(h.state().phase).toBe('launching');

      read.mockResolvedValue(run('succeeded'));
      await vi.advanceTimersByTimeAsync(2_000);
      expect(h.state().phase).toBe('ready');
      expect(published()).toEqual([ADDRESS]);
    });

    it('reads the session record every two seconds where there is no run, three minutes at most', async () => {
      const h = harness();
      const read = vi.fn().mockResolvedValue(session('starting'));
      h.launch.mockResolvedValue(session('starting'));
      h.sessions.session.mockReturnValue({ fetch: read });

      h.open();
      await vi.waitFor(() => expect(h.state().phase).toBe('launching'));
      await vi.advanceTimersByTimeAsync(2_000);
      expect(h.sessions.session).toHaveBeenCalledWith({ sessionId: 's1' });
      expect(read).toHaveBeenCalledWith({ staleTime: 0 });

      await vi.advanceTimersByTimeAsync(3 * 60_000);
      expect(h.state().failure).toEqual({ kind: 'timeout' });
      const reads = read.mock.calls.length;
      await vi.advanceTimersByTimeAsync(60_000);
      expect(read).toHaveBeenCalledTimes(reads);
      expect(h.events.streamFrom).not.toHaveBeenCalled();
    });

    it('reads nothing once answered, however late the stream says it is over', async () => {
      const h = harness();
      const read = vi.fn().mockResolvedValue(run('queued'));
      h.launch.mockResolvedValue(session('starting', RUN));
      h.tasks.run.mockReturnValue({ fetch: read });

      h.open();
      await vi.waitFor(() => expect(h.stream.onEvent).not.toBeNull());
      h.stream.onEvent?.(taskEvent(1, 'task.succeeded'));
      await vi.waitFor(() => expect(h.state().phase).toBe('ready'));

      h.stream.onComplete?.();
      h.stream.onEvent?.(taskEvent(2, 'task.running', RUN, { attempts: 3 }));
      await vi.advanceTimersByTimeAsync(10_000);
      expect(read).toHaveBeenCalledTimes(1);
      expect(h.state().phase).toBe('ready');
    });

    it('answers from the record once it says running', async () => {
      const h = harness();
      h.launch.mockResolvedValue(session('starting'));
      h.sessions.session.mockReturnValue({
        fetch: vi.fn().mockResolvedValueOnce(session('starting')).mockResolvedValue(session('running')),
      });

      h.open();
      await vi.waitFor(() => expect(h.state().phase).toBe('launching'));
      await vi.advanceTimersByTimeAsync(4_000);
      expect(h.state().phase).toBe('ready');
      expect(published()).toEqual([ADDRESS]);
    });
  });

  it.each([
    [
      'sessions are off (503)',
      refusal(503, 'IDE sessions are not available in this deployment'),
      { kind: 'refused', detail: 'IDE sessions are not available in this deployment' },
    ],
    ['the project is out of reach (404)', refusal(404), { kind: 'unavailable' }],
    // Glasshouse: the deployment opens an IDE only in Construct Browser.
    ['the browser is not Construct Browser (403)', refusal(403, 'Permission denied', 'DEVICE_NOT_TRUSTED'), { kind: 'device' }],
    ['another 403 keeps its own words', refusal(403, 'Permission denied', 'SOMETHING_ELSE'), { kind: 'refused', detail: 'Permission denied' }],
    // The transport's own message is never shown.
    ['the launch fails with nothing said (500)', refusal(500), { kind: 'refused', detail: null }],
  ])('says why when %s', async (_case, error, failure) => {
    const h = harness();
    h.launch.mockRejectedValue(error);

    h.open();
    await vi.waitFor(() => expect(h.state().phase).toBe('failed'));
    expect(h.state().failure).toEqual(failure);
    expect(published()).toEqual([]);
  });

  describe('where the deployment opens an IDE only in Construct Browser', () => {
    afterEach(() => {
      delete window.__STUDIO_ENV__;
      vi.restoreAllMocks();
    });

    it('asks nothing of the backend from another browser and says which browser to use', async () => {
      window.__STUDIO_ENV__ = { IDE_REQUIRES_CONSTRUCT: 'true' };
      vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Mozilla/5.0 Chrome/131.0.0.0 Safari/537.36');
      const h = harness();

      h.open();
      await vi.waitFor(() => expect(h.state().phase).toBe('failed'));
      expect(h.state().failure).toEqual({ kind: 'device' });
      expect(h.launch).not.toHaveBeenCalled();
      expect(published()).toEqual([]);
    });

    it('launches from Construct Browser', async () => {
      window.__STUDIO_ENV__ = { IDE_REQUIRES_CONSTRUCT: 'true' };
      vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Mozilla/5.0 Chrome/131.0.0.0 Construct/0.4.2');
      const h = harness();
      h.launch.mockResolvedValue(session('running'));

      h.open();
      await vi.waitFor(() => expect(published()).toEqual([ADDRESS]));
      expect(h.launch).toHaveBeenCalledTimes(1);
    });
  });

  it('launches nothing when the sources cannot be read', async () => {
    vi.spyOn(console, 'warn').mockImplementation(() => undefined);
    const h = harness();
    h.accounts.getTenantMetadata.mockReturnValue({ fetch: () => Promise.reject(refusal(500)) });

    h.open();
    await vi.waitFor(() => expect(h.state().phase).toBe('failed'));
    expect(h.state().failure).toEqual({ kind: 'sources' });
    expect(h.launch).not.toHaveBeenCalled();
  });

  it("ends failed as the portal's own error, not the run's, when a dependency throws unexpectedly", async () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    const h = harness();
    h.launch.mockResolvedValue(session('starting', RUN));
    h.tasks.run.mockReturnValue({ fetch: vi.fn().mockResolvedValue(run('queued')) });
    h.events.streamFrom.mockImplementation(() => {
      throw new Error('boom');
    });

    h.open();
    await vi.waitFor(() => expect(h.state().phase).toBe('failed'));
    expect(h.state().failure).toEqual({ kind: 'unexpected' });
    expect(error).toHaveBeenCalledWith('[editor-session] launch failed:', expect.objectContaining({ message: 'boom' }));
  });

  it('abandons the launch when the project changes: clears the address, drops the late answer', async () => {
    const h = harness();
    h.launch.mockResolvedValue(session('starting', RUN));
    h.tasks.run.mockReturnValue({ fetch: vi.fn().mockResolvedValue(run('queued')) });
    h.open();
    await vi.waitFor(() => expect(h.stream.onEvent).not.toBeNull());

    h.editor.sync({ projectId: 'p2', orgId: ORG, editor: false, artifact: null, opens: new Map() });
    expect(published()).toEqual([null]);
    expect(h.state().phase).toBe('idle');
    await vi.waitFor(() => expect(h.disconnect).toHaveBeenCalled());

    h.stream.onEvent?.(taskEvent(5, 'task.succeeded'));
    await settle();
    expect(published()).toEqual([null]);
    expect(h.state().phase).toBe('idle');
  });

  // `materialize` makes many passes per address, and a file switch inside the editor is a new address.
  it('asks once while the editor stays on screen, whatever it shows, and again when it comes back', async () => {
    const h = harness();
    h.launch.mockResolvedValue(session('running'));

    h.open();
    h.open();
    await vi.waitFor(() => expect(h.state().phase).toBe('ready'));
    h.open();
    h.leave();
    h.leave();
    expect(h.launch).toHaveBeenCalledTimes(1);

    h.open();
    await vi.waitFor(() => expect(h.launch).toHaveBeenCalledTimes(2));
  });

  // The tenant stream carries every run of every gear.
  it("is not answered by another run, or by an event that is not a run's", async () => {
    const h = harness();
    h.launch.mockResolvedValue(session('starting', RUN));
    h.tasks.run.mockReturnValue({ fetch: vi.fn().mockResolvedValue(run('queued')) });
    h.open();
    await vi.waitFor(() => expect(h.stream.onEvent).not.toBeNull());

    h.stream.onEvent?.(taskEvent(1, 'task.succeeded', 'run-2'));
    h.stream.onEvent?.({ ...taskEvent(2, 'workspace.updated'), subject_type: 'workspace' });
    await settle();

    expect(h.state().phase).toBe('launching');
    expect(published()).toEqual([]);
  });

  // AC: a live IDE is launching only until it answers, the first time and coming back.
  it('is launching until the IDE in the frame answers, the first time and coming back', async () => {
    const h = harness();
    h.ide.answers = false;
    h.launch.mockResolvedValue(session('running'));

    h.open();
    await vi.waitFor(() => expect(published()).toEqual([ADDRESS]));
    await settle();
    expect(h.state().phase).toBe('launching');
    h.frames[0]?.answer(READY);
    expect(h.state().phase).toBe('ready');

    // Leaving unmounts the frame; coming back mounts a new one on the address still published.
    h.leave();
    h.unmount();
    h.open();
    h.mount();
    expect(h.state().phase).toBe('launching');
    await vi.waitFor(() => expect(h.launch).toHaveBeenCalledTimes(2));
    h.frames[1]?.answer(READY);
    await vi.waitFor(() => expect(h.state().phase).toBe('ready'));

    // The reuse publishes the same address again, which makes no third frame.
    expect(published()).toEqual([ADDRESS, ADDRESS]);
    expect(h.frames).toHaveLength(2);
  });

  // The switch can land while the POST is still out.
  it('publishes nothing from a launch answered after the project changed', async () => {
    const h = harness();
    const answer = deferred<ReturnType<typeof session>>();
    h.launch.mockReturnValue(answer.promise);
    h.open();
    await vi.waitFor(() => expect(h.launch).toHaveBeenCalled());

    h.editor.sync({ projectId: 'p2', orgId: ORG, editor: false, artifact: null, opens: new Map() });
    answer.resolve(session('running'));
    await settle();

    expect(published()).toEqual([null]);
    expect(h.state().phase).toBe('idle');
  });

  it("launches the next project while staying on the editor, and drops the first one's late answer", async () => {
    const h = harness();
    const first = deferred<ReturnType<typeof session>>();
    h.launch.mockReturnValueOnce(first.promise).mockResolvedValue({ ...session('running'), workspace_id: 'p2' });
    h.open();
    await vi.waitFor(() => expect(h.launch).toHaveBeenCalledTimes(1));

    h.open('p2');
    expect(published()).toEqual([null]);
    await vi.waitFor(() => expect(h.launch).toHaveBeenCalledTimes(2));
    expect(h.launch).toHaveBeenLastCalledWith({ workspace_id: 'p2', repos: REPOS });

    first.resolve(session('running'));
    await vi.waitFor(() => expect(h.state().phase).toBe('ready'));
    await settle();
    expect(published()).toEqual([null, ADDRESS]);
  });

  describe('coming back to a ready editor', () => {
    it('draws launching and republishes only once the run succeeds when the session has to start again', async () => {
      const h = harness();
      h.launch.mockResolvedValueOnce(session('running')).mockResolvedValue(session('starting', RUN));
      h.tasks.run.mockReturnValue({ fetch: vi.fn().mockResolvedValue(run('queued')) });
      h.open();
      await vi.waitFor(() => expect(h.state().phase).toBe('ready'));

      h.leave();
      h.open();
      await vi.waitFor(() => expect(h.stream.onEvent).not.toBeNull());
      expect(h.state().phase).toBe('launching');
      expect(published()).toEqual([ADDRESS]);

      h.stream.onEvent?.(taskEvent(1, 'task.succeeded'));
      await vi.waitFor(() => expect(h.state().phase).toBe('ready'));
      expect(published()).toEqual([ADDRESS, ADDRESS]);
    });

    it('ends failed on a refusal and leaves the earlier address alone', async () => {
      const h = harness();
      h.launch.mockResolvedValueOnce(session('running')).mockRejectedValue(refusal(503, 'no room'));
      h.open();
      await vi.waitFor(() => expect(h.state().phase).toBe('ready'));

      h.leave();
      h.open();
      await vi.waitFor(() => expect(h.state().phase).toBe('failed'));

      expect(h.state().failure).toEqual({ kind: 'refused', detail: 'no room' });
      expect(published()).toEqual([ADDRESS]);
    });
  });

  describe('the failure branches', () => {
    it('ends failed when the launch answers a stopped session, and waits on nothing', async () => {
      const h = harness();
      h.launch.mockResolvedValue(session('stopped'));

      h.open();
      await vi.waitFor(() => expect(h.state().phase).toBe('failed'));

      expect(h.state().failure).toEqual({ kind: 'stopped' });
      expect(h.events.streamFrom).not.toHaveBeenCalled();
      expect(h.sessions.session).not.toHaveBeenCalled();
    });

    it('ends failed when the run handed back is gone (404), before the wait', async () => {
      const h = harness();
      h.launch.mockResolvedValue(session('starting', RUN));
      h.tasks.run.mockReturnValue({ fetch: vi.fn().mockRejectedValue(refusal(404)) });

      h.open();
      await vi.waitFor(() => expect(h.state().phase).toBe('failed'));

      expect(h.state().failure).toEqual({ kind: 'run', error: null });
      expect(h.events.streamFrom).not.toHaveBeenCalled();
    });

    it('ignores Try again while a launch is in flight', async () => {
      const h = harness();
      const answer = deferred<ReturnType<typeof session>>();
      h.launch.mockReturnValue(answer.promise);
      h.open();
      await vi.waitFor(() => expect(h.launch).toHaveBeenCalledTimes(1));

      h.editor.retry();
      expect(h.launch).toHaveBeenCalledTimes(1);

      answer.resolve(session('running'));
      await vi.waitFor(() => expect(h.state().phase).toBe('ready'));
    });

    it('stays failed when the retry is refused and the run is still failed', async () => {
      const h = harness();
      h.launch.mockResolvedValue(session('starting', RUN));
      h.tasks.run.mockReturnValue({ fetch: vi.fn().mockResolvedValue(run('failed', 'gave up')) });
      h.tasks.retry.mockReturnValue({ fetch: vi.fn().mockRejectedValue(refusal(400, 'run run-1 has ended')) });
      h.open();
      await vi.waitFor(() => expect(h.state().phase).toBe('failed'));

      h.editor.retry();
      await vi.waitFor(() => expect(h.launch).toHaveBeenCalledTimes(2));
      await vi.waitFor(() => expect(h.phases.slice(-2)).toEqual(['launching', 'failed']));

      expect(h.state().failure).toEqual({ kind: 'run', error: 'gave up' });
      expect(h.events.streamFrom).not.toHaveBeenCalled();
    });

    describe('with the clock held', () => {
      beforeEach(() => vi.useFakeTimers());
      afterEach(() => vi.useRealTimers());

      it('reads the run instead of streaming when the one read before the wait fails', async () => {
        const warn = vi.spyOn(console, 'warn').mockImplementation(() => undefined);
        const h = harness();
        h.launch.mockResolvedValue(session('starting', RUN));
        const read = vi.fn().mockRejectedValueOnce(refusal(500)).mockResolvedValue(run('succeeded'));
        h.tasks.run.mockReturnValue({ fetch: read });

        h.open();
        await vi.waitFor(() => expect(h.state().phase).toBe('launching'));
        await vi.advanceTimersByTimeAsync(2_000);

        expect(h.state().phase).toBe('ready');
        expect(h.events.streamFrom).not.toHaveBeenCalled();
        expect(warn).toHaveBeenCalledTimes(1);
      });

      it('reads the run instead of streaming when the cursor cannot be read', async () => {
        const warn = vi.spyOn(console, 'warn').mockImplementation(() => undefined);
        const h = harness();
        h.events.cursor.fetch.mockRejectedValue(refusal(500));
        h.launch.mockResolvedValue(session('starting', RUN));
        const read = vi.fn().mockResolvedValueOnce(run('running')).mockResolvedValue(run('succeeded'));
        h.tasks.run.mockReturnValue({ fetch: read });

        h.open();
        await vi.waitFor(() => expect(h.state().phase).toBe('launching'));
        await vi.advanceTimersByTimeAsync(2_000);

        expect(h.state().phase).toBe('ready');
        expect(h.events.streamFrom).not.toHaveBeenCalled();
        expect(warn).toHaveBeenCalledWith('[editor-session] no event cursor:', expect.any(String));
      });

      it('reads the run when the stream cannot connect', async () => {
        const h = harness();
        h.events.streamFrom.mockImplementation(() => ({
          key: ['/cf/studio-events/v1', 'SSE', '/stream'],
          connect: () => Promise.reject(new Error('no stream')),
          disconnect: h.disconnect,
        }));
        h.launch.mockResolvedValue(session('starting', RUN));
        const read = vi.fn().mockResolvedValueOnce(run('running')).mockResolvedValue(run('succeeded'));
        h.tasks.run.mockReturnValue({ fetch: read });

        h.open();
        await vi.waitFor(() => expect(h.state().phase).toBe('launching'));
        await vi.advanceTimersByTimeAsync(2_000);

        expect(h.state().phase).toBe('ready');
        expect(read).toHaveBeenCalledTimes(2);
      });

      it('ends failed when the run disappears while it is read', async () => {
        const h = harness();
        h.launch.mockResolvedValue(session('starting', RUN));
        h.tasks.run.mockReturnValue({
          fetch: vi.fn().mockResolvedValueOnce(run('running')).mockRejectedValue(refusal(404)),
        });

        h.open();
        await vi.waitFor(() => expect(h.stream.onComplete).not.toBeNull());
        h.stream.onComplete?.();
        await vi.advanceTimersByTimeAsync(2_000);

        expect(h.state().failure).toEqual({ kind: 'run', error: null });
      });

      it('gives up on a run it cannot read five times in a row, saying so once', async () => {
        const warn = vi.spyOn(console, 'warn').mockImplementation(() => undefined);
        const h = harness();
        h.launch.mockResolvedValue(session('starting', RUN));
        const read = vi.fn().mockResolvedValueOnce(run('running')).mockRejectedValue(refusal(503));
        h.tasks.run.mockReturnValue({ fetch: read });

        h.open();
        await vi.waitFor(() => expect(h.stream.onComplete).not.toBeNull());
        h.stream.onComplete?.();
        await vi.advanceTimersByTimeAsync(8_000);
        expect(h.state().phase).toBe('launching');

        await vi.advanceTimersByTimeAsync(2_000);
        expect(h.state().failure).toEqual({ kind: 'read' });
        expect(warn).toHaveBeenCalledTimes(1);
        expect(warn).toHaveBeenCalledWith('[editor-session] run unreadable:', expect.any(String));

        const reads = read.mock.calls.length;
        await vi.advanceTimersByTimeAsync(10_000);
        expect(read).toHaveBeenCalledTimes(reads);
      });

      it.each([
        ['says stopped', vi.fn().mockResolvedValue(session('stopped'))],
        ['is gone (404)', vi.fn().mockRejectedValue(refusal(404))],
      ])('ends failed when the record, with no run to follow, %s', async (_case, read) => {
        const h = harness();
        h.launch.mockResolvedValue(session('starting'));
        h.sessions.session.mockReturnValue({ fetch: read });

        h.open();
        await vi.waitFor(() => expect(h.state().phase).toBe('launching'));
        await vi.advanceTimersByTimeAsync(2_000);

        expect(h.state().failure).toEqual({ kind: 'stopped' });
      });

      it('gives up on a record it cannot read five times in a row, before the three minutes', async () => {
        const warn = vi.spyOn(console, 'warn').mockImplementation(() => undefined);
        const h = harness();
        h.launch.mockResolvedValue(session('starting'));
        h.sessions.session.mockReturnValue({ fetch: vi.fn().mockRejectedValue(refusal(500)) });

        h.open();
        await vi.waitFor(() => expect(h.state().phase).toBe('launching'));
        await vi.advanceTimersByTimeAsync(10_000);

        expect(h.state().failure).toEqual({ kind: 'read' });
        expect(warn).toHaveBeenCalledTimes(1);
      });
    });
  });

  describe('the IDE in the frame', () => {
    const answered = (h: ReturnType<typeof harness>, index = 0): void =>
      h.frames[index]?.answer(READY);

    it('is told the theme, the token, the project and who is at the keyboard', async () => {
      const h = harness();
      h.launch.mockResolvedValue(session('running'));

      h.open();
      await vi.waitFor(() => expect(h.state().phase).toBe('ready'));

      expect(greetings(h.frames[0])[0]).toEqual({
        theme: 'light',
        workspaceId: PROJECT,
        apiToken: 'T1',
        viewer: VIEWER,
        workspaceName: 'Web',
      });
    });

    it.each([
      [DEFAULT_THEME_ID, 'light'],
      [LIGHT_THEME_ID, 'light'],
      [DARK_THEME_ID, 'dark'],
      [DRACULA_THEME_ID, 'dark'],
      [DRACULA_LARGE_THEME_ID, 'dark'],
      [undefined, 'dark'],
    ])('shows the portal theme %s as %s', async (portal, editor) => {
      const h = harness();
      h.launch.mockResolvedValue(session('running'));
      h.setTheme(portal);

      h.open();
      await vi.waitFor(() => expect(h.state().phase).toBe('ready'));

      expect(greetings(h.frames[0])[0]).toMatchObject({ theme: editor });
    });

    it('says only what it knows: no viewer without a profile, no name for an unnamed project, no token but a bearer one', async () => {
      const h = harness({ profile: null, projectName: '' });
      h.getSession.mockResolvedValue({ kind: 'cookie' });
      h.launch.mockResolvedValue(session('running'));

      h.open();
      await vi.waitFor(() => expect(h.state().phase).toBe('ready'));
      h.authEvent({ state: 'authenticated', session: { kind: 'cookie' } });

      expect(greetings(h.frames[0])[0]).toEqual({ theme: 'light', workspaceId: PROJECT });
      expect(tokens(h.frames[0])).toEqual([]);
    });

    it('says so when the session cannot be read, and starts the IDE without a token', async () => {
      const warn = vi.spyOn(console, 'warn').mockImplementation(() => undefined);
      const h = harness();
      h.getSession.mockRejectedValue(new Error('IdP unreachable'));
      h.launch.mockResolvedValue(session('running'));

      h.open();
      await vi.waitFor(() => expect(h.state().phase).toBe('ready'));

      expect(greetings(h.frames[0])[0]).not.toHaveProperty('apiToken');
      expect(tokens(h.frames[0])).toEqual([]);
      expect(warn).toHaveBeenCalledWith('[editor-session] no session for the editor:', 'IdP unreachable');
      warn.mockRestore();
    });

    it('drops the token when the session ends and tells the IDE nothing, then takes the next one', async () => {
      const h = harness();
      h.launch.mockResolvedValue(session('running'));
      h.open();
      await vi.waitFor(() => expect(h.state().phase).toBe('ready'));

      const before = told(h.frames[0]).length;
      h.authEvent({ state: 'unauthenticated' });
      expect(told(h.frames[0])).toHaveLength(before);
      // A reloaded IDE is not handed the ended session's token.
      h.frames[0]?.load();
      expect(told(h.frames[0]).slice(-1)).toEqual([{ greeting: { theme: 'light', workspaceId: PROJECT, viewer: VIEWER, workspaceName: 'Web' } }]);

      h.renewToken('T3');
      expect(told(h.frames[0]).slice(-1)).toEqual([{ token: 'T3', viewer: VIEWER, workspaceName: 'Web' }]);
    });

    it('takes no token from a read that a renewal has overtaken', async () => {
      const h = harness();
      const read = deferred<AuthSession | null>();
      h.getSession.mockReturnValue(read.promise);
      h.launch.mockResolvedValue(session('running'));
      h.open();
      await vi.waitFor(() => expect(h.state().phase).toBe('ready'));

      h.renewToken('T2');
      read.resolve({ kind: 'bearer', token: 'T1' });
      await settle();
      h.frames[0]?.load();

      expect(tokens(h.frames[0])).toEqual([
        'T2', // the renewal
        'T2', // the reload's greeting
      ]);
    });

    it('takes no token from the read of a frame that has gone', async () => {
      const h = harness();
      const first = deferred<AuthSession | null>();
      h.getSession.mockReturnValueOnce(first.promise).mockResolvedValue({ kind: 'bearer', token: 'T2' });
      h.launch.mockResolvedValue(session('running'));
      h.open();
      await vi.waitFor(() => expect(h.state().phase).toBe('ready'));

      h.editor.retry();
      await vi.waitFor(() => expect(h.frames).toHaveLength(2));
      await vi.waitFor(() => expect(h.state().phase).toBe('ready'));
      first.resolve({ kind: 'bearer', token: 'T1' });
      await settle();
      h.frames[1]?.load();

      expect(tokens(h.frames[1])).not.toContain('T1');
      expect(tokens(h.frames[1]).slice(-1)).toEqual(['T2']);
    });

    it('is told by the newest frame only, and the older one going leaves the newer in charge', async () => {
      const h = harness();
      h.ide.answers = false;
      h.launch.mockResolvedValue(session('running'));
      h.open();
      await vi.waitFor(() => expect(published()).toEqual([ADDRESS]));
      await settle();

      // Another container's frame for the same entry, while the first is still up.
      const newer = stubFrame(ADDRESS);
      h.editor.frame(newer.frame, entry(EDITOR_FRAME_ENTRY));
      newer.load();
      h.frames[0]?.answer(READY);
      expect(h.state().phase).toBe('launching');
      newer.answer(READY);
      expect(h.state().phase).toBe('ready');

      h.unmount();
      h.open(PROJECT, { ...FILE, artifactId: 'a2', path: 'README.md' });

      expect(h.state().phase).toBe('ready');
      expect(opens(newer)).toContainEqual(fileOpen('web/README.md'));
    });

    it("does not open the last project's file in the next project's IDE", async () => {
      const h = harness();
      h.launch.mockResolvedValue(session('running'));
      h.open();
      await vi.waitFor(() => expect(h.state().phase).toBe('ready'));

      h.open('p2', null);
      await vi.waitFor(() => expect(h.frames).toHaveLength(2));
      await vi.waitFor(() => expect(h.state().phase).toBe('ready'));

      expect(greetings(h.frames[1])[0]).toMatchObject({ workspaceId: 'p2' });
      expect(opens(h.frames[1])).toEqual([]);
    });

    it('is told a renewed token with the viewer, and the portal theme when it changes', async () => {
      const h = harness();
      h.launch.mockResolvedValue(session('running'));
      h.open();
      await vi.waitFor(() => expect(h.state().phase).toBe('ready'));

      h.renewToken('T2');
      h.setTheme('dracula');

      expect(told(h.frames[0]).slice(-2)).toEqual([{ token: 'T2', viewer: VIEWER, workspaceName: 'Web' }, { theme: 'dark' }]);
    });

    it('opens the file in its checkout directory, once, and again when the editor shows another', async () => {
      const h = harness();
      h.launch.mockResolvedValue(session('running'));
      h.open();
      await vi.waitFor(() => expect(h.state().phase).toBe('ready'));
      expect(opens(h.frames[0])).toEqual([fileOpen('web/src/main.ts')]);

      h.open(PROJECT, { ...FILE });
      expect(opens(h.frames[0])).toHaveLength(1);

      h.open(PROJECT, { ...FILE, artifactId: 'a2', path: 'README.md' });
      h.open(PROJECT, { ...FILE, artifactId: 'i1', kind: 'issue', path: '' });
      expect(opens(h.frames[0])).toEqual([fileOpen('web/src/main.ts'), fileOpen('web/README.md')]);
    });

    it('opens a file of a repository the project does not list by its path alone', async () => {
      const h = harness();
      h.launch.mockResolvedValue(session('running'));

      h.open(PROJECT, { ...FILE, repository: 'acme/elsewhere' });
      await vi.waitFor(() => expect(h.state().phase).toBe('ready'));

      expect(opens(h.frames[0])).toContainEqual(fileOpen('src/main.ts'));
    });

    it('opens a Studio document by its workspace and id, under its title', async () => {
      const h = harness();
      h.launch.mockResolvedValue(session('running'));

      h.open(PROJECT, DOCUMENT);
      await vi.waitFor(() => expect(h.state().phase).toBe('ready'));

      expect(opens(h.frames[0])).toEqual([documentOpen(WORKSPACE, 'd1', 'Payments PRD')]);
    });

    it('opens an untitled document without a title, so the IDE names its tab itself', async () => {
      const h = harness();
      h.launch.mockResolvedValue(session('running'));

      h.open(PROJECT, { ...DOCUMENT, path: '' });
      await vi.waitFor(() => expect(h.state().phase).toBe('ready'));

      expect(opens(h.frames[0])).toContainEqual(documentOpen(WORKSPACE, 'd1'));
    });

    it('opens a document once its workspace is known, when the IDE answered before the workspaces did', async () => {
      const h = harness();
      h.setWorkspace(null);
      h.launch.mockResolvedValue(session('running'));
      h.open(PROJECT, DOCUMENT);
      await vi.waitFor(() => expect(h.state().phase).toBe('ready'));
      expect(opens(h.frames[0])).toEqual([]);

      // The workspaces arrive, and the address is applied again with the same document.
      h.setWorkspace({ id: WORKSPACE, name: 'Acme' });
      h.open(PROJECT, DOCUMENT);

      expect(opens(h.frames[0])).toContainEqual(documentOpen(WORKSPACE, 'd1', 'Payments PRD'));
    });

    it("opens the document again in the project's own workspace, when a link named the project alone", async () => {
      const h = harness();
      h.launch.mockResolvedValue(session('running'));
      h.open(PROJECT, DOCUMENT);
      await vi.waitFor(() => expect(h.state().phase).toBe('ready'));

      // The shell started on its default workspace, then moved the address to the project's.
      h.setWorkspace({ id: 'w2', name: 'Payments' });
      h.open(PROJECT, DOCUMENT);

      expect(told(h.frames[0]).slice(-1)).toEqual([{ open: documentOpen('w2', 'd1', 'Payments PRD') }]);
    });

    it('opens another document by its id, whatever its title, and a file after it', async () => {
      const h = harness();
      h.launch.mockResolvedValue(session('running'));
      h.open(PROJECT, DOCUMENT);
      await vi.waitFor(() => expect(h.state().phase).toBe('ready'));

      h.open(PROJECT, { ...DOCUMENT });
      h.open(PROJECT, { ...DOCUMENT, artifactId: 'd2' });
      h.open(PROJECT, FILE);

      expect(opens(h.frames[0])).toEqual([
        documentOpen(WORKSPACE, 'd1', 'Payments PRD'),
        documentOpen(WORKSPACE, 'd2', 'Payments PRD'),
        fileOpen('web/src/main.ts'),
      ]);
    });

    it('hands an artifact the IDE asks for to the shell, as any artifact-open', async () => {
      const h = harness();
      const requested = vi.fn();
      const off = eventBus.on('app/context/artifact/requested', requested);
      h.launch.mockResolvedValue(session('running'));
      h.open();
      await vi.waitFor(() => expect(h.state().phase).toBe('ready'));

      h.frames[0]?.answer({ type: OPEN_ARTIFACT, kind: 'component', ref: 'cf-gears-api-gateway' });

      expect(requested).toHaveBeenCalledWith({
        projectId: PROJECT,
        kind: 'component',
        artifactId: 'cf-gears-api-gateway',
        repository: '',
        path: 'cf-gears-api-gateway',
      });
      off.unsubscribe();
    });

    it('takes the IDE for answered where no kit fills editor.connect', async () => {
      const h = harness();
      resetShellPorts();
      h.ide.answers = false;
      h.launch.mockResolvedValue(session('running'));
      h.open();
      await vi.waitFor(() => expect(h.state().phase).toBe('ready'));
      // No kit talks to the frame: the shell itself posts nothing to it.
      expect(h.frames[0]?.content.postMessage).not.toHaveBeenCalled();
    });

    it('keeps the IDE the launch named, and its capabilities', async () => {
      const h = harness();
      h.launch.mockResolvedValue({ ...session('running'), ide: { id: 'vscode', capabilities: ['open_file'] } });
      h.open();
      await vi.waitFor(() => expect(h.state().runtime).toEqual({ id: 'vscode', capabilities: ['open_file'] }));
    });

    it("attaches to the entry space-mfe declares, by the editor's frame-url property and not by its id", () => {
      const manifest = join(dirname(fileURLToPath(import.meta.url)), '../../../../kits/ide/mfe/mfe.json');
      const { entries } = JSON.parse(readFileSync(manifest, 'utf-8')) as { entries: { id: string; urlProperty?: string }[] };

      expect(entries.filter(isEditorFrame).map((declared) => declared.id)).toEqual([EDITOR_FRAME_ENTRY]);
    });

    it('attaches to a frame of a bundle built before the property had its id, and to no other frame', () => {
      expect(isEditorFrame(entry('a', EDITOR_URL_PROPERTY))).toBe(true);
      expect(isEditorFrame(entry('b', LEGACY_EDITOR_URL_PROPERTY))).toBe(true);
      expect(isEditorFrame(entry('c', 'gts.frontx.mfes.comm.shared_property.v1~acme.demo.mfe.frame_url.v1~'))).toBe(false);
      expect(isEditorFrame({})).toBe(false);
    });


    it('opens without a clone status where no kit fills the port', async () => {
      const h = harness();
      resetShellPorts();
      h.launch.mockResolvedValue(session('running'));
      h.open();
      await vi.waitFor(() => expect(h.state().phase).toBe('ready'));
      expect(h.cloneStatus).not.toHaveBeenCalled();
      expect(h.state().clones).toEqual([]);
    });

    it("attaches to the editor's frame only", () => {
      const h = harness();
      const other = stubFrame(ADDRESS);
      answersOnLoad.set(other.frame, () => h.ide.answers);

      expect(h.editor.frame(other.frame, entry('gts.frontx.mfes.mfe.entry.v1~acme.fixture.v1', 'gts.frontx.mfes.comm.shared_property.v1~acme.fixture.url.v1~'))).toBeUndefined();
      other.load();
      expect(told(other)).toEqual([]);
      expect(other.content.postMessage).not.toHaveBeenCalled();
    });

    describe('with the clock held', () => {
      beforeEach(() => vi.useFakeTimers());
      afterEach(() => vi.useRealTimers());

      it('opens the IDE once more 30 s after its frame loaded in silence and says so, then fails as unanswered two minutes after the new frame loaded; a late answer still opens it', async () => {
        const h = harness();
        h.ide.answers = false;
        h.ide.loads = false;
        const warn = vi.spyOn(console, 'warn').mockImplementation(() => undefined);
        h.launch.mockResolvedValue(session('running'));
        h.sessions.session.mockReturnValue({ fetch: () => Promise.resolve(session('running')) });
        h.open();
        await vi.waitFor(() => expect(published()).toEqual([ADDRESS]));

        // Still loading past two minutes from the address: nothing is drawn again, nothing fails.
        await vi.advanceTimersByTimeAsync(ANSWER_DEADLINE_MS + 10_000);
        expect(h.state()).toMatchObject({ phase: 'launching', reloaded: false });
        h.frames[0]?.load();
        await vi.advanceTimersByTimeAsync(RELOAD_AFTER_LOAD_MS - 1_000);
        expect(h.launch).toHaveBeenCalledTimes(1);
        expect(h.state().reloaded).toBe(false);
        await vi.advanceTimersByTimeAsync(1_000);
        // The session asked for again, and a new frame on what came back.
        expect(h.launch).toHaveBeenCalledTimes(2);
        expect(published()).toEqual([ADDRESS, null, ADDRESS]);
        expect(h.frames).toHaveLength(2);
        expect(h.state()).toMatchObject({ phase: 'launching', reloaded: true });
        expect(warn).toHaveBeenCalledWith(expect.stringContaining('opening the IDE once more'));

        // The new frame loads 20 s later; it is not drawn again, and fails two minutes after its load.
        await vi.advanceTimersByTimeAsync(20_000);
        h.frames[1]?.load();
        await vi.advanceTimersByTimeAsync(ANSWER_DEADLINE_MS - 1_000);
        expect(h.launch).toHaveBeenCalledTimes(2);
        expect(h.state().phase).toBe('launching');
        await vi.advanceTimersByTimeAsync(1_000);
        expect(h.state().failure).toEqual({ kind: 'unanswered' });
        await vi.advanceTimersByTimeAsync(FRAME_DEADLINE_MS);
        expect(h.launch).toHaveBeenCalledTimes(2);
        expect(h.frames).toHaveLength(2);

        answered(h, 1);
        expect(h.state().phase).toBe('ready');
      });

      it('waits for a frame that is still loading: one that loads after 50 s and answers 8 s later opens, never drawn again', async () => {
        const h = harness();
        h.ide.answers = false;
        h.ide.loads = false;
        h.launch.mockResolvedValue(session('running'));
        h.sessions.session.mockReturnValue({ fetch: () => Promise.resolve(session('running')) });
        h.open();
        await vi.waitFor(() => expect(published()).toEqual([ADDRESS]));

        // A slow link: the IDE's bundle is still coming in.
        await vi.advanceTimersByTimeAsync(50_000);
        expect(h.state()).toMatchObject({ phase: 'launching', reloaded: false });
        h.frames[0]?.load();
        // Its frontend starts, then its plugins, then it answers.
        await vi.advanceTimersByTimeAsync(8_000);
        expect(h.state().phase).toBe('launching');
        answered(h);

        expect(h.state()).toMatchObject({ phase: 'ready', reloaded: false });
        await vi.advanceTimersByTimeAsync(FRAME_DEADLINE_MS);
        expect(h.state().phase).toBe('ready');
        expect(h.launch).toHaveBeenCalledTimes(1);
        expect(h.frames).toHaveLength(1);
        expect(published()).toEqual([ADDRESS]);
      });

      it('fails a frame that never loads five minutes after it was made, without drawing it again', async () => {
        const h = harness();
        h.ide.answers = false;
        h.ide.loads = false;
        h.launch.mockResolvedValue(session('running'));
        h.open();
        await vi.waitFor(() => expect(published()).toEqual([ADDRESS]));

        await vi.advanceTimersByTimeAsync(FRAME_DEADLINE_MS - 1_000);
        expect(h.state()).toMatchObject({ phase: 'launching', reloaded: false });
        await vi.advanceTimersByTimeAsync(1_000);
        expect(h.state().failure).toEqual({ kind: 'unanswered' });
        expect(h.launch).toHaveBeenCalledTimes(1);
        expect(h.frames).toHaveLength(1);
        expect(published()).toEqual([ADDRESS]);
      });

      it("is not drawn again while its frame keeps loading, as the gate's splash does over an IDE that never comes up, and fails five minutes after it was made", async () => {
        const h = harness();
        h.ide.answers = false;
        h.ide.loads = false;
        h.launch.mockResolvedValue(session('running'));
        h.sessions.session.mockReturnValue({ fetch: () => Promise.resolve(session('running')) });
        h.open();
        await vi.waitFor(() => expect(published()).toEqual([ADDRESS]));

        // The splash refreshes itself every two seconds; each refresh is a load.
        for (let elapsed = 0; elapsed < FRAME_DEADLINE_MS - 2_000; elapsed += 2_000) {
          h.frames[0]?.load();
          await vi.advanceTimersByTimeAsync(2_000);
        }
        expect(h.state()).toMatchObject({ phase: 'launching', reloaded: false });
        h.frames[0]?.load();
        await vi.advanceTimersByTimeAsync(2_000);
        expect(h.state().failure).toEqual({ kind: 'unanswered' });
        expect(h.launch).toHaveBeenCalledTimes(1);
        expect(h.frames).toHaveLength(1);
      });

      it('opens the IDE once more as soon as a frame that loaded late shows a session that is gone', async () => {
        const h = harness();
        h.ide.answers = false;
        h.ide.loads = false;
        vi.spyOn(console, 'warn').mockImplementation(() => undefined);
        h.launch.mockResolvedValue(session('running'));
        h.sessions.session.mockReturnValue({ fetch: () => Promise.reject(refusal(404)) });
        h.open();
        await vi.waitFor(() => expect(published()).toEqual([ADDRESS]));
        await vi.advanceTimersByTimeAsync(50_000);
        expect(h.sessions.session).not.toHaveBeenCalled();

        // The proxy's "no such IDE session" page: no grace for it.
        h.frames[0]?.load();
        await vi.waitFor(() => expect(published()).toEqual([ADDRESS, null, ADDRESS]));
        expect(h.launch).toHaveBeenCalledTimes(2);
        expect(h.state()).toMatchObject({ phase: 'launching', reloaded: true });
      });

      it('does not call a session unanswered while its launch is still out', async () => {
        const h = harness();
        h.ide.answers = false;
        h.launch.mockResolvedValue(session('running'));
        h.open();
        await vi.waitFor(() => expect(published()).toEqual([ADDRESS]));
        answered(h);

        // Coming back while the session has to start again: the old address mounts at once.
        const relaunch = deferred<ReturnType<typeof session>>();
        h.launch.mockReturnValue(relaunch.promise);
        h.leave();
        h.unmount();
        h.open();
        h.mount();
        await vi.advanceTimersByTimeAsync(ANSWER_DEADLINE_MS * 2);
        expect(h.state().phase).toBe('launching');

        relaunch.resolve(session('running'));
        await vi.advanceTimersByTimeAsync(NEVER_ANSWERS_MS);
        expect(h.state().failure).toEqual({ kind: 'unanswered' });
      });

      it('sets no deadline for a launch that ends after the member left, and waits again on the way back', async () => {
        const h = harness();
        h.ide.answers = false;
        const first = deferred<ReturnType<typeof session>>();
        h.launch.mockReturnValueOnce(first.promise).mockResolvedValue(session('running'));
        h.open();
        await vi.waitFor(() => expect(h.launch).toHaveBeenCalledTimes(1));

        h.leave();
        h.unmount();
        first.resolve(session('running'));
        await vi.advanceTimersByTimeAsync(ANSWER_DEADLINE_MS * 2);
        expect(published()).toEqual([ADDRESS]);
        expect(h.state().phase).toBe('launching');

        h.open();
        h.mount();
        await vi.advanceTimersByTimeAsync(NEVER_ANSWERS_MS);
        expect(h.state().failure).toEqual({ kind: 'unanswered' });
      });

      it('is launching again while the IDE reloads, and unanswered if it never comes back', async () => {
        const h = harness();
        h.launch.mockResolvedValue(session('running'));
        h.open();
        await vi.waitFor(() => expect(h.state().phase).toBe('ready'));

        h.ide.answers = false;
        h.frames[0]?.load();
        expect(h.state().phase).toBe('launching');

        await vi.advanceTimersByTimeAsync(NEVER_ANSWERS_MS);
        expect(h.state().failure).toEqual({ kind: 'unanswered' });
      });

      it('gives Try again a new frame', async () => {
        const h = harness();
        h.ide.answers = false;
        h.launch.mockResolvedValue(session('running'));
        h.open();
        await vi.waitFor(() => expect(published()).toEqual([ADDRESS]));
        await vi.advanceTimersByTimeAsync(NEVER_ANSWERS_MS);
        expect(h.state().failure).toEqual({ kind: 'unanswered' });

        h.ide.answers = true;
        h.editor.retry();
        await vi.waitFor(() => expect(h.state().phase).toBe('ready'));

        // The one reload, then Try again's frame; the notice goes with the answer.
        expect(published()).toEqual([ADDRESS, null, ADDRESS, null, ADDRESS]);
        expect(h.frames).toHaveLength(3);
        expect(h.state().reloaded).toBe(false);
      });

      it('opens the IDE once more at once when the session under the frame is gone, on the fresh address', async () => {
        const h = harness();
        h.ide.answers = false;
        vi.spyOn(console, 'warn').mockImplementation(() => undefined);
        // A launch that reused a session being stopped: up, then gone under the frame (proxy 404).
        h.launch.mockResolvedValueOnce(session('running'));
        h.sessions.session.mockReturnValue({ fetch: () => Promise.reject(refusal(404)) });
        const FRESH = 'https://ide.test/studio/s1/?token=fresh';
        h.launch.mockResolvedValueOnce({ ...session('running'), url: FRESH });
        h.open();
        await vi.waitFor(() => expect(published()).toEqual([ADDRESS, null, FRESH]));
        expect(h.state().reloaded).toBe(true);

        // The fresh frame answers: no second reload, the notice gone.
        h.sessions.session.mockReturnValue({ fetch: () => Promise.resolve(session('running')) });
        answered(h, 1);
        expect(h.state()).toMatchObject({ phase: 'ready', reloaded: false });
        await vi.advanceTimersByTimeAsync(NEVER_ANSWERS_MS);
        expect(h.launch).toHaveBeenCalledTimes(2);
      });
    });
  });
});
