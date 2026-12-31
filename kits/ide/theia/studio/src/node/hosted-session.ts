// Whether this IDE runs in a hosted session (the portal's), or on a person's own machine.
//
// A session's entrypoint hands the session token to the gate alone, which checks it on every request, and says
// that the session is hosted with STUDIO_HOSTED_SESSION=1 instead: nothing the IDE starts (terminals, the plugin
// host, the agent's server and its commands) inherits the token. An entrypoint from before that still passes the
// token itself, so its presence counts too. The desktop sets neither.

export const HOSTED_SESSION_ENV = 'STUDIO_HOSTED_SESSION';

export function hostedSession(env: NodeJS.ProcessEnv = process.env): boolean {
    return env[HOSTED_SESSION_ENV]?.trim() === '1' || !!env.STUDIO_SESSION_TOKEN?.trim();
}
