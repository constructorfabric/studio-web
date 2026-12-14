import { afterEach, describe, expect, it, vi } from 'vitest';
import { env, parseSignInProviders } from './env';

describe('env', () => {
  afterEach(() => {
    delete window.__STUDIO_ENV__;
    vi.unstubAllEnvs();
  });

  it('returns undefined when neither runtime nor build-time value exists', () => {
    expect(env.oidcIssuer).toBeUndefined();
    expect(env.oidcClientId).toBeUndefined();
    expect(env.discordUrl).toBeUndefined();
  });

  it('falls back to VITE_* build-time variables', () => {
    vi.stubEnv('VITE_OIDC_ISSUER', 'https://idp.example/realms/x');
    vi.stubEnv('VITE_OIDC_CLIENT_ID', 'client-from-vite');

    expect(env.oidcIssuer).toBe('https://idp.example/realms/x');
    expect(env.oidcClientId).toBe('client-from-vite');
  });

  it('prefers window.__STUDIO_ENV__ over build-time variables', () => {
    vi.stubEnv('VITE_OIDC_ISSUER', 'https://build-time.example');
    window.__STUDIO_ENV__ = { OIDC_ISSUER: 'https://runtime.example' };

    expect(env.oidcIssuer).toBe('https://runtime.example');
  });

  it('treats an empty runtime value as absent (container omits empty vars)', () => {
    vi.stubEnv('VITE_OIDC_CLIENT_ID', 'fallback-client');
    window.__STUDIO_ENV__ = { OIDC_CLIENT_ID: '' };

    expect(env.oidcClientId).toBe('fallback-client');
  });
  it('offers GitHub unless said off with false or 0', () => {
    expect(env.githubSignIn).toBe(true);
    for (const on of ['true', '', 'yes']) {
      window.__STUDIO_ENV__ = { GITHUB_SIGN_IN: on };
      expect(env.githubSignIn).toBe(true);
    }
    for (const off of ['false', ' FALSE ', '0']) {
      window.__STUDIO_ENV__ = { GITHUB_SIGN_IN: off };
      expect(env.githubSignIn).toBe(false);
    }
  });

  it('offers e-mail and password unless said off with false or 0', () => {
    expect(env.passwordSignIn).toBe(true);
    for (const on of ['true', '', 'yes']) {
      window.__STUDIO_ENV__ = { PASSWORD_SIGN_IN: on };
      expect(env.passwordSignIn).toBe(true);
    }
    for (const off of ['false', ' FALSE ', '0']) {
      window.__STUDIO_ENV__ = { PASSWORD_SIGN_IN: off };
      expect(env.passwordSignIn).toBe(false);
    }
  });

  it('offers no social broker unless said', () => {
    expect(env.signInProviders.size).toBe(0);
    vi.stubEnv('VITE_SIGN_IN_PROVIDERS', 'google');
    expect([...env.signInProviders.keys()]).toEqual(['google']);
  });
});

describe('parseSignInProviders', () => {
  it('reads a provider as its own alias', () => {
    expect(parseSignInProviders(' Google , microsoft,')).toEqual(
      new Map([
        ['google', { alias: 'google', soon: false }],
        ['microsoft', { alias: 'microsoft', soon: false }],
      ])
    );
  });

  it('reads provider=alias, with or without :soon', () => {
    expect(parseSignInProviders('microsoft=entra,apple:soon,google = Corp-Google : SOON')).toEqual(
      new Map([
        ['microsoft', { alias: 'entra', soon: false }],
        ['apple', { alias: 'apple', soon: true }],
        ['google', { alias: 'Corp-Google', soon: true }],
      ])
    );
    expect(parseSignInProviders('microsoft=entra:soon').get('microsoft')).toEqual({
      alias: 'entra',
      soon: true,
    });
  });

  it('skips empty entries and reads nothing from nothing', () => {
    expect(parseSignInProviders(undefined).size).toBe(0);
    expect(parseSignInProviders(' , =entra, :soon').size).toBe(0);
  });
});
