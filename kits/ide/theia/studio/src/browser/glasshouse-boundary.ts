import { inject, injectable } from '@theia/core/shared/inversify';
import { CommonCommands } from '@theia/core/lib/browser/common-commands';
import { FrontendApplicationContribution } from '@theia/core/lib/browser/frontend-application-contribution';
import { RemoteConnectionProvider, ServiceConnectionProvider } from '@theia/core/lib/browser/messaging/service-connection-provider';
import { StatusBar, StatusBarAlignment } from '@theia/core/lib/browser/status-bar';
import { CommandRegistry } from '@theia/core/lib/common/command';
import { MessageService } from '@theia/core/lib/common/message-service';
import { PreferenceSchema } from '@theia/core/lib/common/preferences/preference-schema';
import { PreferenceService } from '@theia/core/lib/common/preferences/preference-service';
import { EditorManager } from '@theia/editor/lib/browser/editor-manager';
import { MonacoEditor } from '@theia/monaco/lib/browser/monaco-editor';
import { DiffUris } from '@theia/core/lib/browser/diff-uris';
import { OpenHandler } from '@theia/core/lib/browser/opener-service';
import URI from '@theia/core/lib/common/uri';
import { FileNavigatorFilter } from '@theia/navigator/lib/browser/navigator-filter';
import { glasshouseShowsFile, glasshouseTextFiles, glasshouseTextOnly, setGlasshouseTextFiles } from './glasshouse-flags';
import { BoundaryModelFilter, BoundaryPolicy, BoundaryPolicyReading, GLASSHOUSE_BOUNDARY_PREFERENCE, GLASSHOUSE_MODEL_FILTER_PREFERENCE,
    GLASSHOUSE_TEXT_ONLY_PREFERENCE, GlasshouseBoundary, describeTextFiles, effectiveBoundaryPolicy, glasshouseBoundaryPath } from '../common/glasshouse-boundary';
import { isGlasshouseLaunch } from '../common/studio-modes';

export const GLASSHOUSE_BOUNDARY_PREFERENCE_SCHEMA: PreferenceSchema = {
    properties: {
        [GLASSHOUSE_BOUNDARY_PREFERENCE]: {
            type: 'boolean',
            default: true,
            description:
                'Glasshouse boundary, where this installation provides one. Text copied in the IDE can be pasted only ' +
                'inside the IDE; downloads are off, and the terminal unless the installation keeps it; the OpenCode agent ' +
                'loses web access, session sharing and the shell, except for the commands the installation allows. ' +
                'The installation decides the default and can lock it on. Agent rules apply after a reload.',
        },
        [GLASSHOUSE_MODEL_FILTER_PREFERENCE]: {
            type: 'string',
            enum: ['log', 'replace', 'off'],
            enumDescriptions: [
                'Send requests unchanged, and record in the audit what would have been replaced.',
                'Replace the workspace\'s code and any secrets with placeholders before a request goes to the model.',
                'Do not look at requests.',
            ],
            default: 'log',
            description:
                'Glasshouse boundary: what the model relay does with text on its way to the model. With "replace" the ' +
                'model sees "[vendor code: file#lines]" in place of the code, so the agent cannot work on it; use "log" ' +
                'for models inside the boundary. Applies at once, to the Studio model connection only.',
        },
        [GLASSHOUSE_TEXT_ONLY_PREFERENCE]: {
            type: 'boolean',
            default: false,
            description:
                'Glasshouse boundary: show and open only the file kinds the installation lists (Glasshouse: .txt, .md ' +
                'and .csv). Every other file is hidden in the ' +
                'Explorer and does not open, also when the agent names it; the agent still reads and edits them. ' +
                'Has an effect only while the boundary is on.',
        },
    },
};

const STATUS = 'studio.glasshouse.boundary-status';
const BLOCKED_COMMANDS = ['file.download', 'file.copyDownloadLink'];

/** A file "text files only" keeps out of sight; never a folder, and only files on disk. */
function hiddenFile(uri: URI): boolean {
    const parts = DiffUris.isDiffUri(uri) ? DiffUris.decode(uri) : [uri];
    return parts.some(part => part.scheme === 'file' && !glasshouseShowsFile(part.path.base));
}

/** Outranks every editor for a hidden file, and opens nothing. */
@injectable()
export class GlasshouseOpenGuard implements OpenHandler {
    readonly id = 'studio.glasshouse.open-guard';
    @inject(MessageService) protected readonly messages!: MessageService;

    canHandle(uri: URI): number {
        return glasshouseTextOnly() && hiddenFile(uri) ? 1_000_000 : 0;
    }

    async open(uri: URI): Promise<undefined> {
        void this.messages.warn(`Glasshouse boundary: ${uri.path.base} is not shown. Only ${describeTextFiles(glasshouseTextFiles())} files open; ` +
            'ask the agent about the code.', { timeout: 6000 });
        return undefined;
    }
}

function closest(target: EventTarget | null, selector: string): Element | null {
    const node = target as (Node & Partial<Element>) | null;
    const element = typeof node?.closest === 'function' ? node as Element : node?.parentElement;
    return element?.closest(selector) ?? null;
}

