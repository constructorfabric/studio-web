// Internal server-to-server control API for the Theia node backend (ADR-0022).
//
// Mounts POST routes under /internal/theia/v1 that mirror the v1 slice of
// `StudioRuntimeService`, so studio-backend's `studio-theia` gear can drive the
// IDE from the server side. This is NOT the browser RPC surface: it is a
// separate, S2S-token-gated HTTP API. It stays dormant unless
// STUDIO_THEIA_S2S_TOKEN is present in the container environment (injected by
// the studio-session gear), so a normal IDE session is unaffected.
//
// The wire shapes are the camelCase subset in
// `studio-backend/docs/theia-bridge-contract-v1.md`; responses that are already
// a superset of that subset (operation snapshots, deltas) are passed through,
// while `getSession` / `getRepositories` are mapped to the subset explicitly.

import * as express from '@theia/core/shared/express';

import {
    EnqueueStudioOperationRequest,
    EnqueueStudioOperationResponse,
    StudioOperationDeltaRequest,
    StudioOperationDeltaResponse,
    StudioOperationSnapshot,
    StudioRepositoryDescriptor,
    StudioNotifyEditorRequest,
    StudioNotifyEditorResult,
    StudioOpenInEditorRequest,
    StudioOpenInEditorResult,
    StudioOpenDocumentRequest,
    StudioOpenDocumentResult,
    StudioKitInstallRequest,
    StudioKitInstallResult,
    StudioRetryOperationRequest,
    StudioRuntimeSession
} from '../common/studio-protocol';
import { IDE_CONTROL, IDE_PROTOCOL_VERSION, THEIA_CAPABILITIES } from '../common/ide-bridge-names';
import { AgentHarness, AgentNotAllowedError, AgentRuns, AgentSandbox } from './agent-runs';
import { WorkspaceFileRead } from './transfer-read';

export const STUDIO_CONTROL_BASE_PATH = IDE_CONTROL.v1.path;
export const STUDIO_CONTROL_TOKEN_HEADER = IDE_CONTROL.v1.header;
export const STUDIO_CONTROL_TOKEN_ENV = IDE_CONTROL.v1.tokenEnv;

/** The most `readFile` hands over in one answer, whatever the backend asks. */
export const READ_FILE_MAX_BYTES = 25 * 1024 * 1024;

export interface StudioControlRuntimeStatus {
    readonly ready: boolean;
    readonly workspaceMode: string;
    readonly activeClients: number;
    /** Seconds since a browser last had the IDE open; 0 while one has. */
    readonly idleSecs: number;
    readonly lastEventSequence: number;
    readonly version: string;
}

/** The endpoint capabilities the control API needs, decoupled from the class. */
export interface StudioControlContext {
    workspaceId(): string;
    runtimeStatus(): StudioControlRuntimeStatus;
    getSession(): Promise<StudioRuntimeSession>;
    getRepositories(): Promise<readonly StudioRepositoryDescriptor[]>;
    /**
     * Repository id of the project's own repository -- the configured
     * repository root. Undefined only when the registry has not registered
     * it. Kept beside `getRepositories` rather than on the descriptor
     * because the registry is the single authority on which working tree is
     * the project, and `StudioRepositoryDescriptor` is constructed in a
     * dozen places that have no way to know.
     */
    projectRepositoryId(): string | undefined;
    enqueueOperation(request: EnqueueStudioOperationRequest): Promise<EnqueueStudioOperationResponse>;
    getOperationDeltas(request: StudioOperationDeltaRequest): Promise<StudioOperationDeltaResponse>;
    retryOperation(request: StudioRetryOperationRequest): Promise<StudioOperationSnapshot>;
    openInEditor(request: StudioOpenInEditorRequest): Promise<StudioOpenInEditorResult>;
    notifyEditor(request: StudioNotifyEditorRequest): Promise<StudioNotifyEditorResult>;
    openDocument(request: StudioOpenDocumentRequest): Promise<StudioOpenDocumentResult>;
    installKit(request: StudioKitInstallRequest): Promise<StudioKitInstallResult>;
    /**
     * One workspace file for the backend's reviewed download (#1305), at most
     * `maxBytes`. Absent: the control API answers `readFile` with 404.
     */
    readFile?(relativePath: string, maxBytes: number): Promise<WorkspaceFileRead>;
}

