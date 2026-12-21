# Constructor Studio — Keycloak image

Custom Keycloak runtime for the DMZ and Kubernetes deployments (INFRA-3767 → real SSO).

The public image deliberately contains no realm or credentials. Kubernetes must
mount an environment-specific `realm-studio.json` from a Secret at
`/opt/keycloak/data/import/realm-studio.json` before starting with
`--import-realm`.

- **Optimized build** (`kc.sh build --db=postgres`) with `/auth` baked into the
  runtime; the environment realm is mounted separately for first-boot import.
- **Native social login**: Google / GitHub / Microsoft are Keycloak's built-in
  identity providers; the realm defines all three.
- **Constructor IdP**: the realm brokers the IdP behind Constructor Research
  as `constructor`, written by a Helm Job (or the compose stand's one-shot
  service) from the issuer, client id and a vault key, with the same sandbox
  `tenant_id` mapper as github; off when they are not set. See [`CONSTRUCTOR_SSO.md`](CONSTRUCTOR_SSO.md).
- **GitLab**: the realm brokers gitlab.com or a self-hosted GitLab as
  `gitlab`, a generic OIDC broker written the same way (Helm Job or compose
  one-shot) from the base URL, the client id and a vault key, with the same
  sandbox `tenant_id` mapper; off until they are set. See [`GITLAB_SSO.md`](GITLAB_SSO.md).
- **Restricted GitHub provider**: login is accepted only for active members of
  `constructorfabric` unless the realm sets `requireOrganization: "false"`;
  see [`GITHUB_SSO.md`](GITHUB_SSO.md).
- **Secrets stay out of the image**: social client id/secret are `${vault.*}`
  references resolved at runtime by the files-plaintext vault (`KC_VAULT=file`,
  `KC_VAULT_DIR`) from a mounted Secret. Files are named `studio_<key>`, e.g.
  `studio_google-client-secret`.
- Built and pushed by `release.yml` with the same immutable tags as the other
  runtime images and pulled directly from public GHCR.

Env-specific, non-secret values (`KC_HOSTNAME`, `KC_PROXY_HEADERS`, DB connection,
`KC_BOOTSTRAP_ADMIN_*`) are supplied by the Helm chart at runtime, not baked.

## Realm seeds

The source realm file is development/reference material only and is not copied
into the image. A deployed realm must be generated independently per environment:

- keep only the required human `admin` and technical service-account identity;
- generate a temporary random admin password and force its change on first login;
- generate independent confidential-client secrets;
- store the complete realm JSON in an environment-local Kubernetes Secret.

## User attributes