@injectable()
export class GlasshouseBoundaryContribution implements FrontendApplicationContribution {
    @inject(PreferenceService) protected readonly preferences!: PreferenceService;
    @inject(RemoteConnectionProvider) protected readonly remote!: ServiceConnectionProvider;
    @inject(StatusBar) protected readonly statusBar!: StatusBar;
    @inject(MessageService) protected readonly messages!: MessageService;
    @inject(CommandRegistry) protected readonly commands!: CommandRegistry;
    @inject(EditorManager) protected readonly editors!: EditorManager;
    @inject(FileNavigatorFilter) protected readonly explorerFilter!: FileNavigatorFilter & { refreshFilter?(): void };

    protected enabled = false;
    /**
     * What this window applies (#1146): the session's policy, or the built-in
     * fallback for a launch without one in the Glasshouse layout. `undefined`:
     * no boundary in this IDE, whatever the setting says.
     */
    protected policy: BoundaryPolicy | undefined;
    /** The real text of the last copy. The system clipboard only ever gets `marker`. */
    protected held = '';
    protected readonly marker =
        `[Glasshouse: text copied in the IDE can be pasted only inside the IDE · ${Math.random().toString(36).slice(2, 10)}]`;
    protected readonly guarded = new WeakSet<Document>();
    protected scan: number | undefined;
    protected service: GlasshouseBoundary | undefined;
    protected reloadOffered = false;

    onStart(): void {
        const style = document.createElement('style');
        style.textContent = 'body[data-glasshouse-terminal="off"] #theia-statusBar .studio-status-terminal { display: none; }';
        document.head.appendChild(style);
        for (const id of BLOCKED_COMMANDS) {
            for (const handler of this.commands.getAllHandlers(id)) {
                const { isEnabled, isVisible } = handler;
                handler.isEnabled = (...args) => !this.enabled && (isEnabled?.apply(handler, args) ?? true);
                handler.isVisible = (...args) => !this.enabled && (isVisible?.apply(handler, args) ?? true);
            }
        }
        this.service ??= this.remote.createProxy<GlasshouseBoundary>(glasshouseBoundaryPath);
        const reading = this.service.policy().catch((error): BoundaryPolicyReading => {
            console.warn('[studio] Could not read the session\'s boundary policy', error);
            return { kind: 'absent' };
        });
        void Promise.all([reading, this.preferences.ready]).then(([launched]) => {
            this.policy = effectiveBoundaryPolicy(launched, isGlasshouseLaunch(window.location.search));
            setGlasshouseTextFiles(this.policy?.textFiles ?? []);
            this.apply(this.wanted());
            this.preferences.onPreferenceChanged(change => {
                if (change.preferenceName.startsWith('glasshouse.boundary.')) {
                    this.apply(this.wanted());
                }
            });
        });
    }

    /** The policy decides whether there is a boundary, its default and its lock; the member's setting the rest. */
    protected wanted(): boolean {
        const policy = this.policy;
        if (!policy) {
            return false;
        }
        if (policy.locked) {
            return true;
        }
        const chosen = this.preferences.inspect<boolean>(GLASSHOUSE_BOUNDARY_PREFERENCE);
        return chosen?.workspaceFolderValue ?? chosen?.workspaceValue ?? chosen?.globalValue ?? policy.enabled;
    }

    protected apply(enabled: boolean): void {
        this.enabled = enabled === true;
        const terminal = this.policy?.terminal === true;
        if (this.enabled && !terminal) {
            document.body.dataset.glasshouseTerminal = 'off';
        } else {
            delete document.body.dataset.glasshouseTerminal;
        }
        if (this.enabled) {
            document.body.dataset.glasshouseBoundary = 'on';
            this.guardFrames(window);
            this.scan ??= window.setInterval(() => this.guardFrames(window), 1000);
            void this.statusBar.setElement(STATUS, {
                text: '$(shield) Boundary on',
                alignment: StatusBarAlignment.RIGHT,
                priority: 40,
                name: 'Glasshouse boundary',
                className: 'studio-status-boundary',
                tooltip: `Glasshouse boundary is on: no copy out of the IDE, no download${terminal ? '' : ', no terminal'}; ` +
                    'the agent has no web access and a limited shell. ' +
                    (this.policy?.locked ? 'This installation keeps it on.' : 'Click to open the setting.'),
                command: CommonCommands.OPEN_PREFERENCES.id,
                arguments: [GLASSHOUSE_BOUNDARY_PREFERENCE],
            });
        } else {
            delete document.body.dataset.glasshouseBoundary;
            void this.statusBar.removeElement(STATUS);
        }
        this.applyTextOnly(this.enabled && this.preferences.get<boolean>(GLASSHOUSE_TEXT_ONLY_PREFERENCE, false));
        this.service ??= this.remote.createProxy<GlasshouseBoundary>(glasshouseBoundaryPath);
        void this.service.setEnabled(this.enabled,
            this.preferences.get<BoundaryModelFilter>(GLASSHOUSE_MODEL_FILTER_PREFERENCE, 'log')).then(({ applied }) => {
            // Without a boundary in this IDE there is nothing to offer: the agent follows at its next start.
            if (this.policy && applied !== this.enabled && !this.reloadOffered) {
                this.reloadOffered = true;
                void this.messages.info(
                    `Glasshouse boundary is ${this.enabled ? 'on' : 'off'} for the IDE. Reload to apply it to the agent.`,
                    'Reload',
                ).then(answer => {
                    this.reloadOffered = false;
                    if (answer === 'Reload') {
                        window.location.reload();
                    }
                });
            }
        }).catch(error => console.warn('[studio] Could not store the Glasshouse boundary', error));
    }

