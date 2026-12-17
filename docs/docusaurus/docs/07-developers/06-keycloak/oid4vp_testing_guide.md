---
id: oid4vp_testing_guide
title: OID4VP Testing Guide
---

<!--
SPDX-FileCopyrightText: 2025 Sequent Tech <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

# OID4VP Testing Guide

This guide covers how to test the [keycloak-extension-oid4vp](https://github.com/ba-itsys/keycloak-extension-oid4vp)
(v0.19.0) that is bundled into the Keycloak image via `packages/Dockerfile.keycloak`.

> **Note:** Keep Keycloak's own experimental `oid4vc-vp` feature disabled. It ships an identity
> provider and mappers under the same provider ids as this extension.

---

## Step 1 — Set Up the Local Wallet

The [oid4vc-dev](https://github.com/dominikschlosser/oid4vc-dev) project ships `eudi`, a
lightweight browser-based wallet with sample PID credentials, suitable for local OID4VP testing
without a real mobile wallet. The commands below were checked with v3.14.0.

Run all wallet commands from a **dev container terminal** (VS Code integrated terminal).

### Install the wallet

The wallet is not bundled in the dev container — install it once with:

```bash
ARCH=$(uname -m); OS=$(uname -s | tr '[:upper:]' '[:lower:]')
case "$ARCH" in x86_64) ARCH="amd64" ;; aarch64|arm64) ARCH="arm64" ;; esac
VERSION=v3.14.0
sudo curl -fsSL -o /usr/local/bin/eudi \
  "https://github.com/dominikschlosser/oid4vc-dev/releases/download/${VERSION}/eudi-${VERSION}-${OS}-${ARCH}"
sudo chmod +x /usr/local/bin/eudi
eudi version
```

### Bridge port 8090 to Keycloak

Inside the dev container, `localhost:8090` is the container's own loopback — it does not reach
Keycloak. Use `socat` to forward it:

```bash
socat TCP-LISTEN:8090,fork,reuseaddr TCP:keycloak:8090
```

Leave this running in its own terminal tab.

### Start the wallet

```bash
eudi wallet serve --pid --auto-accept --port 8085 --listen 0.0.0.0 \
  --base-url http://devcontainer:8085
```

- `--pid` generates the sample PID credentials on startup.
- `--auto-accept` presents the credential without asking. Keep it: after a manual approval, v3.14.0
  opens the one-time login link twice, and about half of the logins end with "This login link is not
  valid".
- `--listen` and `--base-url` let the Keycloak container reach the wallet.
- The wallet also serves HTTPS on the next port (8086), so don't use port 8089: it would clash with
  the bridge on 8090.

VS Code detects port 8085 and offers to forward it — accept, so the wallet UI is accessible from
your browser at **http://localhost:8085**.

### Trust the wallet's certificate in Keycloak

Keycloak checks whether the presented credential was revoked. The wallet publishes that status over
HTTPS with its own certificate, so add it to Keycloak's truststore. The dev container's default,
`KC_SPI_TRUSTSTORE_PROVIDER=url`, can ignore that truststore in election event realms, so switch to
`file` first:

```bash
cd /workspaces/step/.devcontainer
KC_SPI_TRUSTSTORE_PROVIDER=file docker compose up -d --no-deps keycloak
eudi wallet tls-cert --base-url http://devcontainer:8085 --out /tmp/wallet-tls.pem
docker compose cp /tmp/wallet-tls.pem keycloak:/opt/keycloak/conf/truststores/
docker compose restart keycloak
```

Repeat this when the Keycloak container is recreated. Without it, every wallet login ends with
"The credential could not be checked right now."

Voter certificate logins need the `url` setting. To go back to it after testing the wallet:

```bash
cd /workspaces/step/.devcontainer
docker compose up -d --no-deps keycloak
```

---

## Step 2 — Configure the Keycloak Realm

Go to **http://localhost:8090** → Admin Console (admin/admin) → pick your target realm.

### Trust list provider

The list of trusted credential issuers is a provider of its own. Navigate to **Identity Providers →
Add provider → ETSI Trust List**:

| Field | Value |
|---|---|
| **Alias** | `wallet-trust-list` |
| **Client ID** and **Client Secret** | `unused` (the form requires a value, the provider ignores it) |
| **Trust List URL** | `http://devcontainer:8085/api/trustlists/pid` |
| **Trust List Signing Certificate (PEM)** | *(leave empty — acceptable for local testing only)* |

After saving, check that **Hide on login page** is on, which is the default.

> Keycloak cannot use `localhost` to reach the wallet (that resolves to Keycloak's own loopback).
> `/api/trustlists` (without `/pid`) returns an index, not the trust list itself — the `/pid` suffix
> is required.

### OID4VP provider

Navigate to **Identity Providers → Add provider → OID4VP (Wallet Login)**:

| Field | Value |
|---|---|
| **Alias** | `oid4vp` |
| **Client ID Scheme** | `plain` |
| **Trust Material Identity Providers** | `wallet-trust-list` |
| **Principal Attributes** | `sdjwt_urn_eudi_pid_1:personal_administrative_number` |

Leave the other fields at their defaults.

> **Principal Attributes** names the claim that identifies the voter, as `<credential id>:<claim>`.
> The credential id is the mapper's **Credential ID** or, when that is empty, one derived from the
> format and credential type: `urn:eudi:pid:1` becomes `sdjwt_urn_eudi_pid_1`. When the field is
> empty, every login gets a random identifier and never matches a voter.

> `plain` is for local testing. Real wallets expect `x509_hash` or `x509_san_dns`, which need a
> verifier certificate in **X.509 Certificate (PEM)**.

### Mappers

Go to the **Mappers** tab on the OID4VP provider page and click **Add mapper**:

| Field | Value |
|---|---|
| **Name** | `personal_administrative_number` |
| **Mapper type** | `SD-JWT Attribute Importer` |
| **Claim** | `personal_administrative_number` |
| **Credential Type** | `urn:eudi:pid:1` |
| **User Attribute Name** | `personal_administrative_number` |

The mapper serves a dual purpose: it maps the credential claim onto a Keycloak user attribute
**and** defines what the wallet is asked for. At least one mapper with a credential type is
required.

> **Credential Type values** — `urn:eudi:pid:1` is the type of the sample PID in SD-JWT format. Do
> not confuse it with `eu.europa.ec.eudi.pid.1`, its type in mDoc format, which needs the
> `mDoc Attribute Importer` mapper.

> The sample PID does not contain a `sub` claim. Its stable unique identifier is
> `personal_administrative_number` (e.g. `123456782`), which corresponds to a national ID number.
> You can inspect all available claims in `~/.eudi-dev/wallet/wallet.json` under
> `credentials[0].claims`.

### Matching the credential to a Keycloak user

1. **Create the user attribute in Keycloak** — go to **Realm Settings → User Profile
   → Create attribute** and add `personal_administrative_number`.

2. **Find the credential value** — note the `personal_administrative_number` from
   `wallet.json` (e.g. `123456782`).

3. **Create a new voter** — in the **Admin portal**, add a voter with that value as the
   **username**.

4. On the first login via the wallet, Keycloak finds the voter by that username and links the
   wallet identity to them.

---

## Step 3 — Wire the Authentication Flow

Unlike the `digital-certificates` IDP (which uses a self-federation trick to
switch to a mutual-TLS port), the OID4VP IDP communicates via HTTP callbacks and
does not need a separate client. The `voting-portal` client already uses the
default browser flow, which includes an `identity-provider-redirector` step —
this is what surfaces IDP buttons on the login page. The OID4VP button will appear
there automatically once the IDP is enabled.

What does need wiring is the **first broker login flow** — the flow Keycloak runs
after the wallet authentication succeeds, to link the wallet identity to an
existing voter.

### Create the first broker login flow

Go to **Authentication → Flows → Create flow** and create a new top-level flow
named `oid4vp-first-login-flow`. Add two steps in order:

| Step | Authenticator | Requirement |
|---|---|---|
| 1 | `Detect existing broker user` (`idp-detect-existing-broker-user`) | REQUIRED |
| 2 | `Automatically set existing user` (`idp-auto-link`) | REQUIRED |

Step 1 looks up the Keycloak user whose username is the value from the wallet credential. Step 2
links that user's account to the wallet identity so future logins are recognised automatically. A
wallet that matches no voter is refused, and no user is created.

### Assign the flow to the OID4VP IdP

Back on the OID4VP Identity Provider config page, set:

| Field | Value |
|---|---|
| **First login flow override** | `oid4vp-first-login-flow` |

### Control button visibility in login.ftl

The voting portal login template
(`keycloak-extensions/sequent-theme/src/main/resources/theme/sequent.voting-portal/login/login.ftl`)
already filters `social.providers`. Following the same pattern as
`digital-certificates` (controlled by the `voter-certificate-policy` realm
attribute), add a filter for the OID4VP button keyed on a new realm attribute
(e.g. `voter-oid4vp-policy`). Until then the button will appear unconditionally.

---

## Step 4 — Test the Flow

1. Open the election event's login page in the voting portal:
   `http://localhost:3000/tenant/<tenant id>/event/<election event id>/login`. Use `localhost`:
   Keycloak refuses `127.0.0.1` with "Invalid parameter: redirect_uri".

2. You should see an OID4VP button on the login page alongside the existing
   identity providers.

3. Click the OID4VP button. A QR code, an **"Open Wallet App"** button and the time left to use
   them appear.

4. **Right-click the "Open Wallet App" button → Copy link address** to get the
   full `openid4vp://?client_id=...&request_uri=...` URL.

5. Open the wallet UI at **http://localhost:8085** in the same browser, paste the URL into the field
   at the top and click **Process**. The voting portal opens with the voter logged in.

6. When the time runs out, the login page offers a new link and QR code.
