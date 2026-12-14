/**
 * Runtime environment for the portal.
 *
 * Resolution order: `window.__STUDIO_ENV__` (`/env.js`, written at container
 * start by docker/10-runtime-env.sh — the same image runs in every environment
 * without a rebuild — and served by the dev server for the stand it faces,
 * scripts/lib/stands.ts) wins over the build-time `VITE_*` variables, the
 * fallback for a build served without either. Both may be absent — callers
 * own defaults.
 */

export interface StudioRuntimeEnv {
  OIDC_ISSUER?: string;
  OIDC_CLIENT_ID?: string;
  DISCORD_URL?: string;
  /**
   * `"true"` where the realm brokers the Constructor IdP (alias
   * `constructor`): the deployment says so, because nothing the browser can
   * ask before sign-in lists a realm's brokers.
   */
  CONSTRUCTOR_SIGN_IN?: string;
  /** `"true"` where the realm brokers GitLab (alias `gitlab`), for the same reason. */
  GITLAB_SIGN_IN?: string;
  /**
   * `"false"` (or `"0"`) where the realm has no `github` broker: the sign-in
   * screen then offers no GitHub button. Anything else, absence included,
   * keeps it.
   */
  GITHUB_SIGN_IN?: string;
  /**
   * `"false"` (or `"0"`) where the realm has local (password) login off: the
   * sign-in screen then offers the federated providers alone, with no e-mail
   * and password form. Anything else, absence included, keeps the form.
   */
  PASSWORD_SIGN_IN?: string;
  /**
   * The social brokers the sign-in screen offers, comma-separated:
   * `provider`, `provider=alias` where the realm brokers the brand under
   * another alias (`microsoft=entra`), and `:soon` after either to show the
   * button switched off as coming soon. See `parseSignInProviders`.
   */
  SIGN_IN_PROVIDERS?: string;
  /**
   * The installation's edition, as the backend's `STUDIO_EDITION`
   * (`studio`, `glasshouse`): it names the product in the top bar, the
   * sign-in screen and the browser tab.
   */
  EDITION?: string;
  /**
   * `"true"` where the backend opens an IDE only in Construct Browser
   * (`STUDIO_IDE_REQUIRES_CONSTRUCT`, `studio_session/device.rs`): the portal
   * then offers no Open IDE in another browser instead of failing on the click.
   */
  IDE_REQUIRES_CONSTRUCT?: string;
  /** `"true"` shows FrontX's developer panel in a production build (`STUDIO_DEV_OVERLAY`). */
  DEV_OVERLAY?: string;
  /**
   * The browser the installation opens an IDE in, by name
   * (`STUDIO_REQUIRED_BROWSER_NAME`, set by the edition's values): the IDE tab
   * names it to a browser that is not it. Unset: a neutral wording.
   */
  REQUIRED_BROWSER_NAME?: string;
  /**
   * Where that browser is downloaded from (`STUDIO_REQUIRED_BROWSER_DOWNLOAD_URL`,
   * or the deprecated `STUDIO_CONSTRUCT_DOWNLOAD_URL`). Unset: no download button.
   */
  REQUIRED_BROWSER_DOWNLOAD_URL?: string;
}

/** The product's name per edition; an edition with none is Constructor Studio. */
const PRODUCT_NAMES: Readonly<Record<string, string>> = {
  studio: 'Constructor Studio',
  glasshouse: 'Glasshouse',
};

/** The product's name for `edition`. */
export function productNameOf(edition: string | undefined): string {
  return PRODUCT_NAMES[(edition ?? '').trim().toLowerCase()] ?? PRODUCT_NAMES.studio;
}

/** One social broker the sign-in screen offers. */
export interface SignInProviderEntry {
  /** The realm alias sent as `kc_idp_hint`. */
  alias: string;
  /** Shown switched off, as coming soon. */
  soon: boolean;
}

/**
 * `SIGN_IN_PROVIDERS` read: provider (lower-cased brand, the key of
 * auth/socialProviders.tsx) → its realm alias and state. Whether a provider is
 * one the screen knows is the screen's business: this only reads the list.
 * The alias keeps its case, as Keycloak's aliases do.
 */
export function parseSignInProviders(raw: string | undefined): Map<string, SignInProviderEntry> {
  const offered = new Map<string, SignInProviderEntry>();
  for (const item of (raw ?? '').split(',')) {
    const [entry, state] = item.split(':').map((part) => part.trim());
    const [provider, alias] = entry.split('=').map((part) => part.trim());
    if (!provider) continue;
    offered.set(provider.toLowerCase(), {
      alias: alias || provider.toLowerCase(),
      soon: state?.toLowerCase() === 'soon',
    });
  }
  return offered;
}

