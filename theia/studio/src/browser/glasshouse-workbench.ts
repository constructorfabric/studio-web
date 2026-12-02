import { inject, injectable } from '@theia/core/shared/inversify';
import { FrontendApplicationContribution } from '@theia/core/lib/browser/frontend-application-contribution';
import { FrontendApplicationStateService } from '@theia/core/lib/browser/frontend-application-state';
import { PerspectiveService } from '@theia/core/lib/browser/perspective-service';
import { ApplicationShell } from '@theia/core/lib/browser/shell/application-shell';
import { StatusBar, StatusBarAlignment } from '@theia/core/lib/browser/status-bar';
import { StorageService } from '@theia/core/lib/browser/storage-service';
import { CommandContribution, CommandRegistry } from '@theia/core/lib/common/command';
import { DisposableCollection } from '@theia/core/lib/common/disposable';
import { Event } from '@theia/core/lib/common/event';
import { MessageService } from '@theia/core/lib/common/message-service';
import { HostedPluginSupport } from '@theia/plugin-ext/lib/hosted/browser/hosted-plugin';
import { PluginViewRegistry } from '@theia/plugin-ext/lib/main/browser/view/plugin-view-registry';
import { WebviewWidget } from '@theia/plugin-ext/lib/main/browser/webview/webview';
import { TerminalWidget } from '@theia/terminal/lib/browser/base/terminal-widget';
import { WorkspaceService } from '@theia/workspace/lib/browser/workspace-service';
import { GLASSHOUSE_CHAT_COMMAND, GLASSHOUSE_PERSPECTIVE_ID, GLASSHOUSE_TERMINAL_COMMAND,
    WORKBENCH_PERSPECTIVE_ID, isGlasshouseLaunch } from '../common/studio-modes';
import { EXPLORER } from './studio-mode-layout';
import { WorkspaceSuggestionGate } from './workspace-suggestion-gate';

// Theia prefixes the container declared in OpenChamber's VSIX manifest.
const CHAT_CONTAINER = 'workbench.view.extension.openchamber';
const CHAT_VIEW = 'openchamber.chatView';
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
        @inject(StorageService) protected readonly storage: StorageService,
        @inject(StatusBar) protected readonly statusBar: StatusBar,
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
            label: 'Toggle OpenChamber',
        }, {
            isVisible: () => this.isActive(),
            isEnabled: () => this.isActive(),
            execute: () => {
                const current = this.shell.getCurrentWidget('right');
                if (current?.id === `plugin-view-container:${CHAT_CONTAINER}` && this.shell.isExpanded('right')) {
                    return this.shell.collapsePanel('right');
                }
                return this.showChat(true);
            },
        }));
        this.toDispose.push(commands.registerCommand({
            id: GLASSHOUSE_TERMINAL_COMMAND,
            category: 'Glasshouse',
            label: 'Toggle Terminal',
        }, {
            isVisible: () => this.isActive(),
            isEnabled: () => this.isActive(),
            execute: () => this.toggleTerminal(),
        }));
    }

    onDidInitializeLayout(): void {
        // The workbench must be visible before Lumino can resize the side panels.
        void Promise.all([this.appState.reachedState('ready'), this.settingsReady]).then(async () => {
            if (this.stopped) {
                return;
            }
            this.toDispose.push(this.perspectives.onDidChangePerspective(() => this.applyLayout()));
            const preferred = isGlasshouseLaunch(window.location.search)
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
            fileExplorer: this.settings.fileExplorer ?? true,
        };
    }

    protected applyLayout(): void {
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
            tooltip: 'Toggle OpenChamber',
            className: 'studio-status-chat',
            command: GLASSHOUSE_CHAT_COMMAND,
        });
        void this.applyExplorer();
        void this.showChat();
    }

    protected applyMenuBar(): void {
        if (this.isActive()) {
            const show = this.settings.menuBar === true;
            document.body.dataset.glasshouseMenuBar = show ? 'visible' : 'hidden';
            this.shell.topPanel.setHidden(!show);
        } else if (document.body.dataset.glasshouseMenuBar) {
            delete document.body.dataset.glasshouseMenuBar;
            this.shell.topPanel.show();
        }
    }

    protected async applyExplorer(): Promise<void> {
        if (this.isActive()) {
            if (this.settings.fileExplorer !== false) {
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
        return this.perspectives.getActivePerspectiveId() === GLASSHOUSE_PERSPECTIVE_ID;
    }

    protected async toggleTerminal(): Promise<void> {
        const current = this.shell.getCurrentWidget('bottom');
        if (current instanceof TerminalWidget && this.shell.isExpanded('bottom')) {
            await this.shell.collapsePanel('bottom');
            return;
        }
        const findTerminal = () => this.shell.getWidgets('bottom').find(widget => widget instanceof TerminalWidget);
        let terminal = findTerminal();
        if (!terminal) {
            await this.commands.executeCommand('terminal:new');
            terminal = findTerminal();
        }
        if (terminal) {
            // Select the terminal tab before focusing. Expanding the dock can
            // restore a different tab, such as Problems, as its current view.
            await this.shell.revealWidget(terminal.id);
            await this.shell.activateWidget(terminal.id);
        }
    }

    protected showChat(focus = false): Promise<void> {
        this.pendingChat ??= this.openChat(focus).catch(error => {
            console.warn('studio: could not open OpenChamber', error);
            void this.messages.warn('OpenChamber could not open.');
        }).finally(() => { this.pendingChat = undefined; });
        return this.pendingChat;
    }

    protected async openChat(focus: boolean): Promise<void> {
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
        const chat = await this.views.openViewContainer(CHAT_CONTAINER);
        if (!chat) {
            void this.messages.warn('OpenChamber is unavailable in this session.');
            return;
        }
        if (this.stopped || !this.isActive()) {
            return;
        }
        await this.prepareDraft();
        if (this.shell.getAreaFor(chat) !== 'right') {
            await this.shell.addWidget(chat, { area: 'right' });
            const width = this.shell.node.clientWidth;
            const rightWidth = Math.round(Math.min(412, width * 0.30));
            const leftWidth = Math.round(Math.min(212, width * 0.18));
            this.shell.resize(rightWidth, 'right');
            this.shell.resize(leftWidth, 'left');
        }
        if (focus) {
            await this.shell.activateWidget(chat.id);
        } else {
            await this.shell.revealWidget(chat.id);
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
                void this.commands.executeCommand(NEW_CHAT).catch(error => {
                    console.warn('studio: could not start an OpenChamber draft', error);
                });
            }
        }));
    }
}
