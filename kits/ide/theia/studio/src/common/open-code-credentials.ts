export const openCodeCredentialsPath = '/services/studio-opencode-credentials';

export interface OpenCodeCredentials {
    setToken(token: string): Promise<void>;
}
