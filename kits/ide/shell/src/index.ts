/**
 * The ide kit's part in the shell: its shell module, which the shell runs
 * once at start (`studio-frontend/src-app/app/ports/shellPorts.ts`), filling
 * the shell's ports (`@constructor-studio/shell-sdk/ports`):
 *
 * - `editor.connect`: the editor's frame channel (ADR-0080 §4). An IDE that
 *   hears its frame (`frame_channel`, Theia) is talked to over `postMessage`,
 *   in whichever protocol version it answers; one that does not (VS Code) is
 *   reached through the backend's control channel.
 * - `editor.url`: the address the editor's frame loads, with the IDE's layout
 *   for the shell's edition (`ideLayout.ts`).
 * - `desktop.openFile`: a command for a desktop the member holds open, sent
 *   through studio-theia and out on studio-events (ADR-0027 §5–6). The
 *   desktops themselves are studio-session's, the core's
 *   (`app/api/DesktopApiService.ts`).
 */

import { apiRegistry } from '@gears-frontx/react';
import { editorCan, type KitShell } from '@constructor-studio/shell-sdk/ports';
import { controlChannel } from './controlChannel';
import { frameChannel } from './frameBridge';
import { IdeControlApiService } from './ideControlApi';
import { ideUrlFor } from './ideLayout';

export { IdeControlApiService } from './ideControlApi';
/** The frame channel the shell's own tests drive the editor's session over. */
export { frameChannel } from './frameBridge';

const ide: KitShell = ({ fill }) => {
  apiRegistry.register(IdeControlApiService);
  fill('ide', 'editor.connect', (connection) =>
    editorCan(connection.runtime, 'frame_channel') ? frameChannel(connection) : controlChannel(connection)
  );
  fill('ide', 'editor.url', ideUrlFor);
  fill('ide', 'desktop.openFile', async (desktopSessionId, relativePath) => {
    await apiRegistry
      .getService(IdeControlApiService)
      .command(desktopSessionId)
      .fetch({ command: 'open_in_editor', params: { relativePath } });
  });
};

export default ide;
