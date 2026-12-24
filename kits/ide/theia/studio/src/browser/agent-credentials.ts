// Each window's agents run on that window's person (ADR-0030).
//
// Several people share one IDE session and one backend. Claude Code and Codex
// take a key per request from the frontend (`request.apiKey`), and the backend
// hands it to that one run only. In a Studio session the key is the member's
// own Studio token, taken from the portal bridge: the session sets
// STUDIO_LLM_AUTH=bearer, so the backend passes it on as a bearer to Studio's
// provider proxy, which swaps it for that member's key — from their profile,
// else an AI connection they reach (their own, the workspace's, the
// organization's) — at `/studio-llm/v1/workspaces/<workspace>/providers/*`,
// where the session's ANTHROPIC_BASE_URL / OPENAI_BASE_URL point. Nobody's
// provider key is in the container,
// and nothing here is written to the preferences, which every person in the
// container shares.

//
// The binding to Theia's Claude Code and Codex services lives in its own
// extension, `studio-agent-credentials` (kits/ide/theia/agent-credentials), so
// the Glasshouse IDE, where only OpenCode runs (ADR-0094 D11), is built
// without those agents at all; this file keeps what does not name them.

import { StudioApi } from './studio-api';

interface SendsWithKey {
    send(request: { apiKey?: string }, streamId: string): Promise<void>;
}

/**
 * The agent service, with the given token as every request's `apiKey`. When
 * there is none — outside a Studio session — the request is left as it was,
 * so the person's own preference still applies.
 */
export function withMemberToken<T extends object>(service: T, token: () => string | undefined): T {
    return new Proxy(service, {
        get(target, property) {
            const value = (target as Record<PropertyKey, unknown>)[property];
            if (property === 'send' && typeof value === 'function') {
                return (request: { apiKey?: string }, streamId: string) => {
                    const member = token();
                    return (target as unknown as SendsWithKey).send(member ? { ...request, apiKey: member } : request, streamId);
                };
            }
            return typeof value === 'function' ? (value as (...a: unknown[]) => unknown).bind(target) : value;
        },
    });
}

/** The window's person's Studio token, when there is one. */
export const memberToken = (): string | undefined => StudioApi.token || undefined;
