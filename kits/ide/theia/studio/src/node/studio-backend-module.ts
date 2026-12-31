import * as path from 'path';
import * as express from '@theia/core/shared/express';
import { ContainerModule } from '@theia/core/shared/inversify';
import { mountStudioControlApi } from './studio-control-api';
import { readWorkspaceFile } from './transfer-read';
import { DesktopStudioContribution } from './desktop-studio-contribution';
import { DesktopAssistantsContribution } from './desktop-assistants';
import { DesktopKitsContribution } from './desktop-kits';
import { DesktopPluginDeployerHandler } from './desktop-plugin-uninstall';
import { PluginDeployerHandlerImpl } from '@theia/plugin-ext/lib/hosted/node/plugin-deployer-handler-impl';
import { StudioEventForwarder, resolveForwarderConfig } from './studio-event-forwarder';
import { BackendApplicationContribution } from '@theia/core/lib/node';
import { ConnectionContainerModule } from '@theia/core/lib/node/messaging/connection-container-module';
import { OpenCodeRelay, guardDirectory, openCodeConnectionModule } from './open-code-relay';
import { GitTokenBroker, gitTokenConnectionModule } from './git-token-broker';
import { AgentRuns, loadCodex } from './agent-runs';
import { OpenCodeAsk } from './opencode-ask';
import { ConnectionHandler, Disposable, DisposableCollection, RpcConnectionHandler } from '@theia/core/lib/common';
import {
    StudioRuntimeService,
    studioRuntimeServicePath,
    type EnqueueStudioOperationRequest,
    type StudioAuditDeltaRequest,
    type StudioOperationDeltaRequest,
    type StudioNotifyEditorRequest,
    type StudioNotifyEditorResult,
    type StudioOpenInEditorRequest,
    type StudioOpenInEditorResult,
    type StudioOpenDocumentRequest,
    type StudioOpenDocumentResult,
    type StudioRetryOperationRequest,
    type StudioRuntimeClient,
    type StudioWorkspaceRequest
} from '../common/studio-protocol';
import {
    WORKSPACE_PROTOCOL_SCHEMA_VERSION,
    type WorkspaceMigrationActivateRequest,
    type WorkspaceMigrationRequest,
    type WorkspaceMigrationRollbackRequest,
    type WorkspaceMigrationStatusResponse,
    type ConfirmWorkspaceSyncRequest,
    type CreateWorkspaceConfigRequest,
    type DetectContainingWorkspaceRepositoryRequest,
    type ReadWorkspaceRawTomlRequest,
    type ReadWorkspaceRawTomlResponse,
    type RemoveWorkspaceSourceRequest,
    type RenameWorkspaceRequest,
    type RetryWorkspaceJobRequest,
    type SaveWorkspaceRawTomlRequest,
    type StartWorkspaceSyncRequest,
    type UpdateWorkspaceConfigRequest,
    type UpdateWorkspaceSuggestionRequest,
    type WorkspaceConfigConflict,
    type WorkspaceConfigMutationResponse,
    type WorkspaceConfiguredSource,
    type WorkspaceDiagnostic,
    type WorkspacePostMutationSyncRequest,
    type WorkspaceRepositorySuggestion,
    type WorkspaceScanRequest,
    type WorkspaceScanResponse,
    type WorkspaceSnapshot,
    type WorkspaceSnapshotRequest,
    type WorkspaceSnapshotResponse,
    type WorkspaceSyncResponse
} from '../common/workspace-protocol';
import {
    WorkspaceGraphService,
    workspaceGraphServicePath,
    type WorkspaceGraphClient
} from '../common/graph-model';
import { StudioRuntimeConfigService, createBrowserSession } from './studio-runtime-config';
import { IdeGateCheck } from './ide-gate';
import { WsRequestValidatorContribution } from '@theia/core/lib/node/ws-request-validators';
import { WorkspaceBoundary } from './workspace-boundary';
import { GitExecutor } from './git-executor';
import { OrcaCli } from './orca-cli';
import { OrcaServiceImpl } from './orca-service';
import { StudioCliServiceImpl } from './studio-cli-service';
import { studioCliServicePath, type StudioCliService } from '../common/studio-cli-protocol';
import { orcaServicePath, type OrcaService } from '../common/orca-protocol';
import { OrcaTerminalBridge } from './orca-terminal-bridge';
import { orcaTerminalServicePath, type OrcaTerminalClient } from '../common/orca-terminal-protocol';
import { GitPublishService } from './git-publish-service';
import { OperationJournal } from './operation-journal';
import { RepositoryOperationQueue } from './repository-operation-queue';
import { RepositoryDiscoveryService } from './repository-discovery-service';
import { RepositoryRegistry } from './repository-registry';
import { CfsMapRunner, CfsMapRunnerImpl } from './cfs-map-runner';
import { KitInstaller, KitInstallerImpl } from './kit-installer';
import { WorkspaceGraphServiceImpl } from './workspace-graph-service';
import {
    CANONICAL_WORKSPACE_CONFIG_FILENAME,
    type WorkspaceSourceEntry,
    WorkspaceConfigService
} from './workspace-config-service';
import {
    WorkspaceConfigMutationService,
    type WorkspaceConfigMutationResult
} from './workspace-config-mutation-service';
import { WorkspaceDiscoveryService } from './workspace-discovery-service';
import { WorkspaceGitService } from './workspace-git-service';
import { WorkspaceMigrationService, type WorkspaceStartupMode } from './workspace-migration-service';
import { WorkspaceSourceRegistry } from './workspace-source-registry';
import { WorkspaceSyncOrchestrator } from './workspace-sync-orchestrator';
import { MarkdownDiffGitServiceImpl } from './markdown-diff-git-service';
import { DocumentShareServiceImpl } from './document-share-service';
import { documentShareServicePath, type DocumentShareService } from '../common/document-share-protocol';
import { markdownDiffGitServicePath, type MarkdownDiffGitService } from '../common/markdown-diff-git-protocol';
import { SessionDelegationContribution } from './session-delegation-contribution';
import { sessionDelegationServicePath, type SessionDelegationClient } from '../common/session-delegation-protocol';

