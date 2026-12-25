/** Where a window asks for the environment its terminals take for the Git token broker (#1330). */
export const gitTokenTerminalPath = '/services/studio-git-token-terminal';

export interface GitTokenTerminal {
    /** `STUDIO_GIT_TOKEN_URL` and `STUDIO_GIT_TOKEN_KEY` of this window, or nothing when the broker is off. */
    terminalEnv(): Promise<Record<string, string>>;
}
