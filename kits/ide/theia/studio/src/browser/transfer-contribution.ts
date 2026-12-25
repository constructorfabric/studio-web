// Reviewed downloads out of the session (#1305), from the IDE.
//
// Where the installation reviews transfers, the IDE's own download is refused
// by the backend (and hidden here by the Glasshouse boundary). These two
// commands take its place:
//
// - "Ask to Download (Reviewed)" on a file in the Explorer files a request
//   (`POST /studio-theia/v1/transfers/downloads`): Studio reads and checks the
//   file and an organization's reviewer approves or declines it;
// - "Fetch Approved Downloads" fetches each of the person's approved
//   downloads once, from the backend (never from the session), and hands it
//   to the browser to save.
//
// Both go through the session's `/studio-api` with the portal's token, as
// every Studio view in the IDE does. The checks are the backend's; nothing
// here decides anything.

import { inject, injectable } from '@theia/core/shared/inversify';
import { Command, CommandContribution, CommandRegistry, MenuContribution, MenuModelRegistry, MessageService, SelectionService } from '@theia/core';
import { UriSelection } from '@theia/core/lib/common/selection';
import URI from '@theia/core/lib/common/uri';
import { StudioApi, StudioApiError } from './studio-api';

export const REQUEST_DOWNLOAD_COMMAND: Command = {
    id: 'studio.transfers.requestDownload',
    label: 'Ask to Download (Reviewed)',
    category: 'Studio',
};

export const FETCH_DOWNLOADS_COMMAND: Command = {
    id: 'studio.transfers.fetchApproved',
    label: 'Fetch Approved Downloads',
    category: 'Studio',
};

/** The Explorer's context menu (`@theia/navigator`'s `NavigatorContextMenu.NAVIGATION`). */
const EXPLORER_CONTEXT_MENU = ['navigator-context-menu', 'navigation'];

const DOWNLOADS = '/studio-theia/v1/transfers/downloads';

interface DownloadItem {
    /** Set for a build's output: fetched from the build's outputs. */
    readonly output_id?: string | null;
    readonly id: string;
    readonly path: string;
    readonly state: string;
}

/** What a refusal's code means, for the message. */
const REFUSALS: Record<string, string> = {
    TRANSFER_DIRECTORY_REFUSED: 'a folder leaves the session only as an archive, and archives do not leave it: ask for its files one by one',
    TRANSFER_ARCHIVE_REFUSED: 'archives do not leave the session',
    TRANSFER_TOO_LARGE: 'the file is larger than a download may be',
    TRANSFER_LIMIT_REACHED: 'you reached today\'s downloads',
    TRANSFER_REPEATED: 'you already have, or already asked for, this file',
    TRANSFER_REQUEST_DENIED: 'your role does not let you ask for downloads',
    TRANSFER_FILE_NOT_FOUND: 'no such file in the workspace',
    TRANSFER_ALREADY_SERVED: 'it was served already: an approved download is served once',
    TRANSFER_EXPIRED: 'the approval is more than a day old: ask again',
    TRANSFER_CONTENT_CHANGED: 'the file changed since it was approved: ask again',
};

/** What to say about a refused call: the code's meaning, or the error. */
export function refusalText(error: unknown): string {
    const reason = error instanceof StudioApiError ? error.reason : undefined;
    if (reason && REFUSALS[reason]) {
        return REFUSALS[reason];
    }
    const message = error instanceof Error ? error.message : String(error);
    return reason ? `${message} (${reason})` : message;
}

/** The file name a download is saved under. */
export function downloadName(path: string): string {
    return path.split('/').filter(Boolean).pop() || 'download';
}

@injectable()
export class TransferContribution implements CommandContribution, MenuContribution {

    @inject(SelectionService) protected readonly selection!: SelectionService;
    @inject(MessageService) protected readonly messages!: MessageService;

    registerCommands(commands: CommandRegistry): void {
        commands.registerCommand(REQUEST_DOWNLOAD_COMMAND, {
            execute: (arg?: unknown) => this.request(arg),
            isVisible: () => !!StudioApi.scope,
        });
        commands.registerCommand(FETCH_DOWNLOADS_COMMAND, {
            execute: () => this.fetchApproved(),
            isVisible: () => !!StudioApi.scope,
        });
    }

    registerMenus(menus: MenuModelRegistry): void {
        menus.registerMenuAction(EXPLORER_CONTEXT_MENU, {
            commandId: REQUEST_DOWNLOAD_COMMAND.id,
            order: 'z_studio_transfer',
        });
    }

    protected uriOf(arg: unknown): URI | undefined {
        if (arg instanceof URI) {
            return arg;
        }
        return UriSelection.getUri(this.selection.selection);
    }

    protected async request(arg: unknown): Promise<void> {
        const uri = this.uriOf(arg);
        if (!uri || !StudioApi.scope) {
            void this.messages.warn('Select a file in the Explorer to ask for its download.');
            return;
        }
        try {
            const res = await StudioApi.fetch(DOWNLOADS, {
                method: 'POST',
                body: JSON.stringify({ project_id: StudioApi.scope, path: uri.path.fsPath() }),
            });
            if (!res.ok) {
                throw await StudioApiError.from(res);
            }
            void this.messages.info(
                `Asked to download ${downloadName(uri.path.toString())}. A reviewer of your organization decides; ` +
                `once approved, run "${FETCH_DOWNLOADS_COMMAND.label}" within a day.`);
        } catch (error) {
            void this.messages.error(`The download was not asked for: ${refusalText(error)}`);
        }
    }

    protected async fetchApproved(): Promise<void> {
        try {
            const res = await StudioApi.fetch(`${DOWNLOADS}?state=approved`);
            if (!res.ok) {
                throw await StudioApiError.from(res);
            }
            const body = await res.json() as { items?: DownloadItem[] };
            // A build's output is downloaded from the build's outputs, not here.
            const items = (body.items ?? []).filter(item => !item.output_id);
            if (!items.length) {
                void this.messages.info('No approved download is waiting for you.');
                return;
            }
            for (const item of items) {
                const content = await StudioApi.fetch(`${DOWNLOADS}/${encodeURIComponent(item.id)}/content`);
                if (!content.ok) {
                    const refused = await StudioApiError.from(content);
                    void this.messages.error(`${downloadName(item.path)} was not served: ${refusalText(refused)}`);
                    continue;
                }
                this.save(await content.blob(), downloadName(item.path));
            }
        } catch (error) {
            void this.messages.error(`Could not fetch the approved downloads: ${refusalText(error)}`);
        }
    }

    protected save(blob: Blob, name: string): void {
        const url = URL.createObjectURL(blob);
        const link = document.createElement('a');
        link.href = url;
        link.download = name;
        // The Glasshouse boundary cancels clicks on `a[download]` in the
        // workbench; this one is the approved download itself, so it is
        // marked for the boundary to let through.
        link.dataset.studioApprovedDownload = 'true';
        document.body.appendChild(link);
        link.click();
        link.remove();
        setTimeout(() => URL.revokeObjectURL(url), 60_000);
    }
}