`tenant_id` and `studio_organization_role` are not declared in the user
profile: they are unmanaged attributes that Studio writes through the admin
API, and that the token mappers read. The user profile keeps unmanaged
attributes to administrators (`unmanagedAttributePolicy: ADMIN_EDIT`): the
admin API reads and writes them, the account console and the Account API do
neither. `--import-realm` skips a realm that already exists, so a realm
imported earlier keeps the policy it was imported with; set it in place
(Realm settings, General, Unmanaged attributes: "Only administrators can
edit").

## Service clients

Confidential clients with a service account only (client credentials, no
roles, no browser flows). Their token's `tenant_id` is the platform root,
which reaches nothing by itself: what each may do is a PDP rule.

| Client | Who | What the PDP lets it do |
|---|---|---|
| `studio-service` | a shared IDE session, on no one person's behalf (ADR-0030) | its own subject, `backend.serviceSubject` |
| `spec-graph` | the spec-graph service beside Studio, indexing in the background | graph-storage in a project's tenant (`?tenant=`) where the Spec graph kit applies; subject in `backend.specGraph.serviceSubject` |

The realm files fix each service account's id, which Keycloak honours only
when it creates the realm. On a realm that already exists, import the client
by hand (Partial import, Clients, skip existing), then read its service
account's id and give it to the chart:

```
GET /auth/admin/realms/studio/users?username=service-account-spec-graph&exact=true
```

## Social self-registration — app dependency
Brokered users are mapped to a non-root **sandbox** tenant (`…0002`), never root.
End-to-end self-signup still needs the app to JIT-provision a real per-user tenant;
until then social users share the sandbox tenant. Tracked as a follow-up.

## Upgrading Keycloak

Build the candidate from the pinned image in [Dockerfile](Dockerfile) and check
[the Studio provider's SPI dependencies](extensions/github-org-authenticator/pom.xml)
and [Compose images](../docker-compose.yml) against the target Keycloak version.
The image build runs the provider's Maven tests. The existing `test-infra` job
also starts the optimized image far enough to check its build-time options against
[the rendered Helm Deployment](../deploy/helm/studio-web/templates/keycloak/deployment.yaml).

Before a minor upgrade, record the current Studio Keycloak image tag and running
image digest. Back up the Keycloak PostgreSQL database and rehearse restoration
and migration in an isolated environment. Use the environment's database backup
procedure. The chart normally uses `RollingUpdate`, so plan a maintenance
window and use a recreate rollout for a minor upgrade such as 26.7 to 26.8.
Stop the old Keycloak pods before the new image migrates the schema.

Studio Delivery's "3. Deploy Infrastructure" does not roll a new Keycloak
image back on its own: it passes `--rollback-on-failure` only when the last
deployed revision runs the same Keycloak image (and backend) it deploys
(`scripts/helm-rollback-is-safe.sh`). A failed Keycloak upgrade leaves the
release failed with the new image; fix forward, or roll back by hand. A
hand `helm upgrade` for a Keycloak upgrade takes no `--atomic` and no
`--rollback-on-failure` either.

A rollback after migration uses the old image with a restored pre-upgrade
database, in that order: restore the database with the new Keycloak stopped,
then deploy the old image. The restore discards every change made after the
backup, such as accounts, sessions, linked identities and realm settings
created after the rollout. Before restoring, export what must be kept, or
write down what will have to be redone, and tell the people it affects.
See the [Keycloak upgrading guide](https://www.keycloak.org/docs/latest/upgrading/index.html#_upgrading)
and [update compatibility guide](https://www.keycloak.org/server/update-compatibility).

### Sign-in smoke checks

Run these checks against the rehearsal environment before the rollout and against
the stand after it. Stop at the first failing check and record it with the image
digest and runner or environment.

1. Confirm the intended Keycloak replicas are ready and serving the expected
   image. Fetch `$issuer/.well-known/openid-configuration`. It should return
   HTTP 200 with the configured public issuer (including the `/auth` path when
   used) and public authorization and token endpoints. A stand with no ready
   endpoints cannot be used for sign-in validation.
2. In a fresh browser session, open the Studio sign-in page. Verify the intended
   buttons render and open the configured provider. For Microsoft Entra under
   the `entra` alias, see [provider settings](GITHUB_SSO.md#google-and-microsoft).
   Complete sign-in with an authorized test identity, confirm the callback opens
   the Studio shell and the expected workspace, then sign out and confirm the
   browser returns to the signed-out page. An unauthenticated HTTP probe checks
   discovery and redirects only. An Entra session requires a browser with a
   test identity and any required MFA.
3. On the rehearsal stand with local login enabled, open the realm-local sign-in
   page to check the configured Keycloak theme and its assets. Sign in as a
   dedicated local test user and confirm the registered client returns to Studio.
   The [existing Playwright sign-in test](../studio-frontend/e2e/README.md)
   checks local sign-in only: it signs in with the portal's own form (a
   password grant) and confirms the shell opens. It opens no provider page and
   does not cover a provider's callback, so check that by hand as in step 2.
   Run the existing account-linking tests below only against a disposable
   Keycloak, because they create test realms and users.

## Can somebody sign in as somebody else?

`keycloak/tests/account-takeover.test.mjs` asks a live Keycloak. Studio finds
a person by the token's `sub` alone and never by e-mail, so a caller becomes
somebody else only if Keycloak hands them that person's `sub`. The test makes
Keycloak do the logins that could:

- an external IdP account with the victim's e-mail, verified and unverified
  (nOAuth). The IdP is configured as the realm's google/github/microsoft are:
  `trustEmail=true` and the stock `first broker login`. The outcome must be
  that Keycloak asks for the existing account's password. A code for the
  victim's `sub` fails the test.
- a browser left signed in as the victim. Without `prompt=login`, the next
  sign-in in that browser is the victim's, with no form shown. That is browser
  SSO, and it is recorded rather than asserted: a client opts out by sending
  `prompt=login`, and the test asserts that this works.

It creates its own IdP realm, broker and victim under a random suffix and
deletes them afterwards. It skips when no admin API answers.

```bash
NODE_EXTRA_CA_CERTS=docker/keycloak/certs/dev-ca.pem node --test keycloak/tests/account-takeover.test.mjs
```

`KC_PUBLIC`, `KC_ADMIN`, `KC_BACKCHANNEL`, `KC_ADMIN_USER` and
`KC_ADMIN_PASSWORD` point it at another Keycloak.
