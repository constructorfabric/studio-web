import { expect, type Page } from '@playwright/test';
import { isLocalHost, type Credentials } from './env';

/** Where the portal's password grant goes: the IdP's token endpoint. */
const TOKEN_ENDPOINT = /\/protocol\/openid-connect\/token(?:\?|$)/;

/** Signs in on the portal's own form: see "Signing in" in `e2e/README.md`. */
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
  // The password's <label> also holds the "Forgot password?" button, which comes first and so is
  // what the label names; `autocomplete` is the token password managers rely on, and it survives
  // copy and locale changes.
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