/**
 * Mount the control API on `app`, at both protocol versions (ADR-0080 §4):
 *
 * - v1, `/internal/theia/v1` with `X-CFS-Theia-Token`, the token from
 *   STUDIO_THEIA_S2S_TOKEN — what every backend so far dials;
 * - v2, `/internal/ide/v2` with `X-CFS-Ide-Token`, the token from
 *   STUDIO_IDE_CONTROL_TOKEN, else the v1 one — the IDE-neutral spelling a
 *   VS Code session serves too.
 *
 * The same handlers answer both. Returns `false` (and mounts nothing) when no
 * token is configured, leaving the IDE untouched. Both versions share one set
 * of agent runs (ADR-0082), so a run started on one is read on the other.
 */
export function mountStudioControlApi(
    app: express.Application,
    context: StudioControlContext,
    agentRuns: AgentRuns = new AgentRuns()
): boolean {
    const legacy = (process.env[IDE_CONTROL.v1.tokenEnv] ?? '').trim();
    const neutral = (process.env[IDE_CONTROL.v2.tokenEnv] ?? '').trim() || legacy;
    if (legacy) {
        app.use(IDE_CONTROL.v1.path, controlRouter(context, legacy, IDE_CONTROL.v1.header, agentRuns));
    }
    if (neutral) {
        app.use(IDE_CONTROL.v2.path, controlRouter(context, neutral, IDE_CONTROL.v2.header, agentRuns));
    }
    return !!(legacy || neutral);
}

/** What `getRuntimeStatus` adds for a v2 caller: which IDE this is and what it does. */
export function theiaRuntimeStatus(status: StudioControlRuntimeStatus): StudioControlRuntimeStatus & {
    runtime: 'theia'; protocol: number; capabilities: readonly string[];
} {
    return { ...status, runtime: 'theia', protocol: IDE_PROTOCOL_VERSION, capabilities: THEIA_CAPABILITIES };
}