type WorkspaceRuntimeMode = WorkspaceStartupMode;

export class StudioRuntimeEndpoint implements StudioRuntimeService, BackendApplicationContribution {
    protected readonly clients = new Set<StudioRuntimeClient>();
    // Browser windows connected right now, and when the last one left -- from
    // construction, which is the session's boot, until one ever connects. The
    // event forwarder is a client too but no browser, so `clients` cannot
    // say this. studio-session's reaper stops a session that has gone
    // without a browser for long enough (`idle_session_secs`): the portal
    // starts sessions ahead of a click, and most of those clicks never come.
    protected browsers = 0;
    protected browserlessSince = Date.now();
    protected readonly toDispose = new DisposableCollection();
    protected runtimeMode: WorkspaceRuntimeMode = 'legacy';
    protected canonicalConfigPath = '';
    protected workspaceRoot = '';
    // Bridge status (ADR-0022): set once onStart completes; the max operation
    // sequence observed, so the control API's runtime status is cheap.
    protected started = false;
    protected lastEventSequence = 0;

    constructor(
        protected readonly runtimeConfigService: StudioRuntimeConfigService,
        protected readonly workspaceBoundary: WorkspaceBoundary,
        protected readonly operationQueue: RepositoryOperationQueue,
        protected readonly repositoryDiscovery: RepositoryDiscoveryService,
        protected readonly repositoryRegistry: RepositoryRegistry,
        protected readonly workspaceConfigService: WorkspaceConfigService,
        protected readonly workspaceConfigMutationService: WorkspaceConfigMutationService,
        protected readonly workspaceMigrationService: WorkspaceMigrationService,
        protected readonly workspaceSourceRegistry: WorkspaceSourceRegistry,
        protected readonly workspaceDiscoveryService: WorkspaceDiscoveryService,
        protected readonly workspaceSyncOrchestrator: WorkspaceSyncOrchestrator,
        protected readonly kitInstaller: KitInstallerImpl,
        protected readonly openCodeRelay?: OpenCodeRelay
    ) { }

    async onStart(): Promise<void> {
        const config = this.runtimeConfigService.getConfig();
        this.workspaceRoot = config.workspaceRoot;
        this.canonicalConfigPath = path.join(path.resolve(config.workspaceRoot), CANONICAL_WORKSPACE_CONFIG_FILENAME);
        await this.workspaceBoundary.initialize(config);

        await this.workspaceMigrationService.initialize(config.workspaceRoot, path.join(config.dataDir, 'workspace-migration'));
        const loadResult = await this.workspaceConfigService.load(config.workspaceRoot);
        this.runtimeMode = this.workspaceMigrationService.getStartupMode();
        await this.configureRepositoryMembership(loadResult);

        await this.workspaceSyncOrchestrator.initialize();
        this.toDispose.push(Disposable.create(
            this.operationQueue.subscribe(event => {
                this.lastEventSequence = Math.max(this.lastEventSequence, event.sequence);
                this.broadcast(client => {
                    client.onOperationEvent(event);
                    const auditEntry = this.operationQueue.getAuditEntriesAfter(event.sequence - 1).entries[0];
                    if (auditEntry) {
                        client.onAuditEvent?.(auditEntry);
                    }
                });
            })
        ));
        this.toDispose.push(this.repositoryRegistry.onDidChangeRepositories(repositories =>
            this.broadcast(client => client.onRepositoriesChanged(repositories))
        ));
        this.toDispose.push(this.workspaceSyncOrchestrator.onDidChangeSnapshot(snapshot =>
            this.broadcast(client => client.onWorkspaceSnapshotChanged?.(this.decorateSnapshot(snapshot)))
        ));
        this.toDispose.push(this.workspaceSyncOrchestrator.onDidChangeActivity(event =>
            this.broadcast(client => client.onWorkspaceActivityEvent?.(event))
        ));
        const forwarderConfig = resolveForwarderConfig(config.workspaceId);
        if (forwarderConfig) {
            const forwarder = new StudioEventForwarder(forwarderConfig);
            this.addClient(forwarder);
            this.toDispose.push(Disposable.create(() => this.removeClient(forwarder)));
        }
        await this.operationQueue.initialize();
        this.started = true;
    }

    /**
     * Mount the internal S2S control API (ADR-0022). Dormant unless the
     * STUDIO_THEIA_S2S_TOKEN is set, so a normal IDE session is unaffected.
     */
    configure(app: express.Application): void {
        mountStudioControlApi(app, {
            workspaceId: () => this.runtimeConfigService.getConfig().workspaceId,
            runtimeStatus: () => ({
                ready: this.started,
                workspaceMode: this.runtimeMode,
                activeClients: this.clients.size,
                idleSecs: this.idleSecs(),
                lastEventSequence: this.lastEventSequence,
                version: (process.env.STUDIO_THEIA_VERSION ?? '').trim() || 'dev'
            }),
            getSession: () => this.getSession(),
            getRepositories: () => this.getRepositories(),
            projectRepositoryId: () =>
                this.repositoryRegistry.projectRepository?.descriptor.repositoryId,
            enqueueOperation: request => this.enqueueOperation(request),
            getOperationDeltas: request => this.getOperationDeltas(request),
            retryOperation: request => this.retryOperation(request),
            openInEditor: request => this.openInEditor(request),
            notifyEditor: request => this.notifyEditor(request),
            openDocument: request => this.openDocument(request),
            installKit: request => this.kitInstaller.install(request, this.repositoryRegistry),
            readFile: (relativePath, maxBytes) => readWorkspaceFile(this.workspaceRoot, relativePath, maxBytes)
        }, new AgentRuns(loadCodex, process.env, () => new Date(),
            // An outside client's turn on OpenCode (ADR-0094 D11, #1319), on the IDE chat's relay.
            this.openCodeRelay ? new OpenCodeAsk(this.openCodeRelay, () => guardDirectory()) : undefined));
    }

