/**
 * Sign-in screen — the prototype's front door, carried over (ADR-0069).
 *
 * One centred column on a dark field: the mark, the headline, and a panel
 * with e-mail and password on the left and the federated providers on the
 * right. The password goes from here to the IdP's token endpoint
 * (`login({ type: 'password' })`); whatever that grant cannot finish continues
 * on the IdP's own page with the e-mail filled in. GitHub goes through
 * Keycloak with `kc_idp_hint`, so no Keycloak page is drawn on the way. Constructor (the IdP behind Constructor
 * Research, keycloak/CONSTRUCTOR_SSO.md) goes the same way beside it, but only
 * where the deployment says its realm brokers it (`env.constructorSignIn`):
 * a hint naming a broker the realm does not have ends on a Keycloak error page.
 * GitLab (gitlab.com or a self-hosted one, keycloak/GITLAB_SSO.md) follows the
 * same rule (`env.gitlabSignIn`), and so do the social brokers
 * (`env.signInProviders`, auth/socialProviders.tsx: Google, Microsoft, …, each
 * under the realm alias the deployment names). GitHub is offered unless the
 * deployment says the realm has no `github` broker (`env.githubSignIn`).
 * Where the realm has local (password) login off (`env.passwordSignIn`), the
 * federated providers are the whole panel: no tabs, no form, no "Forgot
 * password?". With no working provider either, the form stays rather than an
 * empty screen.
 *
 * Lives in the light DOM with its own stylesheet: the art is literal colours
 * for the dark field in both themes (see LoginScreen.css).
 *
 * The collapsed developer path accepts a static token for the backend's
 * static-auth profiles and validates it against /me first. It exists only in
 * dev builds — Vite eliminates the branch from production bundles.
 */

import React, { useState } from 'react';
import { useFrontX } from '@gears-frontx/react';
import type { AuthLoginInput } from '@gears-frontx/auth';
import { ACCOUNTS_API_BASE_URL } from '@constructor-studio/mfe-shared';
import { env } from '@/app/config/env';
import { useShellText } from '@/app/i18n/shellTranslations';
import { keycloakOidcProvider, PasswordRejectedError } from './keycloakOidcProvider';
import { SOCIAL_PROVIDERS } from './socialProviders';
import './LoginScreen.css';

const PRODUCT_MARK = '/constructor-symbol.svg';

/** Stands for the accented words while the headline's first line is split around them. */
const HEADLINE_ACCENT = '\u0000';

export interface LoginScreenProps {
  sessionExpired?: boolean;
  initialError?: string;
}

function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

const GitHubGlyph: React.FC = () => (
  <svg viewBox="0 0 24 24" width="16" height="16" fill="currentColor" aria-hidden="true">
    <path d="M12 .5A11.5 11.5 0 0 0 .5 12a11.5 11.5 0 0 0 7.9 10.9c.6.1.8-.2.8-.5v-2c-3.2.7-3.9-1.4-3.9-1.4-.5-1.3-1.3-1.7-1.3-1.7-1-.7.1-.7.1-.7 1.2.1 1.8 1.2 1.8 1.2 1 1.8 2.7 1.3 3.4 1 .1-.8.4-1.3.7-1.6-2.6-.3-5.3-1.3-5.3-5.7 0-1.3.4-2.3 1.2-3.1-.1-.3-.5-1.5.1-3.1 0 0 1-.3 3.2 1.2a11 11 0 0 1 5.8 0C19.3 4.7 20.3 5 20.3 5c.6 1.6.2 2.8.1 3.1.8.8 1.2 1.8 1.2 3.1 0 4.4-2.7 5.4-5.3 5.7.4.4.8 1.1.8 2.2v3.2c0 .3.2.6.8.5A11.5 11.5 0 0 0 23.5 12 11.5 11.5 0 0 0 12 .5z" />
  </svg>
);

