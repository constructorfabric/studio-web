/**
 * The social sign-in brokers the screen can offer beside GitHub, GitLab and
 * Constructor: Keycloak's built-in identity providers, each a brand with its
 * glyph. Which of them an installation shows, under which realm alias
 * (`kc_idp_hint`), and whether as a working button or as "coming soon", is the
 * deployment's word (`env.signInProviders`, Helm `frontend.signInProviders`):
 * nothing the browser can ask before sign-in lists a realm's brokers, and a
 * hint naming a broker the realm lacks ends on a Keycloak error page.
 */

import React from 'react';

/** Google's four-colour G: the mark Google asks a sign-in button to carry. */
const GoogleGlyph: React.FC = () => (
  <svg viewBox="0 0 24 24" width="16" height="16" aria-hidden="true">
    <path fill="#4285F4" d="M23.5 12.27c0-.85-.08-1.67-.22-2.45H12v4.63h6.46a5.52 5.52 0 0 1-2.4 3.62v3h3.88c2.27-2.09 3.56-5.17 3.56-8.8z" />
    <path fill="#34A853" d="M12 24c3.24 0 5.96-1.07 7.94-2.91l-3.88-3.01c-1.07.72-2.45 1.15-4.06 1.15-3.13 0-5.78-2.11-6.72-4.95H1.27v3.11A12 12 0 0 0 12 24z" />
    <path fill="#FBBC05" d="M5.28 14.28a7.2 7.2 0 0 1 0-4.56V6.61H1.27a12 12 0 0 0 0 10.78l4.01-3.11z" />
    <path fill="#EA4335" d="M12 4.77c1.76 0 3.34.61 4.59 1.8l3.44-3.44A11.5 11.5 0 0 0 12 0 12 12 0 0 0 1.27 6.61l4.01 3.11C6.22 6.88 8.87 4.77 12 4.77z" />
  </svg>
);

/** Microsoft's four squares. */
const MicrosoftGlyph: React.FC = () => (
  <svg viewBox="0 0 24 24" width="16" height="16" aria-hidden="true">
    <path fill="#F25022" d="M1 1h10.5v10.5H1z" />
    <path fill="#7FBA00" d="M12.5 1H23v10.5H12.5z" />
    <path fill="#00A4EF" d="M1 12.5h10.5V23H1z" />
    <path fill="#FFB900" d="M12.5 12.5H23V23H12.5z" />
  </svg>
);

/** Apple's mark, in the button's text colour like the GitHub mark. */
const AppleGlyph: React.FC = () => (
  <svg viewBox="0 0 24 24" width="16" height="16" fill="currentColor" aria-hidden="true">
    <path d="M16.37 12.63c-.02-2.3 1.88-3.4 1.96-3.46-1.07-1.56-2.73-1.78-3.32-1.8-1.41-.14-2.76.83-3.47.83-.72 0-1.82-.81-3-.79-1.54.02-2.96.9-3.75 2.27-1.6 2.78-.41 6.9 1.15 9.15.76 1.1 1.67 2.34 2.86 2.3 1.15-.05 1.58-.74 2.97-.74 1.38 0 1.77.74 2.98.72 1.23-.02 2.01-1.12 2.76-2.23.87-1.28 1.23-2.52 1.25-2.58-.03-.01-2.39-.92-2.41-3.67zM14.1 5.88c.63-.77 1.06-1.83.94-2.88-.91.04-2.01.6-2.66 1.37-.58.67-1.09 1.75-.96 2.78 1.02.08 2.05-.52 2.68-1.27z" />
  </svg>
);

/** LinkedIn's "in" square. */
const LinkedInGlyph: React.FC = () => (
  <svg viewBox="0 0 24 24" width="16" height="16" aria-hidden="true">
    <rect width="24" height="24" rx="3" fill="#0A66C2" />
    <path
      fill="#fff"
      d="M7.1 9.4H4.4V19h2.7V9.4zM5.75 5a1.56 1.56 0 1 0 0 3.12 1.56 1.56 0 0 0 0-3.12zM19.6 13.7c0-2.6-.56-4.5-3.58-4.5-1.45 0-2.42.8-2.82 1.55h-.04V9.4h-2.6V19h2.7v-4.75c0-1.25.24-2.47 1.79-2.47 1.53 0 1.55 1.43 1.55 2.55V19h2.7v-5.3z"
    />
  </svg>
);

/** Facebook's round "f". */
const FacebookGlyph: React.FC = () => (
  <svg viewBox="0 0 24 24" width="16" height="16" aria-hidden="true">
    <circle cx="12" cy="12" r="12" fill="#1877F2" />
    <path
      fill="#fff"
      d="M15.6 15.47 16.13 12h-3.33V9.75c0-.95.47-1.88 1.95-1.88h1.51V4.92s-1.37-.23-2.68-.23c-2.74 0-4.53 1.66-4.53 4.66V12H6.01v3.47h3.04V24h3.75v-8.53h2.8z"
    />
  </svg>
);

/** X's mark, in the button's text colour. */
const XGlyph: React.FC = () => (
  <svg viewBox="0 0 24 24" width="15" height="15" fill="currentColor" aria-hidden="true">
    <path d="M18.24 2.25h3.31l-7.23 8.26 8.5 11.24h-6.65l-5.21-6.82-5.97 6.82H1.68l7.73-8.84L1.25 2.25H8.1l4.71 6.23 5.43-6.23zm-1.16 17.52h1.83L7.08 4.13H5.12l11.96 15.64z" />
  </svg>
);

/** Bitbucket's bucket. */
const BitbucketGlyph: React.FC = () => (
  <svg viewBox="0 0 24 24" width="16" height="16" aria-hidden="true">
    <path
      fill="#2684FF"
      d="M.78 1.5a.77.77 0 0 0-.77.89l3.26 19.8c.08.5.51.87 1.02.87h15.6a.77.77 0 0 0 .77-.65l3.26-20.02a.77.77 0 0 0-.77-.89H.78zm13.7 14.3H9.5L8.15 8.76h7.54l-1.21 7.04z"
    />
  </svg>
);

export interface SocialProvider {
  /**
   * The brand's name in `SIGN_IN_PROVIDERS`, and the realm alias the hint
   * names unless the entry gives another (`microsoft=entra`).
   */
  id: string;
  /** Shown on the button: a brand name, never translated. */
  label: string;
  Glyph: React.FC;
}

/** In the order the screen lists them. */
export const SOCIAL_PROVIDERS: readonly SocialProvider[] = [
  { id: 'google', label: 'Google', Glyph: GoogleGlyph },
  { id: 'microsoft', label: 'Microsoft', Glyph: MicrosoftGlyph },
  { id: 'linkedin', label: 'LinkedIn', Glyph: LinkedInGlyph },
  { id: 'facebook', label: 'Facebook', Glyph: FacebookGlyph },
  { id: 'twitter', label: 'X', Glyph: XGlyph },
  { id: 'bitbucket', label: 'Bitbucket', Glyph: BitbucketGlyph },
  { id: 'apple', label: 'Apple', Glyph: AppleGlyph },
];