    async getSession() {
        return createBrowserSession(this.runtimeConfigService.getConfig());
    }

    async getRepositories() {
        return this.repositoryRegistry.descriptors;
    }

    async openInEditor(request: StudioOpenInEditorRequest): Promise<StudioOpenInEditorResult> {
        // Broadcast to the runtime clients; browser clients open the file, the
        // event forwarder (no onOpenInEditor) is skipped. `delivered` counts the
        // clients that can act on it, so a session with no open browser tab
        // reports opened:false instead of a false positive.
        let delivered = 0;
        this.broadcast(client => {
            if (client.onOpenInEditor) {
                client.onOpenInEditor(request);
                delivered++;
            }
        });
        return { opened: delivered > 0, resolvedRelativePath: request.relativePath };
    }

    /**
     * Show a Studio-originated message in this session's IDE.
     *
     * Same shape as `openInEditor` and for the same reason: the node backend
     * has no UI, so the message goes to the browser clients and `shown`
     * reports whether any of them could act on it. A session whose tab nobody
     * has open answers `shown: false` rather than pretending.
     */
    async notifyEditor(request: StudioNotifyEditorRequest): Promise<StudioNotifyEditorResult> {
        let delivered = 0;
        this.broadcast(client => {
            if (client.onNotifyEditor) {
                client.onNotifyEditor(request);
                delivered++;
            }
        });
        return { shown: delivered > 0 };
    }

    /** Open a portal document in the browser clients; same shape as `openInEditor`. */
    async openDocument(request: StudioOpenDocumentRequest): Promise<StudioOpenDocumentResult> {
        if (!request.workspaceId || !request.documentId) {
            return { opened: false };
        }
        let delivered = 0;
        this.broadcast(client => {
            if (client.onOpenDocument) {
                client.onOpenDocument(request);
                delivered++;
            }
        });
        return { opened: delivered > 0 };
    }

    async resolveWorkspacePath(request: StudioWorkspaceRequest) {
        const resolved = await this.workspaceBoundary.resolveWorkspaceLocation(request);
        if (!resolved.location.exists) {
            return resolved.location;
        }
        const owner = this.repositoryRegistry.resolveOwnerForCanonicalPath(resolved.absolutePath);
        return {
            ...resolved.location,
            repositoryId: owner.descriptor.repositoryId,
            repositoryFingerprint: owner.descriptor.fingerprint,
            repositoryRootUri: owner.descriptor.rootUri,
            repositoryRelativePath: toRepositoryRelativePath(
                owner.canonicalRoot,
                resolved.absolutePath,
                resolved.location.isDirectory
            )
        };
    }

    /** A browser window's connection: a client, and counted as a browser. */
    addBrowserClient(client: StudioRuntimeClient): void {
        this.addClient(client);
        this.browsers++;
    }

    removeBrowserClient(client: StudioRuntimeClient): void {
        this.removeClient(client);
        this.browsers = Math.max(0, this.browsers - 1);
        if (this.browsers === 0) {
            this.browserlessSince = Date.now();
        }
    }

    /** Seconds since a browser last had this IDE open; 0 while one has. */
    idleSecs(now: number = Date.now()): number {
        return this.browsers > 0 ? 0 : Math.max(0, Math.floor((now - this.browserlessSince) / 1000));
    }

    addClient(client: StudioRuntimeClient): void {
        this.clients.add(client);
    }

    setClient(client: StudioRuntimeClient | undefined): void {
        if (client) {
            this.addClient(client);
        }
    }

    removeClient(client: StudioRuntimeClient): void {
        this.clients.delete(client);
    }

    dispose(): void {
        this.repositoryDiscovery.dispose();
        this.workspaceSourceRegistry.dispose();
        this.workspaceSyncOrchestrator.dispose();
        this.toDispose.dispose();
        this.repositoryRegistry.dispose();
        this.clients.clear();
    }

    async enqueueOperation(request: EnqueueStudioOperationRequest) {
        return this.operationQueue.enqueue(request);
    }

    async getOperationDeltas(request: StudioOperationDeltaRequest) {
        return this.operationQueue.getEventsAfter(request.afterSequence);
    }

    async getAuditDeltas(request: StudioAuditDeltaRequest) {
        return this.operationQueue.getAuditEntriesAfter(request.afterSequence);
    }

    async retryOperation(request: StudioRetryOperationRequest) {
        return this.operationQueue.retry(request.operationId);
    }

    async getWorkspaceSnapshot(request: WorkspaceSnapshotRequest = {}): Promise<WorkspaceSnapshotResponse> {
        this.assertWorkspaceRequest(request.workspaceId, request.configPath);
        const response = await this.workspaceSyncOrchestrator.getSnapshotResponse(request.knownRevision);
        return {
            ...response,
            snapshot: this.decorateSnapshot(response.snapshot)
        };
    }

    async readWorkspaceRawToml(request: ReadWorkspaceRawTomlRequest = {}): Promise<ReadWorkspaceRawTomlResponse> {
        this.assertWorkspaceRequest(request.workspaceId, request.configPath);
        const loadResult = await this.workspaceConfigService.load(this.workspaceRoot);
        return {
            schemaVersion: WORKSPACE_PROTOCOL_SCHEMA_VERSION,
            configPath: loadResult.configPath,
            revision: loadResult.revision ?? 'missing',
            rawToml: loadResult.rawToml,
            diagnostics: freezeDiagnostics(loadResult.diagnostics)
        };
    }

