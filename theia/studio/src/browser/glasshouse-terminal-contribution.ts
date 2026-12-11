import { inject, injectable } from '@theia/core/shared/inversify';
import { WidgetOpenerOptions } from '@theia/core/lib/browser';
import { PerspectiveService } from '@theia/core/lib/browser/perspective-service';
import { CommandRegistry } from '@theia/core/lib/common/command';
import { TerminalWidget, TerminalWidgetOptions } from '@theia/terminal/lib/browser/base/terminal-widget';
import { TerminalCommands, TerminalFrontendContribution } from '@theia/terminal/lib/browser/terminal-frontend-contribution';
import { glasshouseTerminalOff } from './glasshouse-flags';
import { GLASSHOUSE_PERSPECTIVE_ID, SPECIFICATION_PERSPECTIVE_ID, isGlasshouseLaunch } from '../common/studio-modes';

@injectable()
export class GlasshouseTerminalContribution extends TerminalFrontendContribution {
    @inject(PerspectiveService)
    protected readonly perspectives!: PerspectiveService;

    protected get terminalAllowed(): boolean {
        return !glasshouseTerminalOff() && ![GLASSHOUSE_PERSPECTIVE_ID, SPECIFICATION_PERSPECTIVE_ID].includes(this.perspectives.getActivePerspectiveId());
    }

    override async initializeLayout(): Promise<void> {
        // A launcher-selected perspective is applied after Theia builds its initial layout.
        if (this.terminalAllowed && !isGlasshouseLaunch(window.location.search)) {
            await super.initializeLayout();
        }
    }

    override registerCommands(commands: CommandRegistry): void {
        super.registerCommands(commands);
        for (const command of [
            TerminalCommands.NEW, TerminalCommands.PROFILE_NEW, TerminalCommands.PROFILE_DEFAULT,
            TerminalCommands.NEW_ACTIVE_WORKSPACE, TerminalCommands.TERMINAL_CONTEXT,
            TerminalCommands.SPLIT, TerminalCommands.TOGGLE_TERMINAL,
        ]) {
            for (const handler of commands.getAllHandlers(command.id)) {
                const { isEnabled, isVisible } = handler;
                handler.isEnabled = (...args) => this.terminalAllowed && (isEnabled?.apply(handler, args) ?? true);
                handler.isVisible = (...args) => this.terminalAllowed && (isVisible?.apply(handler, args) ?? true);
            }
        }
    }

    override async newTerminal(options: TerminalWidgetOptions): Promise<TerminalWidget> {
        if (!this.terminalAllowed) {
            throw new Error(glasshouseTerminalOff()
                ? 'Glasshouse boundary: the terminal is off.'
                : 'Switch to another layout to open a terminal.');
        }
        return super.newTerminal(options);
    }

    override async open(widget: TerminalWidget, options?: WidgetOpenerOptions): Promise<void> {
        if (this.terminalAllowed) {
            await super.open(widget, options);
        }
    }
}
