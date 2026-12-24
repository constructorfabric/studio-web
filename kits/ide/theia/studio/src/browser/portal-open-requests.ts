import { injectable } from '@theia/core/shared/inversify';

/**
 * Whether the portal has asked this IDE to put something in front of the
 * person (a spec, a file, a document, a product). The portal bridge notes each
 * request the moment it arrives, before the layout is ready to show it; a
 * contribution that would otherwise arrange the startup layout by itself
 * (Glasshouse's full-width chat) reads it and leaves the requested view in
 * front instead of covering it.
 */
@injectable()
export class PortalOpenRequests {
    protected count = 0;

    /** One more request from the portal. */
    note(): void {
        this.count++;
    }

    /** Whether the portal has asked for anything since the IDE loaded. */
    get any(): boolean {
        return this.count > 0;
    }
}