    async createWorkspaceConfig(request: CreateWorkspaceConfigRequest): Promise<WorkspaceConfigMutationResponse> {
        this.assertWorkspaceRequest(request.workspaceId, request.configPath);
        this.assertMutationsAllowed();
        const result = await this.workspaceConfigMutationService.create(this.workspaceRoot, {
            expectedRevision: request.revisionToken,
            sources: mapConfiguredSourcesForCreate(this.workspaceRoot, request.sources)
        });
        return this.toMutationResponse(result, request.sync);
    }

    async addWorkspaceSource(request: UpdateWorkspaceConfigRequest): Promise<WorkspaceConfigMutationResponse> {
        this.assertWorkspaceRequest(request.workspaceId, request.configPath);
        this.assertMutationsAllowed();
        const result = await this.workspaceConfigMutationService.addSource(this.workspaceRoot, {
            expectedRevision: request.expectedRevision,
            sourceId: request.source.sourceId,
            source: this.toWorkspaceSourceEntry(request.source)
        });
        return this.toMutationResponse(result, request.sync);
    }

    async updateWorkspaceSource(request: UpdateWorkspaceConfigRequest): Promise<WorkspaceConfigMutationResponse> {
        this.assertWorkspaceRequest(request.workspaceId, request.configPath);
        this.assertMutationsAllowed();
        const result = await this.workspaceConfigMutationService.updateSource(this.workspaceRoot, {
            expectedRevision: request.expectedRevision,
            sourceId: request.source.sourceId,
            ...this.toWorkspaceSourceEntry(request.source)
        });
        return this.toMutationResponse(result, request.sync);
    }

    async removeWorkspaceSource(request: RemoveWorkspaceSourceRequest): Promise<WorkspaceConfigMutationResponse> {
        this.assertWorkspaceRequest(request.workspaceId, request.configPath);
        this.assertMutationsAllowed();
        const result = await this.workspaceConfigMutationService.removeSource(this.workspaceRoot, {
            expectedRevision: request.expectedRevision,
            sourceId: request.sourceId
        });
        return this.toMutationResponse(result, request.sync);
    }

    async renameWorkspace(request: RenameWorkspaceRequest): Promise<WorkspaceConfigMutationResponse> {
        this.assertWorkspaceRequest(request.workspaceId, request.configPath);
        this.assertMutationsAllowed();
        const result = await this.workspaceConfigMutationService.renameSource(this.workspaceRoot, {
            expectedRevision: request.expectedRevision,
            sourceId: request.sourceId,
            nextSourceId: request.nextSourceId,
            confirmedImpactIds: request.confirmedImpactIds
        });
        return this.toMutationResponse(result, request.sync);
    }

    async saveWorkspaceRawToml(request: SaveWorkspaceRawTomlRequest): Promise<WorkspaceConfigMutationResponse> {
        this.assertWorkspaceRequest(request.workspaceId, request.configPath);
        this.assertMutationsAllowed();
        const result = await this.workspaceConfigMutationService.saveRawToml(this.workspaceRoot, {
            expectedRevision: request.expectedRevision,
            rawToml: request.rawToml
        });
        return this.toMutationResponse(result, request.sync);
    }

    async scanWorkspaceSources(request: WorkspaceScanRequest): Promise<WorkspaceScanResponse> {
        this.assertWorkspaceRequest(request.workspaceId, request.configPath);
        for (const root of request.roots) {
            this.assertPathWithinWorkspace(root, 'roots');
        }
        const snapshot = (await this.workspaceSyncOrchestrator.getSnapshotResponse()).snapshot;
        return this.workspaceDiscoveryService.scan(request, snapshot);
    }

    async detectContainingWorkspaceRepository(
        request: DetectContainingWorkspaceRepositoryRequest
    ): Promise<WorkspaceRepositorySuggestion | undefined> {
        this.assertWorkspaceRequest(request.workspaceId, request.configPath);
        // A folder outside the workspace root is not a question about this
        // workspace: nothing to suggest, rather than an error. A desktop opens a
        // project from the Studio view under ~/ConstructorStudio/workspaces/,
        // outside the fixed root, and the refusal used to stop the whole
        // sources contribution from starting. A session's folder is always
        // inside the root, so nothing changes there.
        const openedPath = path.isAbsolute(request.openedPath)
            ? path.resolve(request.openedPath)
            : path.resolve(this.workspaceRoot, request.openedPath);
        if (!isWithin(this.workspaceRoot, openedPath)) {
            return undefined;
        }
        const snapshot = (await this.workspaceSyncOrchestrator.getSnapshotResponse()).snapshot;
        return this.workspaceDiscoveryService.detectContainingRepository(
            request.openedPath,
            this.workspaceRoot,
            snapshot
        );
    }

    async ignoreWorkspaceSuggestion(request: UpdateWorkspaceSuggestionRequest): Promise<WorkspaceSnapshotResponse> {
        this.assertWorkspaceRequest(request.workspaceId, request.configPath);
        this.assertPathWithinWorkspace(request.rootPath, 'rootPath');
        await this.workspaceDiscoveryService.ignoreSuggestion(request.candidateId, request.rootPath);
        return this.workspaceSyncOrchestrator.getSnapshotResponse();
    }

    async unignoreWorkspaceSuggestion(request: UpdateWorkspaceSuggestionRequest): Promise<WorkspaceSnapshotResponse> {
        this.assertWorkspaceRequest(request.workspaceId, request.configPath);
        this.assertPathWithinWorkspace(request.rootPath, 'rootPath');
        await this.workspaceDiscoveryService.unignoreSuggestion(request.candidateId, request.rootPath);
        return this.workspaceSyncOrchestrator.getSnapshotResponse();
    }

