import { inject, injectable } from '@theia/core/shared/inversify';
import { FrontendApplicationContribution } from '@theia/core/lib/browser/frontend-application-contribution';
import { FrontendApplicationStateService } from '@theia/core/lib/browser/frontend-application-state';
import { PerspectiveService } from '@theia/core/lib/browser/perspective-service';
import { ApplicationShell } from '@theia/core/lib/browser/shell/application-shell';
import { StatusBar, StatusBarAlignment } from '@theia/core/lib/browser/status-bar';
import { StorageService } from '@theia/core/lib/browser/storage-service';
import { CommandContribution, CommandRegistry } from '@theia/core/lib/common/command';
import { Disposable, DisposableCollection } from '@theia/core/lib/common/disposable';
import { Event } from '@theia/core/lib/common/event';
import { MessageService } from '@theia/core/lib/common/message-service';
import { HostedPluginSupport } from '@theia/plugin-ext/lib/hosted/browser/hosted-plugin';
import { PluginViewRegistry } from '@theia/plugin-ext/lib/main/browser/view/plugin-view-registry';
import { WebviewWidget } from '@theia/plugin-ext/lib/main/browser/webview/webview';
import { TerminalWidget } from '@theia/terminal/lib/browser/base/terminal-widget';
import { WorkspaceService } from '@theia/workspace/lib/browser/workspace-service';
import { GLASSHOUSE_CHAT_COMMAND, GLASSHOUSE_PERSPECTIVE_ID,
    WORKBENCH_PERSPECTIVE_ID, SPECIFICATION_PERSPECTIVE_ID, isGlasshouseLaunch } from '../common/studio-modes';
import { EXPLORER } from './studio-mode-layout';
import { GlasshousePhoneLayout } from './glasshouse-phone';
import { WorkspaceSuggestionGate } from './workspace-suggestion-gate';
import { PortalOpenRequests } from './portal-open-requests';

// Theia prefixes the container declared in OpenChamber's VSIX manifest.
const CHAT_CONTAINER = 'workbench.view.extension.openchamber';
const CHAT_VIEW = 'openchamber.chatView';
const CHAT_TAB_OWNER = `plugin-view-container:${CHAT_CONTAINER}`;
const NEW_CHAT = 'openchamber.newSession';
const SETTINGS_COMMAND = 'studio.glasshouse.settings';
const SETTINGS_KEY = 'studio.glasshouse.workbench';
const CHAT_STATUS = 'studio.glasshouse.chat-status';

interface WorkbenchSettings {
    layout?: typeof GLASSHOUSE_PERSPECTIVE_ID | typeof WORKBENCH_PERSPECTIVE_ID;
    menuBar?: boolean;
    fileExplorer?: boolean;
}

@injectable()
export class GlasshouseWorkbench implements FrontendApplicationContribution, CommandContribution, WorkspaceSuggestionGate {
    protected readonly toDispose = new DisposableCollection();
    protected stopped = false;
    protected pendingChat?: Promise<void>;
    protected draftRequested = false;
    protected specificationSized = false;
    protected settings: WorkbenchSettings = {};
    protected readonly settingsReady: Promise<void>;

    constructor(
        @inject(ApplicationShell) protected readonly shell: ApplicationShell,
        @inject(FrontendApplicationStateService) protected readonly appState: FrontendApplicationStateService,
        @inject(PerspectiveService) protected readonly perspectives: PerspectiveService,
        @inject(HostedPluginSupport) protected readonly plugins: HostedPluginSupport,
        @inject(PluginViewRegistry) protected readonly views: PluginViewRegistry,
        @inject(MessageService) protected readonly messages: MessageService,
        @inject(CommandRegistry) protected readonly commands: CommandRegistry,
        @inject(WorkspaceService) protected readonly workspace: WorkspaceService,
        @inject(PortalOpenRequests) protected readonly openRequests: PortalOpenRequests,
        @inject(StorageService) protected readonly storage: StorageService,
        @inject(StatusBar) protected readonly statusBar: StatusBar,
        @inject(GlasshousePhoneLayout) protected readonly phone: GlasshousePhoneLayout,
    ) {
        this.settingsReady = this.storage.getData<WorkbenchSettings>(SETTINGS_KEY, {}).then(settings => {
            this.settings = settings;
        }).catch(error => console.warn('studio: could not read Glasshouse settings', error));
    }

