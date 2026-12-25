import { ContainerModule } from '@theia/core/shared/inversify';
import { rebindShellTerminalServer } from './git-token-terminal';
import { StudioContribution } from './studio-contribution';
import { ApplicationShell, bindViewContribution, FrontendApplicationContribution, LabelProviderContribution, OpenHandler, SaveableService, WidgetFactory, WebSocketConnectionProvider } from '@theia/core/lib/browser';
import { TabBarToolbarContribution } from '@theia/core/lib/browser/shell/tab-bar-toolbar';
import { CommandContribution, MenuContribution } from '@theia/core/lib/common';
import { PerspectiveContribution } from '@theia/core/lib/browser/perspective-service';
import { ResourceResolver } from '@theia/core/lib/common/resource';
import { StudioRuntimeService, studioRuntimeServicePath } from '../common/studio-protocol';
import { FilesystemSaveableService } from '@theia/filesystem/lib/browser/filesystem-saveable-service';
import { GitOperationsFrontendController } from './git-operations-contribution';
import { ApplicationShellProvider, StudioSaveableService } from './studio-saveable-service';
import { FixedWorkspaceContribution } from './fixed-workspace-contribution';
import { ScmHistoryGraphWidget } from '@theia/scm/lib/browser/scm-history-graph-widget';
import { StudioScmHistoryGraphWidget } from './studio-scm-history-graph-widget';
import { FileNavigatorFilter } from '@theia/navigator/lib/browser/navigator-filter';
import { NavigatorTreeDecorator } from '@theia/navigator/lib/browser/navigator-decorator-service';
import { ExplorerModeContribution, StudioExplorerFilter, StudioFileTreeLabelProvider } from './explorer-contribution';
import { ExplorerPresentationService } from './explorer-presentation-service';
import { MarkdownEditorContribution } from './markdown-editor/markdown-editor-contribution';
import { MarkdownEditorConflictService } from './markdown-editor/markdown-editor-conflict-service';
import { MarkdownEditorModel } from './markdown-editor/markdown-editor-model';
import { MarkdownEditorOpenHandler } from './markdown-editor/markdown-editor-open-handler';
import { MarkdownEditorWidget } from './markdown-editor/markdown-editor-widget';
import { MarkdownDiffContribution } from './markdown-diff/markdown-diff-contribution';
import { AssistantRevealGuard } from './assistant-reveal-guard';
import { ShareContribution } from './share/share-contribution';
import { RibbonBadges } from './ribbon-badges';
import { ShareSharingClient } from './share/share-sharing-client';
import { DocumentShareService, documentShareServicePath } from '../common/document-share-protocol';
import { MarkdownDiffOpenHandler, MarkdownDiffService } from './markdown-diff/markdown-diff-service';
import { decodeMarkdownDiffUri } from './markdown-diff/markdown-diff-uri';
import { MarkdownDiffWidget } from './markdown-diff/markdown-diff-widget';
import { MarkdownDiffGitService, markdownDiffGitServicePath } from '../common/markdown-diff-git-protocol';
import URI from '@theia/core/lib/common/uri';
import { GraphOpenHandler } from './graph-open-handler';
import { ObjectDetailsWidget } from './object-details-widget';
import { bindSessionDelegation } from './session-delegation-contribution';
import { DesktopStudioWidget, DESKTOP_STUDIO_WIDGET_ID } from './desktop-studio-widget';
import { DesktopStudioContribution } from './desktop-studio-contribution';
import { DesktopAssistantsContribution } from './desktop-assistants-contribution';
import { DesktopLinkHandler } from './desktop-link-handler';
import { DesktopOrcaProjectSync, ORCA_PROJECTS_PREFERENCE_SCHEMA } from './desktop-orca-project-sync';
import { PreferenceContribution } from '@theia/core/lib/common/preferences/preference-schema';
import { WorkspaceGraphContribution } from './workspace-graph-contribution';
import { ArtifactGraphContribution } from './artifact-graph-contribution';
import { ArtifactGraphWidget } from './artifact-graph-widget';
import { WorkspaceGraphFrontendController, WorkspaceGraphWidget } from './workspace-graph-widget';
import { WorkspaceGraphService, workspaceGraphServicePath } from '../common/graph-model';
import { AnalyzeApplicationShellProvider, AnalyzeFrontendController } from './analyze-controller';
import { GEARBOX_REMOTE_CATALOGUE, loadRemoteGearCatalogue, remoteGearCatalogueChanged } from './gearbox-remote-catalogue';
import { AnalyzeContribution } from './analyze-contribution';
import { AnalyzeStudioClient } from './analyze-studio-client';
import { DeployEnvironments, GEARBOX_DEPLOY_ENVIRONMENTS } from './gearbox-deploy-environments';
import { BuildReports, GEARBOX_BUILD_REPORTS } from './gearbox-build-reports';
import { GEARBOX_PRODUCT_DESCRIPTIONS, ProductDescriptions } from './gearbox-product-descriptions';
import { isDesktopHost } from './desktop-git-contribution';
import { AnalyzeWidget } from './analyze-widget';
import { AuditFrontendController } from './audit-controller';
import { OperationsWidget } from './operations-widget';
import { OperationsContribution } from './operations-contribution';
import { StudioRuntimeFrontendClient } from './studio-runtime-client';
import { WorkspaceSourcesFrontendController } from './workspace-sources-controller';
import { OpenInEditorFrontendController } from './open-in-editor-controller';
import { NotifyEditorFrontendController } from './notify-editor-controller';
import { WorkspaceSourcesContribution } from './workspace-sources-contribution';
import { WorkspaceSourcesWidget } from './workspace-sources-widget';
import { WorkspaceSourceRootDecorator, WorkspaceSourceRootService } from './workspace-source-root-decorator';
import { PortalBridgeContribution } from './portal-bridge-contribution';
import { StudioThemeContribution } from './theme/studio-theme-contribution';
import { PortalPresenceContribution } from './portal-presence-contribution';
import { OrcaContribution } from './orca-contribution';
import { OrcaWidget } from './orca-widget';
import { OrcaService, orcaServicePath } from '../common/orca-protocol';
import { StudioCliService, studioCliServicePath } from '../common/studio-cli-protocol';
import { StudioCliContribution } from './studio-cli-contribution';
import { OrcaTerminalService, orcaTerminalServicePath } from '../common/orca-terminal-protocol';
import { OrcaPairingCommands, OrcaTerminalFrontendClient, OrcaTerminalOpener } from './orca-terminal-opener';
import { StudioDocumentOpener } from './studio-document-opener';
import { StudioChromeMode } from './studio-chrome-mode';
import { StudioModeLayout } from './studio-mode-layout';
import { GlasshouseWorkbench } from './glasshouse-workbench';
import { PortalOpenRequests } from './portal-open-requests';
import { GlasshouseBoundaryContribution, GlasshouseOpenGuard, GLASSHOUSE_BOUNDARY_PREFERENCE_SCHEMA } from './glasshouse-boundary';
import { TransferContribution } from './transfer-contribution';
import { GlasshouseTerminalContribution } from './glasshouse-terminal-contribution';
import { GlasshousePhoneLayout, StudioSidePanelHandler, StudioWidgetAreaResolver } from './glasshouse-phone';
import { WidgetAreaResolverImpl } from '@theia/core/lib/browser/perspective-service';
import { SidePanelHandler } from '@theia/core/lib/browser/shell/side-panel-handler';
import { TerminalFrontendContribution } from '@theia/terminal/lib/browser/terminal-frontend-contribution';
import { environment } from '@theia/core/shared/@theia/application-package/lib/environment';
import { WorkspaceSuggestionGate } from './workspace-suggestion-gate';
import { StudioModeBar, StudioModeBarContribution, StudioModeSwitch } from './studio-mode-bar';
import { StudioStartPages } from './studio-start-pages';
import { StudioModeStatus } from './studio-mode-status';
import { StudioPerspectiveContribution } from './studio-perspectives';
import { StudioWorkspaceName } from './studio-workspace-name';
import { StudioDocumentResourceResolver } from './studio-document-resource';
import { ComponentsReferenceContribution } from './components-reference-contribution';
import { ComponentsReferenceWidget } from './components-reference-widget';
import { RoadmapReportContribution } from './roadmap-report-contribution';
import { RoadmapReportWidget } from './roadmap-report-widget';