/** GitLab's tanuki, in the button's text colour like the GitHub mark. */
const GitLabGlyph: React.FC = () => (
  <svg viewBox="0 0 24 24" width="16" height="16" fill="currentColor" aria-hidden="true">
    <path d="m23.6 9.6-.03-.09-3.3-8.6a.86.86 0 0 0-.34-.41.88.88 0 0 0-1 .05.88.88 0 0 0-.29.45l-2.22 6.8H7.58L5.36 1a.86.86 0 0 0-.29-.45.88.88 0 0 0-1-.05.86.86 0 0 0-.34.41L.43 9.5l-.03.09a6.1 6.1 0 0 0 2.02 7.05l.01.01.03.02 5.02 3.76 2.49 1.88 1.51 1.14a1.02 1.02 0 0 0 1.23 0l1.51-1.14 2.49-1.88 5.05-3.78.01-.01a6.1 6.1 0 0 0 2.02-7.04z" />
  </svg>
);

/** The Constructor mark: the symbol the screen's brand line shows. */
const ConstructorGlyph: React.FC = () => (
  <img src={PRODUCT_MARK} alt="" width={16} height={16} aria-hidden="true" />
);

export const LoginScreen: React.FC<LoginScreenProps> = ({ sessionExpired, initialError }) => {
  const { auth } = useFrontX();
  const t = useShellText();
  const constructorOffered = env.constructorSignIn;
  const gitlabOffered = env.gitlabSignIn;
  const githubOffered = env.githubSignIn;
  const offered = env.signInProviders;
  const passwordOffered = env.passwordSignIn;
  const [error, setError] = useState<string | undefined>(
    initialError ?? (sessionExpired ? t('login_session_expired') : undefined)
  );
  const [busy, setBusy] = useState(false);
  const [tab, setTab] = useState<'sign-in' | 'create'>('sign-in');
  const [email, setEmail] = useState('');
  const [password, setPassword] = useState('');
  const [showPassword, setShowPassword] = useState(false);
  // DEV-gated so the default token string is eliminated from prod bundles.
  const [devToken, setDevToken] = useState(import.meta.env.DEV ? 'studio-admin-token' : '');

  /** A login that may hand the browser to the IdP. */
  const run = async (input: AuthLoginInput) => {
    setBusy(true);
    setError(undefined);
    try {
      const transition = await auth?.login?.(input);
      if (transition?.type === 'redirect') {
        window.location.href = transition.redirectUrl;
        return; // navigating away
      }
    } catch (e) {
      setError(e instanceof PasswordRejectedError ? e.message : message(e));
    }
    setBusy(false);
  };

  const github = () => void run({ type: 'oauth', payload: { idpHint: 'github' } });
  const signInWithConstructor = () => void run({ type: 'oauth', payload: { idpHint: 'constructor' } });
  const signInWithGitLab = () => void run({ type: 'oauth', payload: { idpHint: 'gitlab' } });

  const signIn = (event: React.FormEvent) => {
    event.preventDefault();
    void run({ type: 'password', payload: { username: email.trim(), password } });
  };

  const forgotPassword = () => {
    window.location.href = keycloakOidcProvider.resetPasswordUrl();
  };

  const devSignIn = async (event: React.FormEvent) => {
    event.preventDefault();
    const token = devToken.trim();
    if (!token) return;
    setBusy(true);
    setError(undefined);
    try {
      // Validate before establishing the session, so a typo'd token never
      // momentarily mounts the authenticated app.
      const res = await fetch(`${ACCOUNTS_API_BASE_URL}/me`, {
        headers: { Authorization: `Bearer ${token}` },
      });
      if (!res.ok) {
        setError(
          res.status === 401 ? t('login_invalid_token') : t('login_failed_http', { status: res.status })
        );
        return;
      }
      await auth?.login?.({ type: 'static-token', payload: { token } });
    } catch (e) {
      setError(message(e));
    } finally {
      setBusy(false);
    }
  };

  const githubButton = githubOffered ? (
    <button
      type="button"
      className="auth-provider"
      title={t('login_github_title')}
      disabled={busy}
      onClick={github}
    >
      <GitHubGlyph />
      GitHub
    </button>
  ) : null;

  const constructorButton = constructorOffered ? (
    <button
      type="button"
      className="auth-provider"
      title={t('login_constructor_title')}
      disabled={busy}
      onClick={signInWithConstructor}
    >
      <ConstructorGlyph />
      {t('login_constructor')}
    </button>
  ) : null;

  // The social brokers the deployment names, in SOCIAL_PROVIDERS' order, each
  // under its realm alias (`microsoft=entra` sends `kc_idp_hint=entra`). One
  // marked `soon` is shown switched off (e.g. Apple before the installation
  // has an Apple Developer membership); a provider the table lacks is ignored.
  const socialOffered = SOCIAL_PROVIDERS.flatMap((provider) => {
    const entry = offered.get(provider.id);
    return entry ? [{ ...provider, ...entry }] : [];
  });
  const socialButtons = socialOffered.map(({ id, alias, soon, label, Glyph }) => (
    <button
      key={id}
      type="button"
      className="auth-provider"
      title={t(soon ? 'login_soon_title' : 'login_social_title', { provider: label })}
      disabled={busy || soon}
      onClick={() => void run({ type: 'oauth', payload: { idpHint: alias } })}
    >
      <Glyph />
      {label}
      {soon && <span className="auth-soon">{t('login_soon')}</span>}
    </button>
  ));

  const gitlabButton = gitlabOffered ? (
    <button
      type="button"
      className="auth-provider"
      title={t('login_gitlab_title')}
      disabled={busy}
      onClick={signInWithGitLab}
    >
      <GitLabGlyph />
      {t('login_gitlab')}
    </button>
  ) : null;

  // The provider whose first sign-in opens the account, named on the
  // "Create account" tab: the first one the screen offers that works.
  const firstProvider = githubOffered
    ? 'GitHub'
    : (socialOffered.find(({ soon }) => !soon)?.label ??
      (gitlabOffered ? t('login_gitlab') : constructorOffered ? t('login_constructor') : undefined));
  const anyFederated = firstProvider !== undefined || socialOffered.length > 0;
  // Password login off: the providers alone, so long as one of them works.
  const federatedOnly = !passwordOffered && firstProvider !== undefined;

  const errorAlert = error && (
    <div className="auth-error" role="alert">
      {error}
    </div>
  );

  const devPanel = import.meta.env.DEV && (
    <details className="auth-dev">
      <summary>{t('login_dev_summary')}</summary>
      <form onSubmit={(e) => void devSignIn(e)}>
        <input
          value={devToken}
          onChange={(e) => setDevToken(e.target.value)}
          placeholder={t('login_dev_placeholder')}
        />
        <button type="submit" className="auth-provider" disabled={busy} style={{ width: 'auto' }}>
          {t('login_sign_in')}
        </button>
      </form>
    </details>
  );

  // The accent sits wherever the language puts it in the first line.
  const [headlineBefore, headlineAfter = ''] = t('login_headline_line1', {
    accent: HEADLINE_ACCENT,
  }).split(HEADLINE_ACCENT);

  return (
    <div className="auth-shell">
      <div className="auth-column">
        <p className="auth-brand">
          <img src={PRODUCT_MARK} alt="" width={40} height={40} />
          {env.productName}
        </p>
        <h1 className="auth-title">
          {headlineBefore}
          <span className="auth-accent">{t('login_headline_accent')}</span>
          {headlineAfter} <br />
          {t('login_headline_line2')}
        </h1>

        {federatedOnly ? (
          // The realm signs in through its brokers only: they are the panel,
          // and the first sign-in through one of them opens the account.
          <div className="auth-panel auth-panel-solo auth-panel-federated">
            <div className="auth-federated">
              <p className="auth-kicker">{t('login_continue_with')}</p>
              {githubButton}
              {socialButtons}
              {gitlabButton}
              {constructorButton}
              <p className="auth-copy">{t('login_create_copy', { provider: firstProvider })}</p>
              {errorAlert}
              {devPanel}
            </div>
          </div>
        ) : (
          <div className={anyFederated ? 'auth-panel' : 'auth-panel auth-panel-solo'}>
            <div className="auth-local">
              <div className="auth-tabs" role="tablist">
                <button
                  type="button"
                  role="tab"
                  aria-selected={tab === 'sign-in'}
                  className={tab === 'sign-in' ? 'active' : ''}
                  onClick={() => setTab('sign-in')}
                >
                  {t('login_tab_sign_in')}
                </button>
                <button
                  type="button"
                  role="tab"
                  aria-selected={tab === 'create'}
                  className={tab === 'create' ? 'active' : ''}
                  onClick={() => setTab('create')}
                >
                  {t('login_tab_create')}
                </button>
              </div>

              {tab === 'sign-in' ? (
                <form className="auth-form" onSubmit={signIn}>
                  <label className="auth-field">
                    <span>{t('login_work_email')}</span>
                    <input
                      type="text"
                      autoComplete="username"
                      placeholder="name@company.com"
                      required
                      value={email}
                      onChange={(e) => setEmail(e.target.value)}
                    />
                  </label>
                  <label className="auth-field">
                    <span className="auth-field-head">
                      {t('login_password')}
                      <button type="button" className="auth-link" onClick={forgotPassword}>
                        {t('login_forgot_password')}
                      </button>
                    </span>
                    <span className="auth-password">
                      <input
                        type={showPassword ? 'text' : 'password'}
                        autoComplete="current-password"
                        placeholder={t('login_password_placeholder')}
                        required
                        value={password}
                        onChange={(e) => setPassword(e.target.value)}
                      />
                      <button
                        type="button"
                        className="auth-eye"
                        aria-label={showPassword ? t('login_hide_password') : t('login_show_password')}
                        onClick={() => setShowPassword((v) => !v)}
                      >
                        <svg
                          viewBox="0 0 24 24"
                          width="16"
                          height="16"
                          fill="none"
                          stroke="currentColor"
                          strokeWidth="1.8"
                          strokeLinecap="round"
                          strokeLinejoin="round"
                          aria-hidden="true"
                        >
                          <path d="M2 12s3.6-7 10-7 10 7 10 7-3.6 7-10 7S2 12 2 12z" />
                          <circle cx="12" cy="12" r="3" />
                          {!showPassword && <path d="m3 3 18 18" />}
                        </svg>
                      </button>
                    </span>
                  </label>
                  <button type="submit" className="auth-submit" disabled={busy}>
                    {busy ? t('login_signing_in') : t('login_sign_in')}
                  </button>
                </form>
              ) : (
                // Studio accounts are not opened from a form: the first federated
                // sign-in creates the identity, and an organization owner then
                // lets it in. Saying so beats a form that ends in a refusal.
                <div className="auth-form">
                  <p className="auth-copy">
                    {firstProvider
                      ? t('login_create_copy', { provider: firstProvider })
                      : t('login_create_copy_any')}
                  </p>
                  {githubButton}
                  {socialButtons}
                  {gitlabButton}
                  {constructorButton}
                </div>
              )}

              {errorAlert}
              {devPanel}
            </div>

            {anyFederated && (
              <div className="auth-federated">
                <p className="auth-kicker">{t('login_or_continue')}</p>
                {githubButton}
                {socialButtons}
                {gitlabButton}
                {constructorButton}
              </div>
            )}
          </div>
        )}
      </div>
    </div>
  );
};

LoginScreen.displayName = 'LoginScreen';
