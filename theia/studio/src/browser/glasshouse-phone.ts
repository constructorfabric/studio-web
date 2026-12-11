// A phone layout for the Glasshouse and Specification modes, in the web session.
//
// On a narrow screen the desktop arrangement wastes most of the width: the
// rail takes a strip on the left, a side panel beside the chat leaves neither
// readable, and the status line repeats what the phone cannot act on. Here
// one thing fills the screen at a time:
//
//   - the main area's tabs are the navigation: the chat, and any document;
//   - the side panels leave the layout when they are closed (no rail), and a
//     side view opened from the tab bar's Files button fills the screen until
//     a file opens or its Back button is pressed;
//   - the status line is hidden; the boundary's shield moves to the tab bar.
//
// The width alone decides, so a narrow desktop window gets the same layout and
// rotating a phone switches without a reload. Nothing is stored: the desktop
// layout is what the session restores when the window is wide again.

import { inject, injectable } from '@theia/core/shared/inversify';
import { FrontendApplicationContribution } from '@theia/core/lib/browser/frontend-application-contribution';
import { FrontendApplicationStateService } from '@theia/core/lib/browser/frontend-application-state';
import { PerspectiveService, WidgetAreaResolverImpl } from '@theia/core/lib/browser/perspective-service';
import { ApplicationShell } from '@theia/core/lib/browser/shell/application-shell';
import { SidePanelHandler } from '@theia/core/lib/browser/shell/side-panel-handler';
import { TabBarToolbarContribution, TabBarToolbarRegistry } from '@theia/core/lib/browser/shell/tab-bar-toolbar';
import { StatusBarImpl } from '@theia/core/lib/browser/status-bar/status-bar';
import { Widget } from '@theia/core/lib/browser/widgets';
import { CommandContribution, CommandRegistry } from '@theia/core/lib/common/command';
import { Disposable, DisposableCollection } from '@theia/core/lib/common/disposable';
import { Emitter, Event } from '@theia/core/lib/common/event';
import { MessageService } from '@theia/core/lib/common/message-service';
import { PreferenceService } from '@theia/core/lib/common';
import { GLASSHOUSE_PERSPECTIVE_ID, SPECIFICATION_PERSPECTIVE_ID } from '../common/studio-modes';
import { glasshouseBoundaryOn } from './glasshouse-flags';
import { EXPLORER } from './studio-mode-layout';

/** At or below this width the Glasshouse modes use the phone layout. */
export const PHONE_MAX_WIDTH = 640;
export const PHONE_QUERY = `(max-width: ${PHONE_MAX_WIDTH}px)`;

const STYLE_ID = 'studio-glasshouse-phone';
const FILES_COMMAND = 'studio.glasshouse.phone.files';
const BACK_COMMAND = 'studio.glasshouse.phone.back';
const BOUNDARY_COMMAND = 'studio.glasshouse.phone.boundary';
const CHAT_WIDGET = 'plugin-view-container:workbench.view.extension.openchamber';
const CHAT_TAB = `shell-tab-${CHAT_WIDGET}`;

/** Whether the phone layout is on. Read by code that must not load this module's services. */
export function isPhoneLayout(): boolean {
    return document.body.dataset.studioPhone === 'on';
}

/** Whether the phone layout applies to a window this wide in this perspective. */
export function phoneLayoutApplies(narrow: boolean, perspective: string | undefined): boolean {
    return narrow && (perspective === GLASSHOUSE_PERSPECTIVE_ID || perspective === SPECIFICATION_PERSPECTIVE_ID);
}

const PHONE = 'body[data-studio-phone="on"]';
export const PHONE_CSS = `
/* The chat tab is the home screen: it cannot be closed by a stray tap, and its label is short. */
${PHONE} .lm-TabBar-tab[id="${CHAT_TAB}"] .lm-TabBar-tabCloseIcon { display: none !important; }
${PHONE} .lm-TabBar-tab[id="${CHAT_TAB}"] .lm-TabBar-tabLabel { font-size: 0; }
${PHONE} .lm-TabBar-tab[id="${CHAT_TAB}"] .lm-TabBar-tabLabel::after { content: 'Chat'; font-size: var(--theia-ui-font-size1); }
/* Room for the tabs: OpenChamber's own window and agent-manager actions have no use on a phone. */
${PHONE} #theia-main-content-panel .lm-TabBar-toolbar .item:has(> [id^="openchamber.openCurrentOrNewSessionInEditor"]),
${PHONE} #theia-main-content-panel .lm-TabBar-toolbar .item:has(> [id^="openchamber.openAgentManager"]) { display: none !important; }
/* Finger-sized targets in the tab bar. */
${PHONE} #theia-main-content-panel .lm-TabBar-toolbar .item > div { min-width: 28px; min-height: 28px; display: flex; align-items: center; justify-content: center; }
${PHONE} #theia-main-content-panel .lm-TabBar-tab { min-width: 0; }
`;

