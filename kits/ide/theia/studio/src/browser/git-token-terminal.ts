import { interfaces } from '@theia/core/shared/inversify';
import { WebSocketConnectionProvider } from '@theia/core/lib/browser';
import {
    IShellTerminalServer, IShellTerminalServerOptions, ShellTerminalServerProxy, shellTerminalPath,
} from '@theia/terminal/lib/common/shell-terminal-protocol';
import { TerminalWatcher } from '@theia/terminal/lib/common/terminal-watcher';
import { GitTokenTerminal, gitTokenTerminalPath } from '../common/git-token-terminal';

/**
 * A terminal of a shared session pushes as its window's person (#1330).
 *
 * Theia's shell terminal server is one for every window of the session, so
 * it cannot tell whose terminal it opens. The window can: each terminal it
 * asks for carries its own handle for the Git token broker in its
 * environment, the same one the window's plugin host has, and the session's
 * credential helper trades it for the window's person's own token.
 */
export function withGitTokenEnv<T extends Pick<IShellTerminalServer, 'create'>>(server: T, tokens: GitTokenTerminal): T {
    return new Proxy(server, {
        get(target, property, receiver) {
            if (property !== 'create') {
                return Reflect.get(target, property, receiver);
            }
            return async (options: IShellTerminalServerOptions) => {
                let env: Record<string, string> = {};
                try {
                    env = await tokens.terminalEnv();
                } catch {
                    // Without it, the terminal keeps the token the session was launched with.
                }
                return target.create({ ...options, env: { ...env, ...(options.env ?? {}) } });
            };
        },
    });
}

export function rebindShellTerminalServer(rebind: interfaces.Rebind): void {
    rebind(ShellTerminalServerProxy).toDynamicValue(ctx => {
        const connection = ctx.container.get(WebSocketConnectionProvider);
        const watcher = ctx.container.get(TerminalWatcher);
        return withGitTokenEnv(
            connection.createProxy<IShellTerminalServer>(shellTerminalPath, watcher.getTerminalClient()),
            connection.createProxy<GitTokenTerminal>(gitTokenTerminalPath),
        );
    }).inSingletonScope();
}