    async startWorkspaceSync(request: StartWorkspaceSyncRequest): Promise<WorkspaceSyncResponse> {
        this.assertWorkspaceRequest(request.workspaceId, request.configPath);
        this.assertSyncAllowed();
        return this.workspaceSyncOrchestrator.startSync(request);
    }

    async confirmWorkspaceSync(request: ConfirmWorkspaceSyncRequest): Promise<WorkspaceSyncResponse> {
        this.assertWorkspaceRequest(request.workspaceId, request.configPath);
        this.assertSyncAllowed();
        return this.workspaceSyncOrchestrator.confirmSync(request);
    }

    async cancelWorkspaceJob(request: RetryWorkspaceJobRequest): Promise<WorkspaceSyncResponse> {
        this.assertWorkspaceRequest(request.workspaceId, request.configPath);
        this.assertSyncAllowed();
        return this.workspaceSyncOrchestrator.cancelJob({ jobId: request.jobId });
    }

    async retryWorkspaceJob(request: RetryWorkspaceJobRequest): Promise<WorkspaceSyncResponse> {
        this.assertWorkspaceRequest(request.workspaceId, request.configPath);
        this.assertSyncAllowed();
        return this.workspaceSyncOrchestrator.retryJob(request);
    }

    async getWorkspaceMigrationStatus(request: WorkspaceMigrationRequest = {}): Promise<WorkspaceMigrationStatusResponse> {
        this.assertWorkspaceRequest(request.workspaceId, request.configPath);
        return this.workspaceMigrationService.getStatus();
    }

    async previewWorkspaceMigration(request: WorkspaceMigrationRequest = {}): Promise<WorkspaceMigrationStatusResponse> {
        this.assertWorkspaceRequest(request.workspaceId, request.configPath);
        const response = await this.workspaceMigrationService.previewMigration();
        this.broadcastMigrationState();
        return response;
    }

    async applyWorkspaceMigration(request: WorkspaceMigrationRequest = {}): Promise<WorkspaceMigrationStatusResponse> {
        this.assertWorkspaceRequest(request.workspaceId, request.configPath);
        const response = await this.workspaceMigrationService.applyMigration();
        await this.reconcileRuntimeMode();
        this.broadcastMigrationState();
        return response;
    }

    async compareWorkspaceMigration(request: WorkspaceMigrationRequest = {}): Promise<WorkspaceMigrationStatusResponse> {
        this.assertWorkspaceRequest(request.workspaceId, request.configPath);
        const response = await this.workspaceMigrationService.compareShadow();
        this.broadcastMigrationState();
        return response;
    }

    async activateWorkspaceMigration(request: WorkspaceMigrationActivateRequest = {}): Promise<WorkspaceMigrationStatusResponse> {
        this.assertWorkspaceRequest(request.workspaceId, request.configPath);
        const response = await this.workspaceMigrationService.activateCanonical(request.acknowledgedDifferenceHash);
        await this.reconcileRuntimeMode();
        this.broadcastMigrationState();
        return response;
    }

    async rollbackWorkspaceMigration(request: WorkspaceMigrationRollbackRequest): Promise<WorkspaceMigrationStatusResponse> {
        this.assertWorkspaceRequest(request.workspaceId, request.configPath);
        const response = await this.workspaceMigrationService.rollbackMigration(request.transactionId);
        await this.reconcileRuntimeMode();
        this.broadcastMigrationState();
        return response;
    }

    protected async toMutationResponse(
        result: WorkspaceConfigMutationResult,
        syncRequest?: WorkspacePostMutationSyncRequest
    ): Promise<WorkspaceConfigMutationResponse> {
        const snapshot = await this.refreshWorkspaceState();
        let sync: WorkspaceSyncResponse | undefined;
        if (result.status === 'applied' && syncRequest) {
            sync = await this.workspaceSyncOrchestrator.startSyncAfterMutation(result, syncRequest);
        }
        return {
            schemaVersion: WORKSPACE_PROTOCOL_SCHEMA_VERSION,
            snapshot: this.decorateSnapshot(snapshot),
            ...(result.status === 'conflict' ? { conflict: toPublicConflict(result) } : {}),
            ...(sync ? { sync } : {})
        };
    }

    protected async refreshWorkspaceState(): Promise<WorkspaceSnapshot> {
        await this.reconcileRuntimeMode();
        await this.workspaceSyncOrchestrator.refresh();
        return this.decorateSnapshot(this.workspaceSyncOrchestrator.currentSnapshot);
    }

    protected async reconcileRuntimeMode(): Promise<void> {
        const loadResult = await this.workspaceConfigService.load(this.workspaceRoot);
        this.runtimeMode = this.workspaceMigrationService.getStartupMode();
        await this.configureRepositoryMembership(loadResult);
    }

    protected async configureRepositoryMembership(loadResult: ReturnType<WorkspaceConfigService['load']> extends Promise<infer TResult> ? TResult : never): Promise<void> {
        const config = this.runtimeConfigService.getConfig();
        if (isCanonicalProjectionMode(this.runtimeMode)) {
            await this.workspaceSourceRegistry.reconcile(loadResult, new Date().toISOString());
            await this.repositoryDiscovery.initialize(config, {
                mode: 'canonical',
                // The session entrypoint clones the workspace's sources BEHIND
                // the running IDE, so that opening a document — which needs no
                // checkout, only the documents gear — does not wait for a git
                // clone of every source. A source therefore commonly resolves
                // to nothing at startup and appears seconds later; this is what
                // registers it when it does, without a reload.
                onWorkspaceContentChanged: () => void this.projectMaterializedSources()
            });
            await this.refreshRepositoryProjection();
            return;
        }
        await this.repositoryDiscovery.initialize(config, {
            mode: this.runtimeMode === 'single-folder' ? 'single-folder' : 'legacy'
        });
    }