/**
 * Takes a closed side panel out of the layout while the phone layout is on.
 * Theia keeps a closed panel's rail (and its width) in the split; on a phone
 * that strip is space the chat needs. Opening a view shows the panel again,
 * because Theia's own refresh un-hides a panel that has a current view.
 */
@injectable()
export class StudioSidePanelHandler extends SidePanelHandler {
    protected readonly onDidRefreshEmitter = new Emitter<void>();
    /** Fires after every refresh: a view opened or closed in this panel. */
    readonly onDidRefresh: Event<void> = this.onDidRefreshEmitter.event;

    override refresh(): void {
        super.refresh();
        if (isPhoneLayout() && this.tabBar.currentTitle === null) {
            this.container.setHidden(true);
        }
        // The emitter is a field, and Theia's own constructor work may refresh before it is set.
        this.onDidRefreshEmitter?.fire();
    }

    /** Whether a view is open in this panel. */
    get open(): boolean {
        return this.tabBar.currentTitle !== null;
    }
}

/**
 * A perspective pins its views to areas (Specification puts the chat on the
 * left), and the shell sends every placement through this resolver. On a
 * phone the chat is a main-area tab whatever the perspective says.
 */
@injectable()
export class StudioWidgetAreaResolver extends WidgetAreaResolverImpl {
    override resolveArea(widgetId: string, requestedArea: ApplicationShell.Area): ApplicationShell.Area | undefined {
        if (widgetId === CHAT_WIDGET && isPhoneLayout()) {
            return 'main';
        }
        return super.resolveArea(widgetId, requestedArea);
    }
}

@injectable()
export class GlasshousePhoneLayout implements FrontendApplicationContribution, CommandContribution, TabBarToolbarContribution {
    protected readonly toDispose = new DisposableCollection();
    protected readonly onDidChangeEmitter = new Emitter<boolean>();
    /** Fires with the new state whenever the phone layout turns on or off. */
    readonly onDidChange: Event<boolean> = this.onDidChangeEmitter.event;
    protected readonly onDidChangeToolbarEmitter = new Emitter<void>();
    protected media?: MediaQueryList;
    protected phone = false;
    protected movingChat = false;

    constructor(
        @inject(ApplicationShell) protected readonly shell: ApplicationShell,
        @inject(PerspectiveService) protected readonly perspectives: PerspectiveService,
        @inject(FrontendApplicationStateService) protected readonly appState: FrontendApplicationStateService,
        @inject(StatusBarImpl) protected readonly statusBar: StatusBarImpl,
        @inject(MessageService) protected readonly messages: MessageService,
        @inject(PreferenceService) protected readonly preferences: PreferenceService,
    ) { }

    get active(): boolean {
        return this.phone;
    }

    onStart(): void {
        if (typeof window.matchMedia !== 'function') {
            return;
        }
        const style = document.createElement('style');
        style.id = STYLE_ID;
        style.textContent = PHONE_CSS;
        document.head.appendChild(style);
        this.toDispose.push(Disposable.create(() => style.remove()));
        const media = window.matchMedia(PHONE_QUERY);
        this.media = media;
        const onMedia = (): void => this.update();
        media.addEventListener('change', onMedia);
        this.toDispose.push(Disposable.create(() => media.removeEventListener('change', onMedia)));
        this.toDispose.push(this.onDidChangeEmitter);
        this.toDispose.push(this.onDidChangeToolbarEmitter);
    }

    onDidInitializeLayout(): void {
        void this.appState.reachedState('ready').then(() => {
            this.toDispose.push(this.perspectives.onDidChangePerspective(() => this.update()));
            // Placed after the shell's own work: a perspective places its views after it says it changed.
            this.toDispose.push(this.shell.onDidAddWidget(widget => setTimeout(() => this.onWidgetPlaced(widget))));
            this.toDispose.push(this.shell.onDidChangeActiveWidget(({ newValue }) => newValue && setTimeout(() => this.onWidgetPlaced(newValue))));
            for (const handler of [this.shell.leftPanelHandler, this.shell.rightPanelHandler]) {
                if (handler instanceof StudioSidePanelHandler) {
                    this.toDispose.push(handler.onDidRefresh(() => this.fitSides()));
                }
            }
            this.update();
        });
    }

    onStop(): void {
        this.toDispose.dispose();
        delete document.body.dataset.studioPhone;
    }

    protected update(): void {
        const phone = phoneLayoutApplies(!!this.media?.matches, this.perspectives.getActivePerspectiveId());
        if (phone === this.phone) {
            return;
        }
        this.phone = phone;
        if (phone) {
            document.body.dataset.studioPhone = 'on';
            this.statusBar.setHidden(true);
            void this.shell.collapsePanel('left');
            void this.shell.collapsePanel('right');
            void this.shell.collapsePanel('bottom');
            void this.moveChatToMain();
        } else {
            delete document.body.dataset.studioPhone;
            // The status line's own rule, as StatusBarImpl applies it.
            this.statusBar.setHidden(!this.preferences.get('workbench.statusBar.visible', true));
        }
        this.shell.leftPanelHandler.refresh();
        this.shell.rightPanelHandler.refresh();
        this.fitSides();
        this.onDidChangeToolbarEmitter.fire();
        this.onDidChangeEmitter.fire(phone);
    }

