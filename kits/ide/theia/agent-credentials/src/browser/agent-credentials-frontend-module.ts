// Each window's agents run on that window's person (ADR-0030): Theia's Claude
// Code and Codex services, rebound to send the window's Studio token as each
// request's key (`withMemberToken`, in the studio extension).
//
// A separate extension so an IDE can be built without those two agents: the
// Glasshouse IDE leaves this package, @theia/ai-claude-code and @theia/ai-codex
// out of its app (kits/ide/theia/Dockerfile, stage `build-glasshouse`), since
// only OpenCode runs there (ADR-0094 D11). Loaded after both agents' modules,
// which bind the services it rebinds.

import { RemoteConnectionProvider, ServiceConnectionProvider } from '@theia/core/lib/browser/messaging/service-connection-provider';
import { ContainerModule } from '@theia/core/shared/inversify';
import { CLAUDE_CODE_SERVICE_PATH, ClaudeCodeClient, ClaudeCodeService } from '@theia/ai-claude-code/lib/common/claude-code-service';
import { CODEX_SERVICE_PATH, CodexClient, CodexService } from '@theia/ai-codex/lib/common/codex-service';
import { memberToken, withMemberToken } from 'studio/lib/browser/agent-credentials';

export default new ContainerModule((_bind, _unbind, _isBound, rebind) => {
    rebind(ClaudeCodeService).toDynamicValue(ctx => {
        const connection = ctx.container.get<ServiceConnectionProvider>(RemoteConnectionProvider);
        const client = ctx.container.get<ClaudeCodeClient>(ClaudeCodeClient);
        return withMemberToken(connection.createProxy<ClaudeCodeService>(CLAUDE_CODE_SERVICE_PATH, client), memberToken);
    }).inSingletonScope();
    rebind(CodexService).toDynamicValue(ctx => {
        const connection = ctx.container.get<ServiceConnectionProvider>(RemoteConnectionProvider);
        const client = ctx.container.get<CodexClient>(CodexClient);
        return withMemberToken(connection.createProxy<CodexService>(CODEX_SERVICE_PATH, client), memberToken);
    }).inSingletonScope();
});
