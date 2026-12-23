---
id: developers_keycloak
title: Keycloak development
---

<!--
-- SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

The development Keycloak is the `keycloak` service of
`.devcontainer/docker-compose.yml`, started by the `ui-keycloak`, `backend` and
`full` devcontainer modes. It runs `kc.sh start-dev`: it imports the realms in
`.devcontainer/keycloak/import`, logs email and SMS through the dummy senders,
and its development profile turns theme caching, template caching and static
resource max-age off (`kc.sh show-config` in the container lists the
`spi-theme--*` values).

## Theme edits

The `login` and `account` types of the `sequent.admin-portal` and
`sequent.voting-portal` themes are mounted from
`packages/keycloak-extensions/sequent-theme/src/main/resources/theme/` as folder
themes. Keycloak prefers them over the same themes in `sequent-theme.jar`, so an
edited FreeMarker template, `messages/*.properties` file, `theme.properties` or
file under `resources/` shows on the next page load, without Maven or an image
rebuild:

```sh
scripts/dev/step-dev mode up ui-keycloak
# Edit packages/keycloak-extensions/sequent-theme/src/main/resources/theme/sequent.admin-portal/login/login.ftl,
# then reload the tenant realm's login page:
# http://127.0.0.1:8090/realms/tenant-90505c8a-23a9-4cdf-a26b-4e19f6a097d5/account
```

A Keycloak container created before the mounts existed must be recreated once.
Run Compose from the checkout's host path so that the mount sources resolve on
the Docker host (`step-dev mode up` reuses existing containers):

```sh
cd "$LOCAL_WORKSPACE_FOLDER/.devcontainer" && docker compose up -d --no-deps keycloak
```

A theme or type added to `META-INF/keycloak-themes.json` needs its own mount in
`.devcontainer/docker-compose.yml`;
`python3 -m unittest scripts.dev.test_keycloak_themes` checks that both lists
match. The backend E2E overlay (`docker-compose-ci.yml`) drops the mounts, so
E2E runs use the themes packaged in the image.

## Changes that need a Java build

Everything else reaches Keycloak inside a provider jar:

- Java code: authenticators, required actions, SPI providers, event listeners,
  protocol mappers and REST extensions in `packages/keycloak-extensions/*` and
  `beyond/packages/keycloak-extensions/*`.
- Templates and messages shipped by provider modules, such as
  `message-otp.login.ftl`: `src/main/resources/theme-resources/` of
  `message-otp-authenticator`, `security-question-authenticator` and
  `voter-enrollment`, and `message-otp-authenticator/src/main/resources/theme/base/login/`.
- Theme registration (`META-INF/keycloak-themes.json`), `quarkus.properties` and
  `packages/Dockerfile.keycloak`.
