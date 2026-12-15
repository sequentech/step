<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Inspect a replayed election in the real Admin Portal

## What is available now

The replay stops a fresh synthetic Docker project at a verified checkpoint.
The Explorer is a read-only projection, not an authenticated Admin Portal. It
does not forward the separately created project's service ports. The standard
browser overlay already runs the real Admin Portal at `http://localhost:3002`
inside the voting-portal network namespace, with no host ports. The existing
Robot Admin browser can log in there. Do not expose that browser's websocket or
point a user's browser directly at an overlay service.

## The current OIDC and data origins

- The SPA reads `KEYCLOAK_URL`, `HASURA_URL`, `PUBLIC_BUCKET_URL`,
  `DEFAULT_TENANT_ID` and `ONLINE_VOTING_CLIENT_ID` from its
  `global-settings.json`. Its public OAuth client is `admin-portal`, in
  `tenant-<tenant id>`, with PKCE through the existing adapter.
- The browser overlay uses the Docker-only host `http://keycloak:8090/`.
  The isolated Keycloak also advertises this hostname. Pointing a public-facing
  SPA URL at that host breaks browser navigation and token exchange; forwarding
  the host port alone does not change the issuer, forms or discovery URLs.
- The imported synthetic tenant client has root
  `http://127.0.0.1:3002/`, redirect URIs `/*` and
  `http://localhost:3002/*`, and Web Origins `+` (derived from allowed
  redirects). The existing browser runner uses **localhost**, not
  `127.0.0.1`, because deep redirect paths on the latter were refused.
  A Codespaces HTTPS port-forward host is neither approved origin.
- Hasura uses the Compose-only URL `http://graphql-engine:8080/v1/graphql`
  in the overlay. Its JWT config uses the MinIO-held key set at
  `http://minio:9000/public/certs.json` and does not specify an issuer.
  Preserve that key-set dependency and verify the real browser JWT path;
  the proxy must not use a Hasura admin secret. Public asset links use the
  Compose-only MinIO endpoint unless deliberately rewritten for the browser.

## Run the opt-in imported checkpoint proof

In a Docker-capable private workspace with the pinned release test stack:

```sh
scripts/e2e/run.sh --suite rust-plurality --keep --replay-to imported --inspect-admin-replay
```

Only this flag adds the private Admin Portal overlay and uses the browser
probe. It is not available to CI, to other checkpoints, or with a custom
Compose overlay. It uses the known isolated synthetic tenant’s existing OTP
test mode only for the sign-in, restoring the original config even if the
browser check fails. Failures or interruptions tear down this opted-in stack
instead of retaining it. No browser screenshots, IDs, URLs, or auth details
are emitted. A success prints the fixed message that the exact synthetic
event was seen in Admin, separately from the replay's skipped coverage result.

The full check still needs a product-stack run on an approved private Docker
host. Required evidence is a successful tenant login, the real Admin route
for that newly replayed event, the event-specific Data tab, the matching
event name in the live UI, and restored test-tenant OTP settings.

## Smallest proof and optional next step

1. Start the already-authorized, fresh, synthetic replay **with the browser
   overlay and private service networking**. In the in-network browser, use
   the existing test-tenant sign-in helper and mode restoration, then inspect
   the exact produced event at `/sequent_backend_election_event/<event id>`.
   Prove the native Admin UI displays the council event and the checkpoint
   (published/open at `open`, or real candidate totals at `tally`). Compare
   against persisted state already verified by the replay, not the Explorer's
   synthetic projection. Keep the active run ID or event locator in private
   local state only; use a sanitized assertion rather than auth traces or
   session-bearing screenshots. This proves actual UI inspection in the
   private workspace but is not an interactive user link.
2. A clickable Admin link needs a separate opt-in, single-origin gateway
   forwarded privately from the Codespace. Start it only for the synthetic
   retained project, bind it to loopback, and use the one exact Codespaces HTTPS
   hostname derived from the Codespace name, forwarding domain and dedicated
   port. Do not change the normal devcontainer's `forwardPorts`, any standing
   OAuth registrations, or the Explorer's read-only routes.
3. At that single origin, serve Admin and route only the tenant's browser
   sign-in/discovery/OIDC paths and Hasura GraphQL to the isolated services.
   Do not route the Keycloak admin API/console, raw database/Hasura console,
   MinIO console, or the Playwright websocket. If needed, route allowlisted
   public asset paths only. Rewrite the SPA config, set an external Keycloak
   frontend URL (including the prefix if used) in the disposable overlay, and
   verify its advertised browser endpoints/forms and internal backchannel
   both work. Register only the exact HTTPS origin and initial/exact event
   redirect URI for this disposable fixture. Never accept an arbitrary
   redirect requested by the client, IMDS-like service forwarding, wildcard
   origins, or authentication material in the URL/report.
4. Use a synthetic user with only the permissions needed to read that event.
   Keep normal Keycloak authentication intact and no persistent browser
   session. With an approved private Codespace, confirm that a signed-in owner
   can open the event route, an unauthorized session cannot reach the
   forwarded Admin page, and the Admin frontend really loads state with the
   authenticated session. Remove the gateway and fixture together on teardown.

A local browser lane pass, a working Explorer HTTPS URL, or a mocked reverse
proxy is **not** proof of the last step. An existing authorized Codespace and
a Docker-capable isolated replay are needed before enabling a clickable link.

## Local authoring comparisons (not retained replay)

Use `scripts/e2e/run.sh --suite rust-admin-forms --admin-case admin-event-1`
to exercise one field, or omit the case to run the 31 tenant, event, election, candidate, area and
contest comparisons. Each case imports a new synthetic event, edits one field
in the real Admin Portal, navigates away and reopens it, checks persistence,
then checks the published ballot style (area description is stored only). Tenant cases save and restore both settings and annotations, checking the original values after restoration. This mode rejects CI, retained stacks
and external overlays. Unlike the read-only replay, it edits the disposable
fixture. Local DOM checks alone are not live parity evidence; the existing
Robot coverage gate and screenshots remain required.
