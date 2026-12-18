import { expect, type Page } from '@playwright/test';
import { isLocalHost, type Credentials } from './env';

/** Where the portal's password grant goes: the IdP's token endpoint. */
const TOKEN_ENDPOINT = /\/protocol\/openid-connect\/token(?:\?|$)/;

/**
 * The portal's own sign-in form (`LoginScreen`), the path a realm-local
 * account takes: e-mail and password on the portal's page, sent from there to
 * the IdP's token endpoint as an OAuth password grant. No IdP page is drawn on
 * the way.
 *
 * Call it on the signed-out portal. It fills the form, submits it, and
 * returns once the sign-in screen is gone with the browser still on the
 * portal. Two failures are named rather than left to time out on a portal
 * element that never appears: a refused password keeps the screen up (its
 * alert, in the failure screenshot, says why), and a grant the IdP cannot
 * finish (password grant switched off for the client, an account with a
 * required action) hands the browser to the IdP's own page — which the
 * suite's account, realm-local and fully set up, should never need.
 *
 * The fields: "Work email" by its label. The password input has no label of
 * its own — its `<label>` also holds the "Forgot password?" button, which
 * comes first and so is what that label names — and is found by
 * `autocomplete="current-password"`, the token password managers rely on,
 * which survives copy and locale changes.
 *
 * A password is typed only on an HTTPS page, or on this machine, as in
 * `support/env.ts`. And it leaves the browser only for an HTTPS token
 * endpoint, without exception: every IdP this suite knows — the compose
 * stack's self-signed Keycloak on `:8443` and the stands' realms alike — is
 * HTTPS, so a grant addressed to an `http://` one is stopped before it is
 * sent.
 */
export async function signInOnPortal(page: Page, credentials: Credentials): Promise<void> {
  const portal = new URL(page.url());
  if (portal.protocol !== 'https:' && !isLocalHost(portal.hostname)) {
    throw new Error(
      `The sign-in form is on an ${portal.protocol} page (${portal.origin}); ` +
        'away from localhost credentials are only ever entered over HTTPS.',
    );
  }

  // The grant is the first request to the token endpoint from a signed-out
  // tab; one bound for plain HTTP never leaves the browser.
  await page.route(
    TOKEN_ENDPOINT,
    (route) =>
      new URL(route.request().url()).protocol === 'https:'
        ? route.continue()
        : route.abort('blockedbyclient'),
    { times: 1 },
  );

  const email = page.getByRole('textbox', { name: 'Work email' });
  await email.fill(credentials.username);
  await page.locator('input[autocomplete="current-password"]').fill(credentials.password);
  const [grant] = await Promise.all([
    page.waitForRequest(TOKEN_ENDPOINT),
    page.getByRole('button', { name: 'Sign in', exact: true }).click(),
  ]);

  const idp = new URL(grant.url());
  if (idp.protocol !== 'https:') {
    throw new Error(
      `The portal addressed its password grant to an ${idp.protocol} token endpoint (${idp.origin}); ` +
        'credentials are only ever sent over HTTPS, so it was stopped.',
    );
  }

  await expect(
    email,
    `The portal kept "${credentials.username}" on its sign-in screen — check the credentials`,
  ).toBeHidden();
  expect(
    new URL(page.url()).origin,
    `The password grant could not finish for "${credentials.username}" and the portal handed ` +
      "the sign-in to the IdP's own page — the account must be fully set up, and the realm must " +
      'allow the password grant for the portal',
  ).toBe(portal.origin);
}