- Not Java, but also only through an image rebuild: the React themes
  (`packages/keycloak-ui`). To iterate on them without rebuilding, mount them as
  described in
  [Hot updates on a real authentication session](#hot-updates-on-a-real-authentication-session).

To try a module change without rebuilding the image, package the module with the
devcontainer's Maven, copy its jar into the running container and restart it;
`start-dev` picks up changed providers when it starts:

```sh
mvn -q -f packages/keycloak-extensions/pom.xml -pl message-otp-authenticator -am package -DskipTests
docker cp packages/keycloak-extensions/message-otp-authenticator/target/sequent.message-otp-authenticator.jar \
    "${DEVCONTAINER_NAME_PREFIX}keycloak:/opt/keycloak/providers/"
docker restart "${DEVCONTAINER_NAME_PREFIX}keycloak"
```

Add `-amd` when other modules compile against the changed classes, and copy
their jars as well. The copied jar lasts until the container is recreated. To
keep the change, rebuild the image and recreate the container (the
`logs.restart.keycloak` VS Code task, or `docker compose build keycloak` followed
by the `up` command above), and run the module's tests with
`mvn -f packages/keycloak-extensions/pom.xml -pl <module> -am verify`.

### Privacy-safe authentication event storage

Images containing `custom-event-listener` require these default-provider selections:

```sh
--spi-events-store--provider-default=sequent-privacy
--spi-user-sessions--provider-default=sequent-privacy
```

The `provider-default` option keeps Keycloak's JPA provider loaded for explicit delegation.
The exclusive `--spi-events-store--provider` option does not. Startup checks refuse a
different default or an unavailable JPA delegate before serving authentication. Deploy the
provider jar and these settings together; an older image without the providers cannot use them.

The session provider delegates cache, persistence and cluster maintenance to the explicitly loaded
`infinispan` provider. Before creating election-realm sessions it removes the IP address. Restarted,
imported and offline sessions use the same boundary. Session views remove network notes and never expose an election voter's address, including
when reached through a client session. The request connection remains intact for the
separately authorized forensic sender. Tenant and master sessions keep their established behavior.
Selecting the exclusive `--spi-user-sessions--provider` option would unload the required delegate;
startup checks reject that configuration or a different default.

Enabled election-realm authentication and admin audit stores remain enabled. Before persistence,
the provider copies events, removes their IP address, and retains a known authentication-detail
projection. Admin changes retain actor, operation, resource, outcome and safe representation
fields while network and secret fields are redacted. An unstructured event-realm representation
is replaced by a redaction marker. The same representation filtering protects electoral-log
delivery. Known tenant and master realms retain their existing storage behavior; an unresolved
realm receives the safe projection. Existing retention settings and queries are preserved,
including the pinned JPA factory's admin-expiration callback.

The original login event stays available to the separate forensic sender. Both Network Data
Policies exclude attribution from ordinary storage; only an explicitly enabled forensic policy
allows that sender to transmit it. This change does not delete historical audit rows.

The disposable integration check uses pinned Keycloak 26.8.3 and PostgreSQL, enables audit storage
in imported realms, tests actual database rows and custom audit delivery under both policies,
and verifies session API/database redaction, online/offline refresh across restart, logout,
idempotent quiesced cleanup and refusal of unsafe provider selection. Its queue and forensic endpoints use
synthetic fixtures. It creates its own internal Docker network and containers, publishes no
ports, and removes those resources on exit:

```sh
mvn -f packages/keycloak-extensions/pom.xml -pl custom-event-listener -am verify
python3 packages/keycloak-extensions/custom-event-listener/src/test/integration/event_store.py
```

`--mock-image` can select an existing local image with Python 3 instead of the default
`python:3.12-slim`. `--skip-build` reuses the test Keycloak image only when its provider jars
already match the sources. Standalone fixtures that do not package `custom-event-listener`
continue to use their normal provider selections.

### Existing election-realm sessions

Deployments upgrading from a version that stored session addresses must invalidate those sessions
during the coordinated rollout. The read wrapper masks historical addresses, but it does not erase
the existing database or cache copies. Use a maintenance window:

1. Stop every Keycloak node and every other session writer. Discard all online/offline user and
   client session caches on all nodes, including retained cache volumes or external cache copies.
   Keep the fleet stopped throughout the cleanup. A database-only update while nodes run can be
   overwritten by a stale cached session.
2. Inventory the exact election-event realm names in the Keycloak database. For each approved realm,
   run the bounded script against that database, repeating until `removed_sessions` is zero:

   ```sh
   psql "$KEYCLOAK_DATABASE_URL" \
     -v realm_name=tenant-11111111-1111-4111-8111-111111111111-event-22222222-2222-4222-8222-222222222222 \
     -v sessions_quiesced=yes \
     -f packages/keycloak-extensions/custom-event-listener/scripts/purge_event_sessions.sql
   ```

   The realm is an example. Each transaction removes at most 5,000 online/offline session rows and
   their client-session children. The script refuses tenant/master realm names and requires explicit
   quiescence acknowledgement. It leaves users, credentials, audit records and other realms intact.
3. Deploy both privacy providers and selections, then start Keycloak with empty session caches.
   Affected voters must sign in again; existing refresh/offline tokens no longer name sessions.
   Validate login, refresh, logout and permitted forensic capture before reopening voting access.
4. Record cleanup counts and apply the authority's separate retention procedure to backups and
   replicas. This script cannot erase historical exported or backed-up copies.

The session provider supports the shipped persistent embedded Infinispan configuration. Deployments using a
different session implementation must validate an equivalent redaction boundary before activation.

### Going back to an earlier step

`StepBack` (message-otp-authenticator) runs the previous step of a flow again; the enrollment code
page, identity check and confirmation page offer it. Going back to the form that entered a contact
forgets the live code or one-time link, where it went and everything a code verified (the
`Email verified` note and the verified channel notes), and submitting that form forgets them again.
The resend timer and the wrong-code count are kept: after any Back, the code step's first message
waits for the last send's resend timer, and the page shows the time left. A neutral code page
(reset) and a page whose attempts are used up never offer Back.

A one-time link names the send it came from (`code-id`) and is accepted only while it is that
session's live link. Links sent before this version carry no `code-id` and are refused as stale,
so voters holding one at deployment request a new link. Links last for the code lifetime
(`ttl`), so this affects only sessions in flight during the rollout.


## React login and OTP development

`packages/keycloak-ui` is a Keycloakify workspace with a scoped Sequent
authentication theme, local font assets and Material UI controls. Its Vite server
provides synthetic previews, Storybook and hot
updates on real Keycloak login and message OTP pages.

The Keycloak image ships its themes (`sequent-ui-admin`, `sequent-ui-voting` and
`sequent-ui-architect`, from `themes.json`): a `themes-build` stage of
`packages/Dockerfile.keycloak` builds the workspace and lays the themes out with
`python3 -m scripts.dev.keycloak prepare --runtime built`, the same layout as the
development themes below. Each theme inherits its FreeMarker theme
(`sequent-ui-voting` inherits `sequent.voting-portal`), so the pages not ported to
React keep rendering the FreeMarker ones. A realm or client uses them only when it
selects them as its login theme; the COMELEC janitor template selects
`sequent-ui-voting`, other realms keep the FreeMarker themes. Building the image
needs two extra build contexts, which Compose and the CI workflows pass:

```sh
docker build -f packages/Dockerfile.keycloak \
    --build-context beyond=./beyond --build-context scripts=./scripts packages
```

`python3 -m unittest scripts.dev.test_keycloak_image` checks that the image
installs the themes, that every build passes the `scripts` context and that the
COMELEC template selects the React theme.

Install the workspace dependencies from `packages` with `yarn install
--frozen-lockfile`. Run these commands in the development shell from the repository
root:

```sh
# No Keycloak or database is needed for synthetic previews.
scripts/dev/step-dev keycloak dev
# http://127.0.0.1:5174/?scenario=email-otp&locale=es

# Or interactive stories, with the shared synthetic user and OTP fixtures.
scripts/dev/step-dev keycloak storybook
# http://127.0.0.1:6011
```

The catalog is also selectable with
`scripts/dev/step-dev mode up ui-only --servers storybook-keycloak-ui`.
UI-only forwards port 6011; UI+Keycloak and full mode also forward the development
proxy on port 5174.

The preview selector includes login, a read-only username hint, server-side
validation, email/SMS OTP and one-time-link presentation. Synthetic submissions
are intercepted. They do not authenticate a user. Storybook interaction tests use
`ui-test-kit`, including its network guard and accessibility checks:

```sh
cd packages/keycloak-ui
yarn test:stories
yarn test:story 'Login.stories.tsx' --watch
yarn typecheck && yarn lint && yarn prettify
```

Login retains native form submission and credential autocomplete. The password
visibility control works by keyboard. Message OTP accepts a complete pasted or
autofilled code, labels each digit and supports arrows and Backspace; completing
the code focuses Submit without submitting automatically. Locale changes follow
the server-provided URL, and realm policies determine the available login options.

For authentication UI changes, review focus visibility and order, error
announcements, text/control contrast, a 320 CSS-pixel viewport and enlarged text.
Story and real-authentication tests cover these behaviors alongside automated
accessibility checks. Also test native browser zoom, password-manager assistance
and screen readers on supported platforms; automated checks alone do not establish
WCAG conformance for these pages or the inherited FreeMarker flows.

### Hot updates on a real authentication session

Use a disposable development Keycloak running the Sequent extensions and dummy
message senders. Initialize this checkout's `.devcontainer/.env` and start its
`ui-keycloak` mode first. Point `DOCKER_HOST` at the isolated development daemon;
`keycloak mount` rejects the default host socket. Prepare the two additional
folder themes once, then mount them from the checkout's host path:

```sh
# Development shell; requires Node, Yarn and Java/Maven for the initial theme jar.
scripts/dev/step-dev keycloak prepare

# Host terminal, with this checkout's paths visible to the isolated Docker daemon.
scripts/dev/step-dev keycloak mount --docker-host "$DOCKER_HOST"

# Development shell; use the upstream origin reachable from this shell.
scripts/dev/step-dev keycloak dev --keycloak-url http://127.0.0.1:8090
```

In the disposable client's Keycloak configuration, set its **Login theme**
(`attributes.login_theme`) to `sequent-ui-admin` or `sequent-ui-voting`, and allow a
callback on the Vite origin. Open the OIDC authorization URL through Vite, such as
`http://127.0.0.1:5174/realms/<realm>/protocol/openid-connect/auth?...`, with that
client and callback. Vite proxies Keycloak's realm and resource requests while
preserving the browser origin, cookies and native form actions. The themes are
usable only while this server is running in hot mode. No existing client or realm
is switched by the setup command.

Edits to `src/login/pages/Login.tsx` and `MessageOtpLogin.tsx` use React refresh
without a rebuild or manual reload. Theme FreeMarker, messages and resource edits
trigger an automatic page reload; those reloads can discard unfinished form
input. `context.ftl` changes refresh the small server context bridge and reload
the page. Use `prepare --runtime built` to test a bundled theme without the Vite
runtime; use `prepare --runtime hot --skip-build` to restore hot mode. Regenerate
the initial jar after changing Keycloakify configuration or upgrading it.

The context bridge carries the two login presentation policies, the OTP courier
wire value and an explicit set of server-resolved messages, including realm
localization overrides. It does not expose the realm attribute map. Standard
username/password login, the username-first page (`login-username.ftl`, with
identity-provider buttons) and the custom message OTP page render in React.
Their header keeps the native language selector and the inherited theme's
`systemVersion`/`systemHash` values, with server-resolved labels. `systemVersion`
is the installed release (`APP_RELEASE`, e.g. `v11.0.0-rc.33`, which deployments
set from the installed release's metadata), falling back to `APP_VERSION`;
`systemHash` stays `APP_HASH`, on its own line. The build information wraps on
narrow screens. A Keycloak without these variables in its environment resolves
the property to an empty value (`${env.APP_RELEASE,env.APP_VERSION:}`) and the
header leaves that line out; it never shows an unresolved `${...}` reference.
The registration form (`register.ftl`) and the pages that end an enrollment
(`registration-finish.ftl`, `registration-manual-finish.ftl`,
`registration-rejected-finish.ftl` and `message-finish.ftl`) render in React
too. The form keeps what sequent-theme's template does with the realm's User
Profile: groups, helper texts, option labels, `html-attribute:` annotations,
`default`, `hidden`, `confirm`, `filterSelectAttribute`, `disableAttribute` and
`disableElement`, the password placement (`showPasswordAfterThis`,
`credential-field-position`), the attributes the authenticator hides and the
ones a read-only login hint locks. The telephone widget and the password
strength bar load sequent-theme's own scripts (`intl-tel-input`, `zxcvbn`) from
the inherited theme resources; without them the fields stay plain inputs. In
the voting theme the deferred registration form is step 1 of the enrollment.
It falls back to the original template when it signs voters in (`formMode`
`LOGIN`, with its structured credentials and identity providers), and for
CAPTCHA and terms acceptance.
Profile updates and other pages inherit the original FreeMarker
implementation, including User Profile annotations and telephone widgets. Login
also falls back to the original template for multi-attribute matching, structured
credentials, CAPTCHA, identity-provider buttons, hidden usernames and alternative
login methods. These cases retain their current behavior and support template
auto-reload, but are not React implementations.

### Real authentication and reload verification

The integration suite creates a uniquely named disposable realm from the checked-in
tenant import, adds synthetic clients and a user with a generated password, and
deletes the realm afterward. After import, it configures a per-run random six-digit
OTP on that realm's MessageOTP browser-flow configurations using `test-mode` and
`test-mode-code`. The checked-in realm template remains unchanged. It compares the
React and FreeMarker themes through password and test-mode email OTP, redeemed
authorization codes, incomplete-code rejection, Spanish, realm localization
overrides, profile metadata, login policies and the structured credential fallback.
The evidence identifies OTP verification as test mode. Provider unit tests cover
verification of the generated and stored OTP; this suite does not retrieve codes
from email or logs. It needs an administrator of the disposable development
server. Pass development credentials through the environment without committing
them:

```sh
# Set KEYCLOAK_ADMIN and KEYCLOAK_ADMIN_PASSWORD in this shell.
export KEYCLOAK_UI_URL=http://127.0.0.1:5174
export KEYCLOAK_UI_EVIDENCE_FILE=/absolute/path/to/keycloak-ui-evidence.json
cd packages/keycloak-ui
yarn test:real

# With Vite running: one warm-up plus ten visible edits on each live page.
# Restores the source files even when an assertion fails.
yarn test:hot
```

The hot-update check records browser, runtime and dependency versions, machine
load and per-edit durations in the evidence file. It requires a visible marker,
no document navigation, preserved typed inputs and a completed test-mode OTP
session after the edits. Run it in a dedicated checkout so simultaneous edits
cannot conflict with source restoration. SMS delivery, one-time-link redemption,
CAPTCHA and external identity providers need their own configured integration environments;
synthetic stories cover their presentation only where supplied.

### Election Architect realm

`.devcontainer/keycloak/import/election-architect.json` is the Election Architect
realm: a confidential `election-architect` client for its oauth2-proxy gate, the
client role `access` granted by the group `/architect-access`, and a
`delivery-orchestrator` service account that grants and revokes that group
through the admin API. Its browser flow asks for the email address
(`login-username.ftl`), then sends a message-OTP email code; a conditional step
denies users without the role. A `google` identity provider is included but
disabled; it only links to existing users. The `sequent-ui-architect` theme
(`themes.json`) is the admin theme with the Election Architect header and title.
The realm file keeps `sequent.admin-portal` as its login theme so it imports on
any Keycloak, including images built before the React themes shipped; the
Architect's `npm run dev` and both test suites switch it to `sequent-ui-architect`
when the server has that theme (`keycloak prepare` + `keycloak mount`).
The gate, the Delivery contract and the one-command local loop are documented in
beyond's `packages/election-architect/gateway/README.md`.

```sh
cd packages/keycloak-ui
yarn test:story 'LoginUsername.stories.tsx'
# Real Keycloak with the built themes (prepare --runtime built):
KEYCLOAK_UI_URL=http://127.0.0.1:8090 yarn test:real tests/architect-realm.spec.ts
```

The real test creates a disposable copy of the realm with a random test-mode
code and covers the username-first page, email-code sign-in, a wrong code,
denial without the role, an unknown address and Spanish.

## Tenant realm bootstrap

Realm templates do not contain user passwords, OTPs or other user credentials.
Realm imports remove user credentials while preserving user metadata and configured
client-backed service accounts. New tenants retain their service-account users and
an `admin` account without a password, with the `UPDATE_PASSWORD` required action.
Other human template users, including demonstration API and trustee accounts, are
not seeded into a new tenant.

An operator must initialize each new tenant administrator through the authenticated
Keycloak administration console: select the new tenant realm, open the `admin`
user's Credentials tab and set a temporary password. The administrator then signs
in interactively and chooses their own password. Create actual trustee accounts
through the normal trustee workflow. Service-account client authentication keeps
its configured client secrets and roles. The development stack imports the template
as it is, so its `admin` also starts without a password; `step-dev scenario` and the
backend journeys set the one in `ADMIN_PORTAL_TEST_PASSWORD`.

The template's `api-user` is disabled: it belongs to the admin group and nothing
signs in with it. Enable it only after giving it a password of its own.

The remote deployment configuration script also removes user credentials from its
prepared realm JSON while continuing to generate client secrets. It also generates
`TRUSTEE1_PASSWORD` and `TRUSTEE2_PASSWORD`, and the air-gap bundle's `up`
generates `TRUSTEE1_PASSWORD` to `TRUSTEE3_PASSWORD` on its first run. The
unattended trustee runners sign in with these values, so set each one as the
matching trustee account's password during its first login. Never set a trustee's
password to its username. Updating templates
or configuration files does not rotate existing deployed accounts. For existing
realms, replace passwords for the seeded human accounts or disable unused accounts,
terminate their sessions and inspect their login events. Coordinate changes with
actual trustees before a ceremony. Update both the mounted realm template and the
S3 object referenced by `KEYCLOAK_TENANT_REALM_CONFIG_S3_KEY`; otherwise a later
MinIO configuration run can upload an older template again. No application import
should be used as a substitute for this operator migration.

Run the focused Windmill `realm_user_credentials` and `tenant_bootstrap_admin`
regressions. The source-only configuration regression runs with
`python3 scripts/test_tenant_bootstrap_configuration.py` against an isolated tree
with synthetic accounts and credentials.

## Manual verification links

Windmill requests manual verification QR links from Keycloak over
`KEYCLOAK_URL` and accepts only links on its `KEYCLOAK_PUBLIC_URL` (or
`KEYCLOAK_URL` when unset), including any `/auth` prefix. Keycloak builds the
link and the token issuer from its frontend URL (`KC_HOSTNAME` or the realm
frontend URL). When Keycloak's hostname is dynamic and Windmill reaches it on
an internal URL, set the optional Keycloak server environment variable
`MANUAL_VERIFICATION_KEYCLOAK_PUBLIC_URL` to the same value as Windmill's
`KEYCLOAK_PUBLIC_URL`. It is used only for these links and must be an HTTP(S)
base URL without credentials, query or fragment; an invalid value makes
issuance fail.

## Harvest request authentication

Harvest verifies bearer-token signatures, expiry and issuer before trusting
Hasura authorization claims. The issuer realm must match the token's tenant and
the election-event claim when present. Older event templates may omit that
optional claim; their keys still come from the exact issuer realm. Signing keys are fetched from `KEYCLOAK_URL`
over the configured internal connection and cached for five minutes. Requests
fail authentication when a needed signing key cannot be retrieved, including
while thirty-two key downloads are already in progress.

Harvest requires `KEYCLOAK_URL` and trusts it as an issuer base.
`KEYCLOAK_PUBLIC_URL` is optional and needed when tokens use that public URL as
their issuer. Set `KIOSK_KEYCLOAK_URL` on every environment, whether or not it
uses kiosk voting: Harvest starts without it but rejects tokens from kiosk
logins. Deployments using additional frontend aliases must supply
their exact HTTP(S) base URLs in the comma-separated `HARVEST_JWT_ISSUER_URLS`
setting, including any `/auth` prefix. These URLs select accepted issuers;
key downloads always use the internal `KEYCLOAK_URL`. The checked-in local and
air-gapped configurations explicitly include their localhost issuer aliases.

Before restarting Harvest with this change, verify that every normal and kiosk
login issuer is configured and that Harvest can reach each realm's internal
`protocol/openid-connect/certs` endpoint. Existing Keycloak RS256 access tokens
and Datafix client-credential tokens use the same verification boundary. No
database or realm migration is required.