function controlRouter(
    context: StudioControlContext,
    token: string,
    header: string,
    agentRuns: AgentRuns
): express.Router {
    const router = express.Router();
    router.use(express.json({ limit: '2mb' }));

    // S2S token gate. The browser never holds this token, so serving the
    // control API on the session's own port stays safe for the MVP.
    router.use((req, res, next) => {
        const presented = (req.header(header) ?? '').trim();
        if (!presented || presented !== token) {
            res.status(401).json({ error: 'invalid or missing control token' });
            return;
        }
        next();
    });

    handle(router, '/getRuntimeStatus', async () => theiaRuntimeStatus(context.runtimeStatus()));

    handle(router, '/getSession', async () => {
        const session = await context.getSession();
        return {
            actorId: session.actorId,
            workspaceId: session.workspaceId,
            workspaceRootName: session.workspaceRootName,
            gitMode: session.git.mode
        };
    });

    // `kind` tells the portal which working tree is the project itself: the
    // repository at the configured repository root -- the single checkout in a
    // classic workspace, an adopted root repository where there is one. A
    // managed workspace whose root is a plain directory has no such repository,
    // and then every entry is a `source`: the portal must be able to offer a
    // choice without one. It is the default target for project-level operations --
    // `.cf-studio-kit.toml` lives there -- so a caller that offers a choice needs
    // to be able to preselect it, and one that offers none needs to know what the
    // node will pick. Derived here from the registry rather than read off the
    // descriptor: the registry is the only component that knows the configured
    // root, and the descriptor is built in places that do not.
    handle(router, '/getRepositories', async () => {
        const repositories = await context.getRepositories();
        const projectRepositoryId = context.projectRepositoryId();
        return repositories.map(repository => ({
            repositoryId: repository.repositoryId,
            fingerprint: repository.fingerprint,
            rootUri: repository.rootUri,
            label: repository.label,
            gitMode: repository.git.mode,
            kind: repository.repositoryId === projectRepositoryId ? 'project' : 'source'
        }));
    });

    handle(router, '/enqueueOperation', async req => context.enqueueOperation({
        workspaceId: context.workspaceId(),
        repositoryId: asString(req.body?.repositoryId),
        relativePath: asString(req.body?.relativePath),
        languageId: 'markdown',
        contentHash: asString(req.body?.contentHash),
        idempotencyKey: asString(req.body?.idempotencyKey),
        savedAt: asString(req.body?.savedAt)
    }));

    handle(router, '/getOperationDeltas', async req =>
        context.getOperationDeltas({ afterSequence: asNumber(req.body?.afterSequence) }));

    handle(router, '/retryOperation', async req =>
        context.retryOperation({ operationId: asString(req.body?.operationId) }));

    // openInEditor reveals a file in the running IDE. The node backend cannot
    // drive the editor itself, so the endpoint broadcasts onOpenInEditor to the
    // browser clients; `opened` reports whether any browser client received it.
    handle(router, '/openInEditor', async req => context.openInEditor({
        relativePath: asString(req.body?.relativePath),
        preview: asBoolean(req.body?.preview)
    }));

    // notifyEditor shows a message in the running IDE. Display-only, so the
    // only validation is the level: anything the backend has not heard of is
    // information rather than a refusal, since this crosses a version boundary.
    handle(router, '/notifyEditor', async req => context.notifyEditor({
        level: asLevel(req.body?.level),
        message: asString(req.body?.message),
        detail: optionalString(req.body?.detail),
        link: optionalString(req.body?.link),
        source: optionalString(req.body?.source)
    }));

    // openDocument opens a portal document (the `studio-doc:` resolver) in the
    // running IDE — the backend-channel twin of the frame's openDocument. A
    // `content` the caller sends is ignored: Theia reads the row itself.
    handle(router, '/openDocument', async req => context.openDocument({
        workspaceId: asString(req.body?.workspaceId),
        documentId: asString(req.body?.documentId),
        title: optionalString(req.body?.title)
    }));

    handle(router, '/installKit', async req => context.installKit({
        kitSlug: asString(req.body?.kitSlug),
        version: asString(req.body?.version),
        repositoryId: optionalString(req.body?.repositoryId),
        shelfFiles: req.body?.shelfFiles
    }));

    // readFile hands the backend one workspace file for a download a reviewer
    // approves (#1305). Only the backend holds this API's token; the browser's
    // own download endpoint is refused by the backend's proxy where transfers
    // are reviewed.
    const readFile = context.readFile?.bind(context);
    if (readFile) {
        handle(router, '/readFile', async req => readFile(
            asString(req.body?.path),
            Math.max(0, Math.min(asNumber(req.body?.maxBytes), READ_FILE_MAX_BYTES))
        ));
    }

    // agentAsk starts a turn of the IDE's own coding agent for a caller outside
    // the IDE (ADR-0082) and answers at once; agentRun reads where it stands.
    // The backend sends the caller's token and subject id; a run is read back
    // only by the subject that started it.
    handle(router, '/agentAsk', async req => agentRuns.ask({
        prompt: asString(req.body?.prompt),
        token: asString(req.body?.token),
        owner: asString(req.body?.owner),
        threadId: optionalString(req.body?.threadId),
        sandbox: asSandbox(req.body?.sandbox),
        agent: asAgent(req.body?.agent)
    }));

    handle(router, '/agentRun', async req => agentRuns.get({
        runId: asString(req.body?.runId),
        owner: asString(req.body?.owner)
    }));

    return router;
}

/** The harness asked for by name; anything else is the session's default. */
function asAgent(value: unknown): AgentHarness | undefined {
    return value === 'opencode' || value === 'codex' ? value : undefined;
}

/** `workspace-write` only when asked for by name; anything else reads. */
function asSandbox(value: unknown): AgentSandbox {
    return value === 'workspace-write' ? 'workspace-write' : 'read-only';
}

function handle(
    router: express.Router,
    path: string,
    body: (req: express.Request) => Promise<unknown>
): void {
    router.post(path, (req, res) => {
        body(req)
            .then(result => res.json(result))
            .catch(error => {
                const message = error instanceof Error ? error.message : String(error);
                if (error instanceof AgentNotAllowedError) {
                    res.status(403).json({ error: message, code: error.code });
                    return;
                }
                res.status(502).json({ error: message });
            });
    });
}

function asString(value: unknown): string {
    return typeof value === 'string' ? value : '';
}

function optionalString(value: unknown): string | undefined {
    const parsed = asString(value).trim();
    return parsed || undefined;
}

function asNumber(value: unknown): number {
    const parsed = Number(value);
    return Number.isFinite(parsed) ? parsed : 0;
}

function asBoolean(value: unknown): boolean {
    return value === true;
}

/**
 * The notification level, defaulting to `info`.
 *
 * A level this build does not know is information, not a refusal: the sender is
 * a backend that may be newer than this container, and dropping its message
 * over a word would be the wrong trade.
 */
function asLevel(value: unknown): StudioNotifyEditorRequest['level'] {
    switch (asString(value).trim().toLowerCase()) {
        case 'error':
            return 'error';
        case 'warn':
        case 'warning':
            return 'warn';
        default:
            return 'info';
    }
}