    registerCommands(commands: CommandRegistry): void {
        this.toDispose.push(commands.registerCommand({ id: SETTINGS_COMMAND }, {
            execute: (change?: WorkbenchSettings) => this.workbenchSettings(change),
        }));
        this.toDispose.push(commands.registerCommand({
            id: 'studio.glasshouse.open',
            category: 'Glasshouse',
            label: 'Open Workbench',
        }, { execute: () => this.perspectives.switchPerspective(GLASSHOUSE_PERSPECTIVE_ID) }));
        this.toDispose.push(commands.registerCommand({
            id: GLASSHOUSE_CHAT_COMMAND,
            category: 'Glasshouse',
            label: 'Show OpenChamber',
        }, {
            isVisible: () => this.isActive(),
            isEnabled: () => this.isActive(),
            execute: () => {
                const chat = this.shell.getWidgets('main').find(widget => widget.id === `plugin-view-container:${CHAT_CONTAINER}`);
                return chat ? this.shell.revealWidget(chat.id) : this.showChat();
            },
        }));
    }

    onDidInitializeLayout(): void {
        // The workbench must be visible before Lumino can resize the side panels.
        void Promise.all([this.appState.reachedState('ready'), this.settingsReady]).then(async () => {
            if (this.stopped) {
                return;
            }
            const rightTabs = this.shell.rightPanelHandler.tabBar;
            const onRightSelection = (): void => {
                // Let the shell finish processing the new selection before folding the panel.
                queueMicrotask(() => {
                    if (!this.stopped && this.isActive() && !this.isSpecification() && rightTabs.currentTitle) {
                        void this.shell.collapsePanel('right');
                    }
                });
            };
            rightTabs.currentChanged.connect(onRightSelection);
            this.toDispose.push(Disposable.create(() => rightTabs.currentChanged.disconnect(onRightSelection)));
            this.toDispose.push(this.perspectives.onDidChangePerspective(() => this.applyLayout()));
            // On a phone the chat is a main-area tab beside the document; wide again, it returns to its side.
            this.toDispose.push(this.phone.onDidChange(() => this.isActive() && this.showChat()));
            // The portal opened something (a spec, a file) before the IDE was
            // ready: that view stays in front, in the perspective it chose,
            // instead of the full-width chat covering it with a new draft.
            const preferred = isGlasshouseLaunch(window.location.search) && !this.openRequests.any
                && this.perspectives.getActivePerspectiveId() !== SPECIFICATION_PERSPECTIVE_ID
                ? this.settings.layout ?? GLASSHOUSE_PERSPECTIVE_ID
                : this.perspectives.getActivePerspectiveId();
            if (preferred && preferred !== this.perspectives.getActivePerspectiveId()) {
                await this.perspectives.switchPerspective(preferred);
            } else {
                this.applyLayout();
            }
        }).catch(error => console.warn('studio: could not open Glasshouse', error));
    }

    protected async workbenchSettings(change?: WorkbenchSettings): Promise<WorkbenchSettings> {
        await this.settingsReady;
        if (change) {
            if (change.layout === GLASSHOUSE_PERSPECTIVE_ID || change.layout === WORKBENCH_PERSPECTIVE_ID) {
                await this.perspectives.switchPerspective(change.layout);
                this.settings.layout = change.layout;
            }
            if (typeof change.menuBar === 'boolean') {
                this.settings.menuBar = change.menuBar;
                this.applyMenuBar();
            }
            if (typeof change.fileExplorer === 'boolean') {
                this.settings.fileExplorer = change.fileExplorer;
                await this.applyExplorer();
            }
            await this.storage.setData(SETTINGS_KEY, this.settings);
        }
        const active = this.perspectives.getActivePerspectiveId();
        return {
            layout: active === GLASSHOUSE_PERSPECTIVE_ID || active === WORKBENCH_PERSPECTIVE_ID ? active : undefined,
            menuBar: this.settings.menuBar ?? false,
            fileExplorer: this.settings.fileExplorer ?? false,
        };
    }

    protected applyLayout(): void {
        if (!this.isSpecification()) {
            this.specificationSized = false;
        }
        this.applyMenuBar();
        if (!this.isActive()) {
            void this.statusBar.removeElement(CHAT_STATUS);
            return;
        }
        void this.statusBar.setElement(CHAT_STATUS, {
            text: '$(comment-discussion)',
            alignment: StatusBarAlignment.RIGHT,
            priority: 39,
            name: 'OpenChamber',
            tooltip: 'Show OpenChamber',
            className: 'studio-status-chat',
            command: GLASSHOUSE_CHAT_COMMAND,
        });
        if (this.isSpecification()) {
            void this.shell.collapsePanel('left');
            void this.shell.collapsePanel('bottom');
        } else {
            void this.shell.collapsePanel('right');
        }
        for (const area of ['main', 'bottom', 'left', 'right'] as const) {
            for (const widget of this.shell.getWidgets(area)) {
                if (widget instanceof TerminalWidget) {
                    // The other perspective keeps its layout and can reattach the widget.
                    widget.parent = null;
                }
            }
        }
        void this.applyExplorer();
        void this.showChat();
    }

