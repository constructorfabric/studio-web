/** @jest-environment node */

import 'reflect-metadata';
import * as http from 'http';
import { OpenCodeConnection, OpenCodeRelay } from './open-code-relay';

it('streams completions under the current viewer token and disables disconnected credentials', async () => {
    const received: Array<{ url?: string; bearer?: string }> = [];
    const gateway = http.createServer((req, res) => {
        received.push({ url: req.url, bearer: req.headers.authorization });
        req.resume();
        res.writeHead(200, { 'Content-Type': 'text/event-stream' });
        res.end('data: hello\n\ndata: [DONE]\n\n');
    });
    await new Promise<void>(resolve => gateway.listen(0, '127.0.0.1', resolve));
    const address = gateway.address() as { port: number };
    const relay = new OpenCodeRelay({
        STUDIO_LLM_AUTH: 'bearer',
        OPENAI_BASE_URL: `http://127.0.0.1:${address.port}/studio-llm/v1/workspaces/work/providers/openai`,
        STUDIO_OPENCODE_PROVIDER: 'token-factory',
        STUDIO_OPENCODE_MODEL: 'test-model',
    });
    await relay.initialize();
    try {
        const first = new OpenCodeConnection(relay);
        const second = new OpenCodeConnection(relay);
        const connect = (connection: OpenCodeConnection) => {
            const env: NodeJS.ProcessEnv = {};
            connection.process(env);
            const config = JSON.parse(env.OPENCODE_CONFIG_CONTENT!);
            expect(config.model).toBe('studio/test-model');
            expect(config.providers.studio.settings.apiKey).toBe('{env:STUDIO_OPENCODE_RELAY_KEY}');
            return (route = '/chat/completions') => fetch(config.providers.studio.settings.baseURL + route, {
                method: 'POST',
                headers: { Authorization: `Bearer ${env.STUDIO_OPENCODE_RELAY_KEY}`, 'Content-Type': 'application/json' },
                body: '{"stream":true}',
            });
        };
        const firstRequest = connect(first);
        const secondRequest = connect(second);
        expect((await firstRequest()).status).toBe(401);
        first.setToken('member-one');
        second.setToken('member-two');
        expect((await firstRequest('/unrelated')).status).toBe(404);
        expect(await (await firstRequest()).text()).toBe('data: hello\n\ndata: [DONE]\n\n');
        first.setToken('renewed-member-one');
        await (await secondRequest()).text();
        await (await firstRequest()).text();
        second.dispose();
        expect((await secondRequest()).status).toBe(401);
        expect(received).toEqual(['member-one', 'member-two', 'renewed-member-one'].map(token => ({
            url: '/studio-llm/v1/workspaces/work/providers/token-factory/chat/completions',
            bearer: `Bearer ${token}`,
        })));
    } finally {
        relay.onStop();
        gateway.close();
    }
});