    /**
     * Resolve the manifest's sources against disk again and republish the
     * repositories.
     *
     * Narrower than [`refreshWorkspaceState`] on purpose: it re-reads the
     * configuration and the checkouts, but does not re-initialize discovery —
     * which would tear down and rebuild the very watcher that called it.
     * Failures are logged rather than thrown: this runs off a filesystem event
     * with no caller to report to, and a half-written clone that resolves badly
     * now will fire again when it finishes.
     */
    protected async projectMaterializedSources(): Promise<void> {
        try {
            const loadResult = await this.workspaceConfigService.load(this.workspaceRoot);
            await this.workspaceSourceRegistry.reconcile(loadResult, new Date().toISOString());
            await this.refreshRepositoryProjection();
        } catch (error) {
            // This endpoint takes its dependencies positionally and has no
            // logger; the backend's console is where its own start-up messages
            // go, so the warning goes there too.
            console.warn(
                `[studio] re-projecting workspace sources failed: ${error instanceof Error ? error.message : String(error)}`
            );
        }
    }

    protected async refreshRepositoryProjection(): Promise<void> {
        const sourceRepositories = await this.workspaceSourceRegistry.projectRepositories();
        let hostRepository;
        try {
            hostRepository = await this.repositoryDiscovery.discoverConfiguredRepositoryRegistration();
        } catch (error) {
            // A managed workspace keeps the canonical manifest at /workspace
            // and clones real sources below it. That root is a plain directory
            // — the entrypoint no longer git-inits it, so Source Control shows
            // the project's repositories and nothing else — and even where one
            // still exists it is optional for SCM operations. Neither its
            // absence nor a startup race may discard valid, configured source
            // checkouts from RepositoryRegistry.
            if (sourceRepositories.length === 0) {
                throw error;
            }
        }
        // The host registration carries the authoritative Git descriptor. Keep it
        // last so canonical-root deduplication cannot replace it with a source-only
        // registration for the same working tree.
        const registrations = hostRepository
            ? [...sourceRepositories, hostRepository]
            : [...sourceRepositories];
        const externalRoots = registrations
            .map(registration => registration.repositoryRoot)
            .filter(repositoryRoot => !isWithin(this.workspaceRoot, repositoryRoot));
        await this.repositoryRegistry.replace(registrations, {
            allowConfiguredExternalRoots: externalRoots
        });
    }

    protected assertWorkspaceRequest(workspaceId?: string, configPath?: string): void {
        if (workspaceId !== undefined) {
            this.workspaceBoundary.assertWorkspaceId(workspaceId);
        }
        if (configPath !== undefined && path.resolve(configPath) !== path.resolve(this.canonicalConfigPath)) {
            throw new Error('Workspace config path mismatch is not allowed');
        }
    }

    protected assertMutationsAllowed(): void {
        if (this.runtimeMode === 'canonical-diagnostics') {
            throw new Error('Workspace mutations are disabled while the canonical config is invalid or unsupported');
        }
    }

    protected assertSyncAllowed(): void {
        if (this.runtimeMode !== 'canonical-active') {
            throw new Error('Workspace sync is unavailable until a valid canonical config is active');
        }
    }

    protected decorateSnapshot(snapshot: WorkspaceSnapshot): WorkspaceSnapshot {
        return {
            ...snapshot,
            migration: this.workspaceMigrationService.getSnapshotState()
        };
    }

    protected broadcastMigrationState(): void {
        const snapshot = this.decorateSnapshot(this.workspaceSyncOrchestrator.currentSnapshot);
        this.broadcast(client => client.onWorkspaceSnapshotChanged?.(snapshot));
    }

    protected assertPathWithinWorkspace(candidatePath: string, fieldName: string): void {
        const absolutePath = path.isAbsolute(candidatePath)
            ? path.resolve(candidatePath)
            : path.resolve(this.workspaceRoot, candidatePath);
        if (!isWithin(this.workspaceRoot, absolutePath)) {
            throw new Error(`${fieldName} must stay within the explicit workspace root`);
        }
    }

    protected toWorkspaceSourceEntry(source: WorkspaceConfiguredSource): WorkspaceSourceEntry {
        if (source.remoteUrl) {
            return {
                url: source.remoteUrl,
                branch: source.defaultBranch ?? source.ref
            };
        }
        this.assertPathWithinWorkspace(source.localPath, `source.localPath:${source.sourceId}`);
        const relativePath = path.relative(this.workspaceRoot, path.resolve(source.localPath)).replace(/\\/g, '/');
        return {
            path: relativePath === '' ? '.' : relativePath
        };
    }

    protected broadcast(callback: (client: StudioRuntimeClient) => void): void {
        for (const client of this.clients) {
            try {
                callback(client);
            } catch {
                // A disconnected client cannot prevent delivery to remaining clients.
            }
        }
    }
}

function isCanonicalProjectionMode(mode: WorkspaceRuntimeMode): mode is 'canonical-active' | 'canonical-shadow' {
    return mode === 'canonical-active' || mode === 'canonical-shadow';
}