    protected applyMenuBar(): void {
        if (this.isActive()) {
            const show = !this.isSpecification() && this.settings.menuBar === true;
            document.body.dataset.glasshouseMenuBar = show ? 'visible' : 'hidden';
            this.shell.topPanel.setHidden(!show);
        } else if (document.body.dataset.glasshouseMenuBar) {
            delete document.body.dataset.glasshouseMenuBar;
            this.shell.topPanel.show();
        }
    }

    protected async applyExplorer(): Promise<void> {
        if (this.isActive() && !this.isSpecification()) {
            if (this.settings.fileExplorer === true) {
                await this.shell.revealWidget(EXPLORER.id);
            } else if (this.shell.getCurrentWidget('left')?.id === EXPLORER.id) {
                await this.shell.collapsePanel('left');
            }
        }
    }

    onStop(): void {
        this.stopped = true;
        this.toDispose.dispose();
        void this.statusBar.removeElement(CHAT_STATUS);
    }

    async suppresses(): Promise<boolean> {
        return isGlasshouseLaunch(window.location.search) || this.isActive();
    }

    protected isActive(): boolean {
        const active = this.perspectives.getActivePerspectiveId();
        return active === GLASSHOUSE_PERSPECTIVE_ID || active === SPECIFICATION_PERSPECTIVE_ID;
    }

    protected isSpecification(): boolean {
        return this.perspectives.getActivePerspectiveId() === SPECIFICATION_PERSPECTIVE_ID;
    }

    protected showChat(): Promise<void> {
        this.pendingChat ??= this.openChat().catch(error => {
            console.warn('studio: could not open OpenChamber', error);
            void this.messages.warn('OpenChamber could not open.');
        }).finally(() => { this.pendingChat = undefined; });
        return this.pendingChat;
    }

    protected async openChat(): Promise<void> {
        await this.plugins.didStart;
        if (this.stopped || !this.isActive()) {
            return;
        }
        // Theia can create an empty webview before it starts the extension host.
        // Activate its provider explicitly so revealing that view also loads chat.
        await this.plugins.activateByViewContainer(CHAT_CONTAINER);
        if (this.stopped || !this.isActive()) {
            return;
        }
        // Opening the view makes it the tab in front; on a phone that is a main-area tab.
        const front = this.phone.active && this.isSpecification() ? this.shell.getCurrentWidget('main') : undefined;
        const chat = await this.views.openViewContainer(CHAT_CONTAINER);
        if (!chat) {
            void this.messages.warn('OpenChamber is unavailable in this session.');
            return;
        }
        if (this.stopped || !this.isActive()) {
            return;
        }
        await this.prepareDraft();
        const area = this.isSpecification() && !this.phone.active ? 'right' : 'main';
        if (this.shell.getAreaFor(chat) !== area) {
            await this.shell.addWidget(chat, { area });
        }
        if (this.isActive() && front && front !== chat && !front.isDisposed) {
            // On a phone the specification stays in front and the chat is the tab beside it.
            await this.shell.revealWidget(front.id);
        } else if (this.isActive() && !(this.phone.active && this.isSpecification())) {
            await this.shell.revealWidget(chat.id);
            if (this.isSpecification() && !this.phone.active && !this.specificationSized) {
                this.shell.resize(Math.round(this.shell.node.clientWidth * 0.3), 'right');
                this.specificationSized = true;
            }
        }
    }

    protected async prepareDraft(): Promise<void> {
        // With several repositories, OpenChamber's session list lets the user
        // choose which one to work in without opening a picker over the editor.
        if (this.draftRequested || this.workspace.tryGetRoots().length !== 1) {
            return;
        }
        const view = await this.views.getView(CHAT_VIEW);
        const webview = view?.widgets.find((widget): widget is WebviewWidget => widget instanceof WebviewWidget);
        if (!webview) {
            return;
        }
        this.draftRequested = true;
        // The extension's readiness message comes from the mounted sidebar.
        // Earlier command messages can arrive before it starts listening.
        this.toDispose.push(Event.once(Event.filter(webview.onMessage, msg => msg?.type === 'webview:ready'))(() => {
            if (this.isActive()) {
                // OpenChamber's command reveals its view; on a phone the specification stays in front.
                const front = this.phone.active && this.isSpecification() ? this.shell.getCurrentWidget('main') : undefined;
                void this.commands.executeCommand(NEW_CHAT).then(() => {
                    if (front && front.id !== CHAT_TAB_OWNER && !front.isDisposed) {
                        return this.shell.revealWidget(front.id);
                    }
                }).catch(error => {
                    console.warn('studio: could not start an OpenChamber draft', error);
                });
            }
        }));
    }
}