declare global {
  interface Window {
    __STUDIO_ENV__?: StudioRuntimeEnv;
  }
}

function runtime(): StudioRuntimeEnv {
  return typeof window !== 'undefined' ? (window.__STUDIO_ENV__ ?? {}) : {};
}

export const env = {
  get oidcIssuer(): string | undefined {
    return runtime().OIDC_ISSUER || (import.meta.env.VITE_OIDC_ISSUER as string | undefined);
  },
  get oidcClientId(): string | undefined {
    return runtime().OIDC_CLIENT_ID || (import.meta.env.VITE_OIDC_CLIENT_ID as string | undefined);
  },
  get discordUrl(): string | undefined {
    return runtime().DISCORD_URL || (import.meta.env.VITE_DISCORD_URL as string | undefined);
  },
  /** Whether the sign-in screen offers Constructor. Off unless said, never guessed. */
  get constructorSignIn(): boolean {
    const raw =
      runtime().CONSTRUCTOR_SIGN_IN ??
      (import.meta.env.VITE_CONSTRUCTOR_SIGN_IN as string | undefined);
    return raw?.trim().toLowerCase() === 'true';
  },
  /** The installation's edition (`studio` unless said). */
  get edition(): string {
    return runtime().EDITION || (import.meta.env.VITE_EDITION as string | undefined) || 'studio';
  },
  /** The product's name: "Constructor Studio", or "Glasshouse" on that edition. */
  get productName(): string {
    return productNameOf(this.edition);
  },
  /** Whether a production build shows FrontX's developer panel. Off unless said. */
  get devOverlay(): boolean {
    return (runtime().DEV_OVERLAY ?? '').trim().toLowerCase() === 'true';
  },
  /** The name of the browser the installation opens an IDE in; `undefined` unless the installation says. */
  get requiredBrowserName(): string | undefined {
    const raw =
      runtime().REQUIRED_BROWSER_NAME ||
      (import.meta.env.VITE_REQUIRED_BROWSER_NAME as string | undefined);
    return raw?.trim() || undefined;
  },
  /** Where that browser is downloaded from; `undefined` unless the installation says. */
  get requiredBrowserDownloadUrl(): string | undefined {
    const raw =
      runtime().REQUIRED_BROWSER_DOWNLOAD_URL ||
      (import.meta.env.VITE_REQUIRED_BROWSER_DOWNLOAD_URL as string | undefined);
    return raw?.trim() || undefined;
  },
  /** Whether the backend opens an IDE only in Construct Browser. Off unless said. */
  get ideRequiresConstruct(): boolean {
    const raw =
      runtime().IDE_REQUIRES_CONSTRUCT ??
      (import.meta.env.VITE_IDE_REQUIRES_CONSTRUCT as string | undefined);
    return raw?.trim().toLowerCase() === 'true';
  },
  /** Whether the sign-in screen offers GitLab. Off unless said, never guessed. */
  get gitlabSignIn(): boolean {
    const raw =
      runtime().GITLAB_SIGN_IN ?? (import.meta.env.VITE_GITLAB_SIGN_IN as string | undefined);
    return raw?.trim().toLowerCase() === 'true';
  },
  /** Whether the sign-in screen offers GitHub. On unless said off. */
  get githubSignIn(): boolean {
    const raw = (
      runtime().GITHUB_SIGN_IN ?? (import.meta.env.VITE_GITHUB_SIGN_IN as string | undefined)
    )
      ?.trim()
      .toLowerCase();
    return raw !== 'false' && raw !== '0';
  },
  /** Whether the sign-in screen offers e-mail and password. On unless said off. */
  get passwordSignIn(): boolean {
    const raw = (
      runtime().PASSWORD_SIGN_IN ?? (import.meta.env.VITE_PASSWORD_SIGN_IN as string | undefined)
    )
      ?.trim()
      .toLowerCase();
    return raw !== 'false' && raw !== '0';
  },
  /** The social brokers to offer, by provider. None unless said. */
  get signInProviders(): Map<string, SignInProviderEntry> {
    return parseSignInProviders(
      runtime().SIGN_IN_PROVIDERS ?? (import.meta.env.VITE_SIGN_IN_PROVIDERS as string | undefined)
    );
  },
};