    registerCommands(commands: CommandRegistry): void {
        commands.registerCommand({ id: FILES_COMMAND, label: 'Files', iconClass: 'codicon codicon-files' }, {
            isEnabled: () => this.phone,
            execute: () => this.showSideView(EXPLORER.id),
        });
        commands.registerCommand({ id: BACK_COMMAND, label: 'Back', iconClass: 'codicon codicon-arrow-left' }, {
            isEnabled: () => this.phone,
            execute: () => this.closeSideViews(),
        });
        commands.registerCommand({ id: BOUNDARY_COMMAND, label: 'Boundary on', iconClass: 'codicon codicon-shield' }, {
            isEnabled: () => this.phone,
            execute: () => this.messages.info('Boundary on: the agent works on the code here, and code does not leave the session.'),
        });
    }

    registerToolbarItems(registry: TabBarToolbarRegistry): void {
        const onDidChange = this.onDidChangeToolbarEmitter.event;
        registry.registerItem({
            id: FILES_COMMAND,
            command: FILES_COMMAND,
            tooltip: 'Files',
            priority: -10,
            isVisible: widget => this.phone && !!widget && this.shell.getAreaFor(widget) === 'main',
            onDidChange,
        });
        registry.registerItem({
            id: BOUNDARY_COMMAND,
            command: BOUNDARY_COMMAND,
            tooltip: 'Boundary on',
            priority: 100,
            isVisible: widget => this.phone && !!widget && glasshouseBoundaryOn() && this.shell.getAreaFor(widget) === 'main',
            onDidChange,
        });
        registry.registerItem({
            id: BACK_COMMAND,
            command: BACK_COMMAND,
            tooltip: 'Back',
            priority: -100,
            isVisible: widget => this.phone && !!widget && this.isSideArea(this.shell.getAreaFor(widget)),
            onDidChange,
        });
    }

    /** Opens a side view over the whole screen. */
    protected async showSideView(id: string): Promise<void> {
        const widget = await this.shell.revealWidget(id);
        if (!widget) {
            return;
        }
        const area = this.shell.getAreaFor(widget);
        if (area === 'left' || area === 'right') {
            this.shell.resize(this.shell.node.clientWidth, area);
        }
    }

    protected async closeSideViews(): Promise<void> {
        await Promise.all([this.shell.collapsePanel('left'), this.shell.collapsePanel('right')]);
        const main = this.shell.getCurrentWidget('main');
        if (main) {
            this.shell.activateWidget(main.id);
        }
    }

    /**
     * A file opened from a full-screen side view replaces it, as on a phone;
     * and the chat, which a mode may place on a side, is a main-area tab.
     */
    protected onWidgetPlaced(widget: Widget): void {
        if (!this.phone) {
            return;
        }
        const area = this.shell.getAreaFor(widget);
        if (widget.id === CHAT_WIDGET && this.isSideArea(area)) {
            void this.moveChatToMain();
        } else if (area === 'main' && widget.id !== CHAT_WIDGET) {
            void this.shell.collapsePanel('left');
            void this.shell.collapsePanel('right');
        }
    }

    protected async moveChatToMain(): Promise<void> {
        const chat = this.sideChat();
        if (!chat || this.movingChat) {
            return;
        }
        this.movingChat = true;
        try {
            // Behind the document that is in front, if any: the chat is one tap away.
            const front = this.shell.getCurrentWidget('main');
            await this.shell.addWidget(chat, { area: 'main', mode: 'tab-before' });
            if (front && front !== chat) {
                await this.shell.revealWidget(front.id);
            }
        } finally {
            this.movingChat = false;
        }
    }

    /** The chat, when a mode has placed it on a side (Specification does, and a restored layout may). */
    protected sideChat(): Widget | undefined {
        return [...this.shell.getWidgets('left'), ...this.shell.getWidgets('right')].find(widget => widget.id === CHAT_WIDGET);
    }

    /**
     * An open side view fills the screen: the main area leaves the layout
     * while it is open, so the view is not squeezed beside a strip of editor.
     */
    protected fitSides(): void {
        if (this.phone && this.sideChat()) {
            // A restored layout places views without the shell's add event.
            setTimeout(() => void this.moveChatToMain());
        }
        const middle = this.shell.mainPanel.parent;
        if (!middle) {
            return;
        }
        const sideOpen = this.phone && [this.shell.leftPanelHandler, this.shell.rightPanelHandler]
            .some(handler => handler.tabBar.currentTitle !== null && handler.tabBar.currentTitle.owner.id !== CHAT_WIDGET);
        if (middle.isHidden !== sideOpen) {
            middle.setHidden(sideOpen);
        }
    }

    protected isSideArea(area: ApplicationShell.Area | undefined): boolean {
        return area === 'left' || area === 'right';
    }
}