    protected applyTextOnly(on: boolean): void {
        if (on === glasshouseTextOnly()) {
            return;
        }
        if (on) {
            document.body.dataset.glasshouseTextOnly = 'on';
            // What is already open would otherwise stay readable.
            for (const widget of this.editors.all) {
                if (hiddenFile(widget.editor.uri)) {
                    widget.close();
                }
            }
        } else {
            delete document.body.dataset.glasshouseTextOnly;
        }
        this.explorerFilter.refreshFilter?.();
    }

    /** Webviews such as the chat are same-origin frames; each new document needs its own listeners. */
    protected guardFrames(win: Window): void {
        let doc: Document;
        try {
            doc = win.document;
        } catch {
            return; // another origin: out of reach from here
        }
        if (!this.guarded.has(doc)) {
            this.guarded.add(doc);
            this.guard(win, doc);
        }
        for (const frame of Array.from(doc.querySelectorAll('iframe'))) {
            if (frame.contentWindow) {
                this.guardFrames(frame.contentWindow);
            }
        }
    }

    protected guard(win: Window, doc: Document): void {
        // Bubble phase: the editor has already put its selection on the event.
        const onCopy = (event: ClipboardEvent): void => {
            const data = event.clipboardData;
            if (!this.enabled || !data) {
                return;
            }
            const text = data.getData('text/plain') || this.selection(win, doc);
            if (!text) {
                return;
            }
            this.held = text;
            if (event.type === 'cut' && !event.defaultPrevented) {
                doc.execCommand('delete');
            }
            data.clearData();
            data.setData('text/plain', this.marker);
            event.preventDefault();
        };
        win.addEventListener('copy', onCopy);
        win.addEventListener('cut', onCopy);
        // Capture phase: replace our own marker before any editor reads it.
        win.addEventListener('paste', event => {
            if (this.enabled && event.clipboardData?.getData('text/plain') === this.marker) {
                event.preventDefault();
                event.stopImmediatePropagation();
                this.insert(doc);
            }
        }, true);
        win.addEventListener('dragstart', event => {
            const data = event.dataTransfer;
            if (!this.enabled || !data) {
                return;
            }
            data.clearData('DownloadURL');
            data.clearData('text/uri-list');
            if (win !== window || closest(event.target, '.monaco-editor')) {
                data.clearData('text/html');
                if (data.getData('text/plain')) {
                    data.setData('text/plain', this.marker);
                }
            }
        });
        win.addEventListener('click', event => {
            // An approved download (#1305) comes from the backend, not from
            // the session (transfer-contribution.ts): it is let through.
            if (this.enabled && closest(event.target, 'a[download]:not([data-studio-approved-download])')) {
                event.preventDefault();
                event.stopImmediatePropagation();
                void this.messages.warn('Glasshouse boundary: downloads are off.');
            }
        }, true);

        const clipboard = win.navigator.clipboard;
        if (clipboard) {
            const writeText = clipboard.writeText.bind(clipboard);
            const readText = clipboard.readText.bind(clipboard);
            const write = clipboard.write.bind(clipboard);
            clipboard.writeText = text => {
                if (!this.enabled) {
                    return writeText(text);
                }
                this.held = text;
                return writeText(this.marker);
            };
            clipboard.write = async items => {
                if (!this.enabled) {
                    return write(items);
                }
                const plain = items.find(item => item.types.includes('text/plain'));
                this.held = plain ? await (await plain.getType('text/plain')).text() : '';
                return writeText(this.marker);
            };
            clipboard.readText = async () => {
                const text = await readText();
                return this.enabled && text === this.marker ? this.held : text;
            };
        }
    }

    protected selection(win: Window, doc: Document): string {
        // Frames have their own element classes, so `instanceof` would miss them.
        const active = doc.activeElement as Partial<HTMLTextAreaElement> | null;
        if (typeof active?.value === 'string' && typeof active.selectionStart === 'number') {
            return active.value.substring(active.selectionStart, active.selectionEnd ?? active.selectionStart);
        }
        return win.getSelection()?.toString() ?? '';
    }

    protected insert(doc: Document): void {
        if (doc === document) {
            for (const widget of this.editors.all) {
                const control = MonacoEditor.get(widget)?.getControl();
                if (control?.hasTextFocus()) {
                    control.trigger('glasshouse', 'paste', { text: this.held });
                    return;
                }
            }
        }
        doc.execCommand('insertText', false, this.held);
    }

    onStop(): void {
        if (this.scan !== undefined) {
            window.clearInterval(this.scan);
        }
    }
}
