import { inject, injectable, interfaces } from '@theia/core/shared/inversify';
import { MessageService } from '@theia/core/lib/common/message-service';
import { FrontendApplicationContribution, WebSocketConnectionProvider } from '@theia/core/lib/browser';
import {
    SessionDelegationService,
    sessionDelegationServicePath,
    type SessionDelegationService as DelegationService,
} from '../common/session-delegation-protocol';
import { StudioApi } from './studio-api';
import { SessionDelegationWindow, describeRequest } from './session-delegation-window';

const ALLOW = 'Allow';

/** Opens the window's connection to the broker, so the window can be asked. */
@injectable()
export class SessionDelegationConnector implements FrontendApplicationContribution {
    @inject(SessionDelegationService)
    protected readonly service!: DelegationService;

    onStart(): void {
        this.service.enabled().catch(() => undefined);
    }
}

/** This window as a lender of its person to the session's terminal commands. */
export function bindSessionDelegation(bind: interfaces.Bind): void {
    bind(SessionDelegationWindow).toDynamicValue(ctx => {
        const messages = ctx.container.get(MessageService);
        return new SessionDelegationWindow({
            person: () => ({ token: StudioApi.token, name: StudioApi.viewer?.name }),
            ask: async request => (await messages.warn(describeRequest(request, StudioApi.viewer?.name), ALLOW, 'Deny')) === ALLOW,
            // The same-origin bridge, with the window's current token.
            fetch: (path, init) => StudioApi.fetch(path, init),
        });
    }).inSingletonScope();
    bind(SessionDelegationService).toDynamicValue(ctx =>
        ctx.container.get(WebSocketConnectionProvider).createProxy<DelegationService>(
            sessionDelegationServicePath,
            ctx.container.get(SessionDelegationWindow),
        )
    ).inSingletonScope();
    bind(SessionDelegationConnector).toSelf().inSingletonScope();
    bind(FrontendApplicationContribution).toService(SessionDelegationConnector);
}