export default new ContainerModule((bind, _unbind, _isBound, rebind) => {
    bind(StudioRuntimeConfigService).toSelf().inSingletonScope();
    bind(WorkspaceBoundary).toSelf().inSingletonScope();
    bind(RepositoryRegistry).toSelf().inSingletonScope();
    bind(RepositoryDiscoveryService).toSelf().inSingletonScope();
    bind(WorkspaceConfigService).toSelf().inSingletonScope();
    bind(WorkspaceConfigMutationService).toSelf().inSingletonScope();
    bind(WorkspaceMigrationService).toSelf().inSingletonScope();
    bind(WorkspaceSourceRegistry).toSelf().inSingletonScope();
    bind(GitExecutor).toDynamicValue(() => new GitExecutor({
        allowLocalTransport: process.env.NODE_ENV === 'test'
            && process.env.STUDIO_TEST_ALLOW_LOCAL_GIT_TRANSPORT === '1'
    })).inSingletonScope();
    bind(WorkspaceGitService).toDynamicValue(ctx =>
        new WorkspaceGitService(ctx.container.get(GitExecutor))
    ).inSingletonScope();
    bind(WorkspaceDiscoveryService).toDynamicValue(ctx => {
        const config = ctx.container.get(StudioRuntimeConfigService).getConfig();
        return new WorkspaceDiscoveryService({
            workspaceRoot: config.workspaceRoot,
            operationalStatePath: path.join(config.dataDir, 'workspace-discovery-state.json')
        });
    }).inSingletonScope();
    bind(WorkspaceSyncOrchestrator).toDynamicValue(ctx => {
        const config = ctx.container.get(StudioRuntimeConfigService).getConfig();
        return new WorkspaceSyncOrchestrator(
            {
                workspaceId: config.workspaceId,
                workspaceRoot: config.workspaceRoot,
                dataDir: path.join(config.dataDir, 'workspace-jobs')
            },
            ctx.container.get(WorkspaceConfigService),
            ctx.container.get(WorkspaceSourceRegistry),
            ctx.container.get(WorkspaceGitService)
        );
    }).inSingletonScope();
    bind(GitPublishService).toSelf().inSingletonScope();
    bind(CfsMapRunnerImpl).toSelf().inSingletonScope();
    bind(CfsMapRunner).toService(CfsMapRunnerImpl);
    bind(KitInstallerImpl).toSelf().inSingletonScope();
    bind(KitInstaller).toService(KitInstallerImpl);
    bind(WorkspaceGraphServiceImpl).toSelf().inSingletonScope();
    bind(WorkspaceGraphService).toService(WorkspaceGraphServiceImpl);
    bind(OperationJournal).toDynamicValue(ctx => {
        const config = ctx.container.get(StudioRuntimeConfigService).getConfig();
        return new OperationJournal({
            dataDir: config.dataDir,
            repositoryRoot: config.repositoryRoot
        });
    }).inSingletonScope();
    bind(RepositoryOperationQueue).toDynamicValue(ctx =>
        new RepositoryOperationQueue(
            ctx.container.get(OperationJournal),
            ctx.container.get(WorkspaceBoundary),
            ctx.container.get(GitPublishService),
            ctx.container.get(RepositoryRegistry)
        )
    ).inSingletonScope();
    bind(StudioRuntimeEndpoint).toDynamicValue(ctx =>
        new StudioRuntimeEndpoint(
            ctx.container.get(StudioRuntimeConfigService),
            ctx.container.get(WorkspaceBoundary),
            ctx.container.get(RepositoryOperationQueue),
            ctx.container.get(RepositoryDiscoveryService),
            ctx.container.get(RepositoryRegistry),
            ctx.container.get(WorkspaceConfigService),
            ctx.container.get(WorkspaceConfigMutationService),
            ctx.container.get(WorkspaceMigrationService),
            ctx.container.get(WorkspaceSourceRegistry),
            ctx.container.get(WorkspaceDiscoveryService),
            ctx.container.get(WorkspaceSyncOrchestrator),
            ctx.container.get(KitInstaller),
            ctx.container.get(OpenCodeRelay)
        )
    ).inSingletonScope();

    bind(OpenCodeRelay).toDynamicValue(() => new OpenCodeRelay()).inSingletonScope();
    bind(BackendApplicationContribution).toService(OpenCodeRelay);
    bind(ConnectionContainerModule).toConstantValue(openCodeConnectionModule);
    bind(GitTokenBroker).toDynamicValue(() => new GitTokenBroker()).inSingletonScope();
    bind(BackendApplicationContribution).toService(GitTokenBroker);
    bind(ConnectionContainerModule).toConstantValue(gitTokenConnectionModule);
    bind(BackendApplicationContribution).toService(StudioRuntimeConfigService);
    bind(IdeGateCheck).toSelf().inSingletonScope();
    bind(BackendApplicationContribution).toService(IdeGateCheck);
    bind(WsRequestValidatorContribution).toService(IdeGateCheck);
    bind(BackendApplicationContribution).toService(StudioRuntimeEndpoint);
    bind(BackendApplicationContribution).toService(WorkspaceGraphServiceImpl);
    // ADR-0027: dormant unless STUDIO_DESKTOP_URL names a Studio.
    bind(DesktopStudioContribution).toSelf().inSingletonScope();
    bind(BackendApplicationContribution).toService(DesktopStudioContribution);
    // #480: the assistant extensions a desktop fetches; dormant without its manifest.
    bind(DesktopAssistantsContribution).toSelf().inSingletonScope();
    bind(BackendApplicationContribution).toService(DesktopAssistantsContribution);
    bind(DesktopKitsContribution).toSelf().inSingletonScope();
    bind(BackendApplicationContribution).toService(DesktopKitsContribution);
    // Uninstalling an extension on a Windows desktop: Theia's handler, extended
    // (desktop-plugin-uninstall.ts). PluginDeployerHandler follows, bound to
    // this service by plugin-ext.
    rebind(PluginDeployerHandlerImpl).to(DesktopPluginDeployerHandler).inSingletonScope();
    bind(ConnectionHandler).toDynamicValue(ctx =>
        new RpcConnectionHandler<StudioRuntimeClient>(studioRuntimeServicePath, client => {
            const endpoint = ctx.container.get(StudioRuntimeEndpoint);
            endpoint.addBrowserClient(client);
            client.onDidCloseConnection(() => endpoint.removeBrowserClient(client));
            return endpoint;
        })
    ).inSingletonScope();
    // Orca: the IDE drives an Orca runtime through its CLI (see orca-cli.ts).
    // Backend-side on purpose — the binary, and any pairing secret a remote
    // runtime needs, must not be reachable from the browser.
    bind(OrcaCli).toSelf().inSingletonScope();
    bind(OrcaServiceImpl).toSelf().inSingletonScope();
    // The Constructor Studio CLI's commands (the ribbon's CLI group): named by
    // id from the browser, their command lines owned by the service.
    bind(StudioCliServiceImpl).toSelf().inSingletonScope();
    // Share with the team: edited documents to the repository, without git.
    bind(DocumentShareServiceImpl).toSelf().inSingletonScope();
    bind(ConnectionHandler).toDynamicValue(ctx =>
        new RpcConnectionHandler<DocumentShareService>(documentShareServicePath, () => ctx.container.get(DocumentShareServiceImpl))
    ).inSingletonScope();
    // The refs a document can be compared with (the rendered markdown diff).
    bind(MarkdownDiffGitServiceImpl).toSelf().inSingletonScope();
    bind(ConnectionHandler).toDynamicValue(ctx =>
        new RpcConnectionHandler<MarkdownDiffGitService>(markdownDiffGitServicePath, () => ctx.container.get(MarkdownDiffGitServiceImpl))
    ).inSingletonScope();
    bind(ConnectionHandler).toDynamicValue(ctx =>
        new RpcConnectionHandler<StudioCliService>(studioCliServicePath, () => ctx.container.get(StudioCliServiceImpl))
    ).inSingletonScope();
    bind(ConnectionHandler).toDynamicValue(ctx =>
        new RpcConnectionHandler<OrcaService>(orcaServicePath, () => ctx.container.get(OrcaServiceImpl))
    ).inSingletonScope();
    // An Orca terminal, live in a Theia tab (see orca-terminal-bridge.ts). One
    // bridge per window: its streams close with the window's connection.
    bind(OrcaTerminalBridge).toSelf();
    bind(ConnectionHandler).toDynamicValue(ctx =>
        new RpcConnectionHandler<OrcaTerminalClient>(orcaTerminalServicePath, client => {
            const bridge = ctx.container.get(OrcaTerminalBridge);
            bridge.setClient(client);
            client.onDidCloseConnection(() => bridge.dispose());
            return bridge;
        })
    ).inSingletonScope();
    // A terminal command acting as the person at a window, through that window
    // (common/session-delegation-protocol.ts). Dormant outside a hosted session.
    bind(SessionDelegationContribution).toSelf().inSingletonScope();
    bind(BackendApplicationContribution).toService(SessionDelegationContribution);
    bind(ConnectionHandler).toDynamicValue(ctx =>
        new RpcConnectionHandler<SessionDelegationClient>(sessionDelegationServicePath, client =>
            ctx.container.get(SessionDelegationContribution).connect(client))
    ).inSingletonScope();
    bind(ConnectionHandler).toDynamicValue(ctx =>
        new RpcConnectionHandler<WorkspaceGraphClient>(workspaceGraphServicePath, client => {
            const service = ctx.container.get(WorkspaceGraphServiceImpl);
            service.addClient(client);
            client.onDidCloseConnection(() => service.removeClient(client));
            return service;
        })
    ).inSingletonScope();
});

