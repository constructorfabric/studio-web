import { injectable } from '@theia/core/shared/inversify';
import { BackendApplicationContribution } from '@theia/core/lib/node';
import { DELEGATE_ENV, type SessionDelegationClient, type SessionDelegationService } from '../common/session-delegation-protocol';
import { SessionDelegationBroker, delegationProject } from './session-delegation-broker';

/**
 * Starts the session delegation broker in a hosted session and puts its
 * address in this process's environment, before any window -- so every
 * terminal, task and agent the IDE starts inherits `STUDIO_SESSION_DELEGATE`
 * (the same reason the desktop's token broker starts here).
 */
@injectable()
export class SessionDelegationContribution implements BackendApplicationContribution {
    protected broker: SessionDelegationBroker | undefined;
    protected closeBroker: (() => Promise<void>) | undefined;

    async onStart(): Promise<void> {
        const projectId = delegationProject();
        if (!projectId || this.broker) {
            return;
        }
        try {
            const broker = new SessionDelegationBroker({ projectId });
            const listening = await broker.listen();
            this.broker = broker;
            this.closeBroker = listening.close;
            process.env[DELEGATE_ENV] = listening.address;
        } catch (error) {
            console.error(`[studio] the session delegation broker could not start: ${error}`);
        }
    }

    onStop(): void {
        this.closeBroker?.().catch(() => undefined);
    }

    /** One window's connection: it may lend its person until it closes. */
    connect(window: SessionDelegationClient & { onDidCloseConnection?(cb: () => void): unknown }): SessionDelegationService {
        const broker = this.broker;
        if (broker) {
            broker.addWindow(window);
            window.onDidCloseConnection?.(() => broker.removeWindow(window));
        }
        return { enabled: async () => broker !== undefined };
    }
}