import '../../src/browser/style/index.css';
import '../../src/browser/markdown-editor/markdown-editor.css';
import '../../src/browser/markdown-diff/markdown-diff.css';
import '../../src/browser/share/share.css';
import '../../src/browser/workspace-sources.css';
import '../../src/browser/orca.css';
import '../../src/browser/desktop-studio.css';
import '../../src/browser/components-reference.css';

export default new ContainerModule((bind, unbind, isBound, rebind) => {
    // The Constructor Studio CLI's commands: the ribbon's CLI group and the palette.
    bind(StudioCliService).toDynamicValue(ctx =>
        ctx.container.get(WebSocketConnectionProvider).createProxy<StudioCliService>(studioCliServicePath)
    ).inSingletonScope();
    bind(StudioCliContribution).toSelf().inSingletonScope();
    bind(CommandContribution).toService(StudioCliContribution);
    // ADR-0030: each window's agents run on that window's person; the
    // studio-agent-credentials extension rebinds Theia's agent services.
    // A terminal command acting as this window's person, through this window (Glasshouse demo B).
    bindSessionDelegation(bind);
    rebind(ScmHistoryGraphWidget).to(StudioScmHistoryGraphWidget);
    bind(ExplorerPresentationService).toSelf().inSingletonScope();
    bind(FrontendApplicationContribution).toService(ExplorerPresentationService);
    bind(StudioExplorerFilter).toSelf().inSingletonScope();
    rebind(FileNavigatorFilter).toService(StudioExplorerFilter);
    bind(FrontendApplicationContribution).toService(StudioExplorerFilter);
    bind(StudioFileTreeLabelProvider).toSelf().inSingletonScope();
    bind(LabelProviderContribution).toService(StudioFileTreeLabelProvider);
    // The project's name, as the portal knows it, for the one node that would
    // otherwise be called after the container's directory.
    bind(StudioWorkspaceName).toSelf().inSingletonScope();
    bind(LabelProviderContribution).toService(StudioWorkspaceName);
    bind(ExplorerModeContribution).toSelf().inSingletonScope();
    bind(CommandContribution).toService(ExplorerModeContribution);
    bind(TabBarToolbarContribution).toService(ExplorerModeContribution);
    bind(FrontendApplicationContribution).toService(ExplorerModeContribution);
    bind(GitOperationsFrontendController).toSelf().inSingletonScope();
    bind(AuditFrontendController).toSelf().inSingletonScope();
    bind(OpenInEditorFrontendController).toSelf().inSingletonScope();
    bind(NotifyEditorFrontendController).toSelf().inSingletonScope();
    bind(WorkspaceSourcesFrontendController).toSelf().inSingletonScope();
    bind(WorkspaceSourceRootService).toSelf().inSingletonScope();
    bind(WorkspaceSourceRootDecorator).toSelf().inSingletonScope();
    bind(NavigatorTreeDecorator).toService(WorkspaceSourceRootDecorator);
    bind(FrontendApplicationContribution).toService(WorkspaceSourcesFrontendController);
    bind(CommandContribution).toService(WorkspaceSourcesFrontendController);
    bind(StudioRuntimeFrontendClient).toSelf().inSingletonScope();
    bind(StudioRuntimeService).toDynamicValue(ctx => {
        const provider = ctx.container.get(WebSocketConnectionProvider);
        const runtime = provider.createProxy<StudioRuntimeService>(
            studioRuntimeServicePath,
            ctx.container.get(StudioRuntimeFrontendClient)
        );
        ctx.container.get(GitOperationsFrontendController).bindRuntime(runtime);
        ctx.container.get(AuditFrontendController).bindRuntime(runtime);
        ctx.container.get(WorkspaceSourcesFrontendController).bindRuntime(runtime);
        return runtime;
    }).inSingletonScope();
    bind(ApplicationShellProvider).toFactory(ctx => () => ctx.container.get(ApplicationShell));
    bind(StudioSaveableService).toSelf().inSingletonScope();
    rebind(SaveableService).toService(StudioSaveableService);
    rebind(FilesystemSaveableService).toService(StudioSaveableService);
    // Workbench modes. Registering these is also what makes Theia's own
    // "Select a perspective" command visible — it hides itself while only one
    // perspective exists.
    bind(StudioPerspectiveContribution).toSelf().inSingletonScope();
    bind(PerspectiveContribution).toService(StudioPerspectiveContribution);
    // Theia's switch is a command, and this session has no menu bar to find it
    // in. The status bar says which mode you are in and switches on a click.
    bind(StudioModeStatus).toSelf().inSingletonScope();
    bind(FrontendApplicationContribution).toService(StudioModeStatus);
    // …and the chrome the mode implies — Theia's own menu bar in the workbench,
    // none of it while writing.
    bind(StudioChromeMode).toSelf().inSingletonScope();
    bind(FrontendApplicationContribution).toService(StudioChromeMode);
    // What each mode keeps on its rails, whatever order the modes were visited in.
    bind(StudioModeLayout).toSelf().inSingletonScope();
    bind(FrontendApplicationContribution).toService(StudioModeLayout);
    if (!environment.electron.is()) {
        rebind(TerminalFrontendContribution).to(GlasshouseTerminalContribution).inSingletonScope();
        // A session's terminals push to the installation Git as their window's person (#1330).
        rebindShellTerminalServer(rebind);
        bind(GlasshouseWorkbench).toSelf().inSingletonScope();
        bind(FrontendApplicationContribution).toService(GlasshouseWorkbench);
        bind(CommandContribution).toService(GlasshouseWorkbench);
        bind(WorkspaceSuggestionGate).toService(GlasshouseWorkbench);
        bind(GlasshouseBoundaryContribution).toSelf().inSingletonScope();
        bind(FrontendApplicationContribution).toService(GlasshouseBoundaryContribution);
        bind(PreferenceContribution).toConstantValue({ schema: GLASSHOUSE_BOUNDARY_PREFERENCE_SCHEMA });
        bind(GlasshouseOpenGuard).toSelf().inSingletonScope();
        bind(OpenHandler).toService(GlasshouseOpenGuard);
        // Reviewed downloads out of the session (#1305): ask, and fetch once.
        bind(TransferContribution).toSelf().inSingletonScope();
        bind(CommandContribution).toService(TransferContribution);
        bind(MenuContribution).toService(TransferContribution);
        // The Glasshouse modes on a narrow screen: one view at a time (glasshouse-phone.ts).
        bind(GlasshousePhoneLayout).toSelf().inSingletonScope();
        bind(FrontendApplicationContribution).toService(GlasshousePhoneLayout);
        bind(CommandContribution).toService(GlasshousePhoneLayout);
        bind(TabBarToolbarContribution).toService(GlasshousePhoneLayout);
        rebind(SidePanelHandler).to(StudioSidePanelHandler);
        rebind(WidgetAreaResolverImpl).to(StudioWidgetAreaResolver).inSingletonScope();
    }
    // The three modes, chosen explicitly, each with its own toolbar.
    bind(StudioModeBar).toSelf().inSingletonScope();
    bind(StudioModeSwitch).toSelf().inSingletonScope();
    bind(StudioModeBarContribution).toSelf().inSingletonScope();
    bind(FrontendApplicationContribution).toService(StudioModeBarContribution);
    // Each mode's page in the empty main dock (product-ext paints it; see studio-start-pages.ts).
    bind(StudioStartPages).toSelf().inSingletonScope();
    bind(FrontendApplicationContribution).toService(StudioStartPages);
    bind(MarkdownEditorOpenHandler).toSelf().inSingletonScope();
    bind(OpenHandler).toService(MarkdownEditorOpenHandler);
    // Portal documents as editable resources (`studio-doc:`). Without the
    // ResourceResolver binding the scheme resolves to nothing and the editor
    // opens an empty, unsaveable tab — the resolver IS the integration.
    bind(StudioDocumentResourceResolver).toSelf().inSingletonScope();
    bind(ResourceResolver).toService(StudioDocumentResourceResolver);
    bind(StudioDocumentOpener).toSelf().inSingletonScope();
    bind(GraphOpenHandler).toSelf().inSingletonScope();
    bind(MarkdownEditorContribution).toSelf().inSingletonScope();
    bind(FrontendApplicationContribution).toService(MarkdownEditorContribution);
    bind(CommandContribution).toService(MarkdownEditorContribution);
    bind(MenuContribution).toService(MarkdownEditorContribution);
    bind(MarkdownEditorConflictService).toSelf().inSingletonScope();
    bind(MarkdownEditorModel).toSelf();
    bind(MarkdownEditorWidget).toSelf();
    // Share with the team (share/), and the service it asks.
    bind(DocumentShareService).toDynamicValue(ctx =>
        ctx.container.get(WebSocketConnectionProvider).createProxy<DocumentShareService>(documentShareServicePath)
    ).inSingletonScope();
    bind(ShareSharingClient).toSelf().inSingletonScope();
    bind(ShareContribution).toSelf().inSingletonScope();
    bind(CommandContribution).toService(ShareContribution);
    bind(MenuContribution).toService(ShareContribution);
    bind(TabBarToolbarContribution).toService(ShareContribution);
    bind(FrontendApplicationContribution).toService(ShareContribution);
    // The numbers on the ribbon's buttons (Share's, above).
    bind(RibbonBadges).toSelf().inSingletonScope();
    // The right flank does not open on an assistant nobody asked for.
    bind(AssistantRevealGuard).toSelf().inSingletonScope();
    bind(FrontendApplicationContribution).toService(AssistantRevealGuard);
    // Two versions of a markdown document, rendered side by side.
    bind(MarkdownDiffWidget).toSelf();
    bind(MarkdownDiffOpenHandler).toSelf().inSingletonScope();
    bind(OpenHandler).toService(MarkdownDiffOpenHandler);
    bind(MarkdownDiffService).toSelf().inSingletonScope();
    bind(MarkdownDiffGitService).toDynamicValue(ctx =>
        ctx.container.get(WebSocketConnectionProvider).createProxy<MarkdownDiffGitService>(markdownDiffGitServicePath)
    ).inSingletonScope();
    bind(MarkdownDiffContribution).toSelf().inSingletonScope();
    bind(CommandContribution).toService(MarkdownDiffContribution);
    bind(MenuContribution).toService(MarkdownDiffContribution);
    bind(TabBarToolbarContribution).toService(MarkdownDiffContribution);
    bind(WidgetFactory).toDynamicValue(ctx => ({
        id: MarkdownDiffWidget.FACTORY_ID,
        createWidget: (options: { uri: string }) => {
            const widget = ctx.container.get<MarkdownDiffWidget>(MarkdownDiffWidget);
            widget.id = `${MarkdownDiffWidget.FACTORY_ID}:${options.uri}`;
            void widget.setInput(decodeMarkdownDiffUri(new URI(options.uri)));
            return widget;
        }
    })).inSingletonScope();
    bind(WorkspaceGraphFrontendController).toSelf().inSingletonScope();
    bind(FrontendApplicationContribution).toService(WorkspaceGraphFrontendController);
    bind(AnalyzeApplicationShellProvider).toFactory(ctx => () => ctx.container.get(ApplicationShell));
    bind(AnalyzeStudioClient).toSelf().inSingletonScope();
    bind(AnalyzeFrontendController).toSelf().inSingletonScope();
    bind(FrontendApplicationContribution).toService(AnalyzeFrontendController);
    // The Gearbox catalogue lists the backend's gear corpus when the workspace holds none.
    bind(GEARBOX_REMOTE_CATALOGUE).toConstantValue({
        load: () => loadRemoteGearCatalogue(),
        onDidChange: (listener: () => void) => remoteGearCatalogueChanged.event(listener),
    });
    // Deploy lists the organization's environments for the product's project (ADR-0043).
    bind(GEARBOX_DEPLOY_ENVIRONMENTS).toDynamicValue(ctx => {
        const client = ctx.container.get(AnalyzeStudioClient);
        return new DeployEnvironments(roots => client.scope(roots));
    }).inSingletonScope();
    // Build and Run report a build's start and end to the project (ADR-0045).
    bind(GEARBOX_BUILD_REPORTS).toDynamicValue(ctx => {
        const client = ctx.container.get(AnalyzeStudioClient);
        return new BuildReports(roots => client.scope(roots), isDesktopHost);
    }).inSingletonScope();
    // The product's description is read from and saved to Studio (ADR-0053).
    bind(GEARBOX_PRODUCT_DESCRIPTIONS).toDynamicValue(ctx => {
        const client = ctx.container.get(AnalyzeStudioClient);
        return new ProductDescriptions(roots => client.scope(roots));
    }).inSingletonScope();
    bind(WorkspaceGraphService).toDynamicValue(ctx => {
        const provider = ctx.container.get(WebSocketConnectionProvider);
        return provider.createProxy<WorkspaceGraphService>(
            workspaceGraphServicePath,
            ctx.container.get(WorkspaceGraphFrontendController) as never
        );
    }).inSingletonScope();
    bindViewContribution(bind, AnalyzeContribution);
    bind(FrontendApplicationContribution).toService(AnalyzeContribution);
    bindViewContribution(bind, WorkspaceGraphContribution);
    bind(FixedWorkspaceContribution).toSelf().inSingletonScope();
    bind(FrontendApplicationContribution).toService(FixedWorkspaceContribution);
    // Portal bridge. Without this binding the class is dead code: Theia only
    // ever instantiates what the container knows about, so no postMessage
    // listener is installed — the portal's theme never reaches the IDE, the
    // portal-issued API token never arrives, and Theia AI stays unconfigured
    // because it is configured from that token. Standalone (non-embedded)
    // sessions are unaffected: the contribution returns early when there is
    // no parent window.
    // The Studio colour themes: the portal's palette, which the bridge applies (#1073).
    bind(StudioThemeContribution).toSelf().inSingletonScope();
    bind(FrontendApplicationContribution).toService(StudioThemeContribution);
    bind(PortalOpenRequests).toSelf().inSingletonScope();
    bind(PortalBridgeContribution).toSelf().inSingletonScope();
    bind(FrontendApplicationContribution).toService(PortalBridgeContribution);
    bind(CommandContribution).toService(PortalBridgeContribution);

    // Reports this session into the portal's presence gear, and shows the
    // notes that come back. Bound after the bridge because it reads what the
    // bridge stores from the handshake.
    bind(PortalPresenceContribution).toSelf().inSingletonScope();
    bind(FrontendApplicationContribution).toService(PortalPresenceContribution);
    // The layout, not a view: nothing to toggle, so nothing to bind a view
    // contribution for.
    bind(StudioContribution).toSelf().inSingletonScope();
    bind(FrontendApplicationContribution).toService(StudioContribution);
    bindViewContribution(bind, OperationsContribution);
    bind(FrontendApplicationContribution).toService(OperationsContribution);
    bind(FrontendApplicationContribution).toService(AuditFrontendController);
    bindViewContribution(bind, WorkspaceSourcesContribution);
    bind(FrontendApplicationContribution).toService(WorkspaceSourcesContribution);
    // Orca agents panel. The service is a plain proxy — the runtime pushes
    // nothing at us yet, so the panel polls on open and on demand.
    bind(OrcaService).toDynamicValue(ctx =>
        ctx.container.get(WebSocketConnectionProvider).createProxy<OrcaService>(orcaServicePath)
    ).inSingletonScope();
    // An agent's terminal, live in a terminal tab: the backend streams its PTY
    // and pushes it through this client.
    bind(OrcaTerminalFrontendClient).toSelf().inSingletonScope();
    bind(OrcaTerminalService).toDynamicValue(ctx =>
        ctx.container.get(WebSocketConnectionProvider).createProxy<OrcaTerminalService>(
            orcaTerminalServicePath,
            ctx.container.get(OrcaTerminalFrontendClient)
        )
    ).inSingletonScope();
    bind(OrcaTerminalOpener).toSelf().inSingletonScope();
    bind(OrcaPairingCommands).toSelf().inSingletonScope();
    bind(CommandContribution).toService(OrcaPairingCommands);
    bindViewContribution(bind, OrcaContribution);
    // Projects opened on the desktop, in the member's own Orca (#497). Inert
    // in a session: the backend answers `enabled: false` there.
    bind(DesktopOrcaProjectSync).toSelf().inSingletonScope();
    bind(FrontendApplicationContribution).toService(DesktopOrcaProjectSync);
    bind(PreferenceContribution).toConstantValue({ schema: ORCA_PROJECTS_PREFERENCE_SCHEMA });
    bind(OperationsWidget).toSelf();
    bind(WorkspaceGraphWidget).toSelf();
    bind(AnalyzeWidget).toSelf();
    bind(ObjectDetailsWidget).toSelf();
    // ADR-0027: the desktop Studio's sign-in and workspace view; opens only when
    // the IDE backend is connected to a Studio (STUDIO_DESKTOP_URL).
    bind(DesktopStudioWidget).toSelf().inSingletonScope();
    bind(WidgetFactory).toDynamicValue(ctx => ({
        id: DESKTOP_STUDIO_WIDGET_ID,
        createWidget: () => ctx.container.get<DesktopStudioWidget>(DesktopStudioWidget)
    })).inSingletonScope();
    bindViewContribution(bind, DesktopStudioContribution);
    bind(FrontendApplicationContribution).toService(DesktopStudioContribution);
    // #480: the assistants a desktop fetches on first need; inert in a session.
    bind(DesktopAssistantsContribution).toSelf().inSingletonScope();
    bind(FrontendApplicationContribution).toService(DesktopAssistantsContribution);
    bind(CommandContribution).toService(DesktopAssistantsContribution);
    // ADR-0027 §6: the portal's "Open in desktop" link, `cfstudio://open?...`,
    // which Theia delivers here from the operating system (`electron.uriScheme`).
    bind(DesktopLinkHandler).toSelf().inSingletonScope();
    bind(OpenHandler).toService(DesktopLinkHandler);
    bind(WorkspaceSourcesWidget).toSelf();
    bind(OrcaWidget).toSelf();
    bind(WidgetFactory).toDynamicValue(ctx => ({
        id: OperationsWidget.ID,
        createWidget: () => ctx.container.get<OperationsWidget>(OperationsWidget)
    })).inSingletonScope();
    bind(WidgetFactory).toDynamicValue(ctx => ({
        id: WorkspaceGraphWidget.ID,
        createWidget: () => ctx.container.get<WorkspaceGraphWidget>(WorkspaceGraphWidget)
    })).inSingletonScope();
    // The components reference: the portal's catalogue joined with the Gearbox
    // engine's gears, from one backend read. Host-agnostic (StudioApi.fetch).
    bindViewContribution(bind, ComponentsReferenceContribution);
    bind(ComponentsReferenceWidget).toSelf();
    bind(WidgetFactory).toDynamicValue(ctx => ({
        id: ComponentsReferenceWidget.ID,
        createWidget: () => ctx.container.get<ComponentsReferenceWidget>(ComponentsReferenceWidget)
    })).inSingletonScope();
    // The roadmap report: what the roadmap board plans and whether the plan
    // holds, from one backend read; saved as a workbook through the file dialog.
    bindViewContribution(bind, RoadmapReportContribution);
    bind(RoadmapReportWidget).toSelf();
    bind(WidgetFactory).toDynamicValue(ctx => ({
        id: RoadmapReportWidget.ID,
        createWidget: () => ctx.container.get<RoadmapReportWidget>(RoadmapReportWidget)
    })).inSingletonScope();
    bindViewContribution(bind, ArtifactGraphContribution);
    bind(ArtifactGraphWidget).toSelf();
    bind(WidgetFactory).toDynamicValue(ctx => ({
        id: ArtifactGraphWidget.ID,
        createWidget: () => ctx.container.get<ArtifactGraphWidget>(ArtifactGraphWidget)
    })).inSingletonScope();
    bind(WidgetFactory).toDynamicValue(ctx => ({
        id: AnalyzeWidget.ID,
        createWidget: () => ctx.container.get<AnalyzeWidget>(AnalyzeWidget)
    })).inSingletonScope();
    bind(WidgetFactory).toDynamicValue(ctx => ({
        id: ObjectDetailsWidget.ID,
        createWidget: () => ctx.container.get<ObjectDetailsWidget>(ObjectDetailsWidget)
    })).inSingletonScope();
    bind(WidgetFactory).toDynamicValue(ctx => ({
        id: WorkspaceSourcesWidget.ID,
        createWidget: () => ctx.container.get<WorkspaceSourcesWidget>(WorkspaceSourcesWidget)
    })).inSingletonScope();
    bind(WidgetFactory).toDynamicValue(ctx => ({
        id: OrcaWidget.ID,
        createWidget: () => ctx.container.get<OrcaWidget>(OrcaWidget)
    })).inSingletonScope();
    bind(WidgetFactory).toDynamicValue(ctx => ({
        id: MarkdownEditorOpenHandler.ID,
        createWidget: async (options: { uri: string }) => {
            const widget = ctx.container.get<MarkdownEditorWidget>(MarkdownEditorWidget);
            await widget.configure(options);
            return widget;
        }
    })).inSingletonScope();
});