function mapConfiguredSourcesForCreate(
    workspaceRoot: string,
    sources: readonly WorkspaceConfiguredSource[]
): Readonly<Record<string, WorkspaceSourceEntry>> {
    return Object.freeze(Object.fromEntries(sources.map(source => {
        if (source.remoteUrl) {
            return [source.sourceId, {
                url: source.remoteUrl,
                branch: source.defaultBranch ?? source.ref
            }];
        }
        const resolved = path.resolve(source.localPath);
        if (!isWithin(workspaceRoot, resolved)) {
            throw new Error(`source.localPath:${source.sourceId} must stay within the explicit workspace root`);
        }
        const relativePath = path.relative(workspaceRoot, resolved).replace(/\\/g, '/');
        return [source.sourceId, { path: relativePath === '' ? '.' : relativePath }];
    })));
}

function toPublicConflict(result: Extract<WorkspaceConfigMutationResult, { status: 'conflict' }>): WorkspaceConfigConflict {
    return {
        code: result.code,
        message: result.message,
        currentRevision: result.currentRevision,
        diagnostics: freezeDiagnostics(result.diagnostics),
        ...(result.impacts ? { impacts: Object.freeze(result.impacts.map(impact => Object.freeze({ ...impact }))) } : {})
    };
}

function freezeDiagnostics(diagnostics: readonly WorkspaceDiagnostic[]): readonly WorkspaceDiagnostic[] {
    return Object.freeze(diagnostics.map(diagnostic => Object.freeze({ ...diagnostic })));
}

function isWithin(parent: string, candidate: string): boolean {
    const relativePath = path.relative(path.resolve(parent), path.resolve(candidate));
    return relativePath === '' || (!relativePath.startsWith('..') && !path.isAbsolute(relativePath));
}

function toRepositoryRelativePath(
    repositoryRoot: string,
    absolutePath: string,
    allowRepositoryRoot = false
): string {
    const relativePath = path.relative(repositoryRoot, absolutePath).replace(/\\/g, '/');
    if ((relativePath === '' || relativePath === '.') && allowRepositoryRoot) {
        return '.';
    }
    if (!relativePath || relativePath === '.' || relativePath.startsWith('../')) {
        throw new Error('Workspace path cannot be mapped into its owning repository');
    }
    return relativePath;
}
