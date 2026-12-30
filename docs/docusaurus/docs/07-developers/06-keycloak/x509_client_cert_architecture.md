---
id: x509_client_cert_architecture
title: X.509 Client Certificate Authentication — Architecture
---

<!--
SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>

SPDX-License-Identifier: AGPL-3.0-only
-->

# X.509 Client Certificate Authentication — Architecture

## Overview

This document describes the architecture for mTLS X.509 client certificate
authentication for voters in the Sequent voting platform. The central design
goal is **fully dynamic certificate management**: a tech admin can add or remove
trusted CA certificates through the admin portal UI without touching gitops or
restarting any service.

CA certificates are stored per election event in the database (Postgres, via
Hasura/Harvest). The `UrlTruststoreProvider` Keycloak SPI fetches them at
session time and caches them in memory.

**See also:** [X.509 Dev Tutorial](../10-tutorials/07-x509-voter-certificate-authentication.md) — dev environment setup, testing, and troubleshooting.

---

## Dev vs Production at a Glance

| | Dev (Codespaces) | Production |
|---|---|---|
| TLS termination | Dedicated nginx container (`.devcontainer/keycloak-nginx/`) | Cloudflare edge (orange cloud, mTLS enabled) |
| Client cert forwarded to Keycloak via | `ssl-client-cert` header | `Cf-Tls-Client-Cert` header |
| CA validation at the proxy layer | None — `optional_no_ca`, nginx passes cert raw | Cloudflare validates against its own mTLS truststore |
| Keycloak `trust-proxy-verification` | `false` — Keycloak always re-validates independently | `false` — Keycloak always re-validates independently |
| When Keycloak truststore (DB) changes | Picked up automatically within refresh cycle | Picked up automatically within refresh cycle |
| When Cloudflare truststore changes | Not applicable | Manual update in Cloudflare dashboard required |

---

## End-to-End Authentication Flow

### Production (Cloudflare mTLS)

The `login-mtls-{env}.sequent.vote` subdomain is set to Cloudflare **orange
cloud** with mTLS enabled. Cloudflare terminates the TLS connection (including
the client certificate handshake), validates the cert against its own mTLS
truststore, and forwards the certificate to Keycloak via the
`Cf-Tls-Client-Cert` header.

```mermaid
sequenceDiagram
    participant B as Browser (voter)
    participant VP as Voting Portal
    participant KC as Keycloak (login-{env})
    participant CF as Cloudflare edge<br/>(login-mtls-{env}, orange cloud + mTLS)
    participant KCm as Keycloak (login-mtls-{env})
    participant H as Harvest

    B->>VP: Opens voting-{env}.sequent.vote
    VP->>B: Redirect to Keycloak login
    B->>KC: GET /realms/.../auth
    KC->>B: Login page with "Login with Certificate" button
    B->>CF: Click button — navigate to login-mtls-{env}.sequent.vote
    Note over B,CF: Cloudflare orange cloud — TLS + client cert handshake at edge
    CF->>B: TLS handshake — request client cert
    B->>CF: Present voter client cert
    CF->>CF: Validate cert against Cloudflare mTLS truststore
    CF->>KCm: Forward request + Cf-Tls-Client-Cert header (URL-encoded PEM)
    KCm->>H: UrlTruststoreProvider fetches per-realm CA bundle
    H->>KCm: CA certificates (PEM)
    KCm->>KCm: Re-validate cert chain against CA bundle
    KCm->>B: Issue token — redirect to voting portal
```

Keycloak always re-validates the cert independently via `UrlTruststoreProvider`
(`KC_SPI_X509CERT_LOOKUP_NGINX_TRUST_PROXY_VERIFICATION=false`), regardless of
Cloudflare's result. The Keycloak layer is authoritative.

### Dev environment (Codespaces)

In Codespaces there is no Cloudflare. A dedicated nginx container replicates the
mTLS path: it terminates TLS, optionally requests a client certificate
(`ssl_verify_client optional_no_ca`), and forwards it raw to Keycloak. nginx
does **not** validate the cert against any CA — that is left entirely to
Keycloak via `UrlTruststoreProvider`, matching production behaviour.

```mermaid
flowchart LR
    B[Browser] --> N["nginx mTLS proxy :8443<br/>optional_no_ca — no CA validation<br/>.devcontainer/keycloak-nginx"]
    N --> KC["Keycloak :8090<br/>trust-proxy-verification=false<br/>re-validates via UrlTruststoreProvider"]
```

The nginx config (`.devcontainer/keycloak-nginx/keycloak-mtls.conf.template`) is
specific to Codespaces and is **not deployed to production**.

---

## Infrastructure Components

### Cloudflare mTLS (production)

The `login-mtls-{env}.sequent.vote` subdomain uses Cloudflare **orange cloud**
with mTLS. Cloudflare:

1. Requests a client certificate during the TLS handshake.
2. Validates the cert against the **Cloudflare mTLS truststore** (configured in
   the Cloudflare dashboard under Access → Service Auth → mTLS).
3. Forwards the cert to the origin as the `Cf-Tls-Client-Cert` header
   (URL-encoded PEM).

> **Operational requirement — Cloudflare truststore sync:**
> The Cloudflare mTLS truststore only contains CAs that have been explicitly
> uploaded there. When a tech admin adds or removes a CA via the admin portal,
> the **Cloudflare mTLS truststore must also be updated manually** — otherwise
> Cloudflare will reject voter certs signed by that CA before they ever reach
> Keycloak.
>
> The Keycloak layer (`UrlTruststoreProvider`) is kept in sync automatically
> through its refresh cycle. The Cloudflare layer requires a separate manual
> gitops / dashboard update.

### Keycloak startup flags — production

```yaml
# Dynamic per-realm CA bundle fetched from Harvest
KC_SPI_TRUSTSTORE_PROVIDER: url
KC_SPI_TRUSTSTORE_URL_REFRESH_INTERVAL_SECONDS: "3600"

# "nginx" provider reads the client cert from a configurable HTTP header.
# The name "nginx" is historical — it works for any reverse proxy.
KC_SPI_X509CERT_LOOKUP_PROVIDER: nginx

# Header set by Cloudflare when forwarding the client certificate
KC_SPI_X509CERT_LOOKUP_NGINX_SSL_CLIENT_CERT: Cf-Tls-Client-Cert

# Keycloak always re-validates the cert chain independently using
# UrlTruststoreProvider. Never trust the proxy's verification result.
KC_SPI_X509CERT_LOOKUP_NGINX_TRUST_PROXY_VERIFICATION: "false"

HARVEST_DOMAIN: "harvest:8400"
# To reach harvest over HTTPS, also set HARVEST_INTERNAL_URL and
# HARVEST_TLS_POLICY. See "Harvest endpoint and TLS policy" below.
```

### nginx mTLS proxy (dev only)

The `.devcontainer/keycloak-nginx/` container is for Codespaces only. It uses
`ssl_verify_client optional_no_ca`, which means:

- The client cert is **never forced** — voters without a cert fall through to
  password auth in Keycloak as normal.
- If a cert is presented, nginx forwards it raw without CA validation.
- No CA bundle is needed in the nginx image.

Keycloak is configured with `trust-proxy-verification=false` in dev, so it
re-validates every cert itself via `UrlTruststoreProvider` — the same path as
production.

### UrlTruststoreProvider (Dynamic CA Bundle)

`UrlTruststoreProvider` (`packages/keycloak-extensions/url-truststore-provider/`)
is a custom Keycloak SPI that replaces Keycloak's built-in `file` truststore
provider. It fetches CA certificates per election event realm from Harvest.

#### CA lists

| List | Contents |
|---|---|
| **Event CAs**, one list per event | The CAs imported in that event, fetched from Harvest |
| **Java's CAs**, one list per Keycloak node | The public CAs, plus any file in Keycloak's `conf/truststores` folder |
| **Global file**, optional | The PEM bundle at `KC_SPI_TRUSTSTORE_URL_URL`. Replaces Java's CAs for clients of the truststore SPI |

Keycloak's truststore provider chooses between them. In an election event realm,
`UrlTruststoreProvider` answers:

| Question | Answer |
|---|---|
| Which CAs for a **voter's certificate**? | Only the event CAs. Without any, the certificate is refused |
| Which CAs for an **outgoing connection using the truststore SPI**? | Java's CAs, or the global file when it is set |

Keycloak asks the provider for voter certificates, reCAPTCHA, external identity
providers and the revocation check of digital wallet credentials. SMS, AWS SES
email and the Harvest clients use Java's CAs directly.

#### How the event CAs are loaded

**Per-realm URL:** If the realm name contains `-event-` (format:
`tenant-{UUID}-event-{UUID}`), the provider extracts the election event ID and
fetches:

```
<harvest base URL>/election-event/<eventId>/certificate-authorities/pem
```

Results are cached in-memory keyed by realm ID. These CAs are the only ones
trusted for the event's voter certificates. If the event has no CAs, or the
Harvest fetch fails and nothing is cached yet, every voter certificate is
refused. After a failed fetch, Keycloak logs a warning and tries again on the
next request. Only `PLAINTEXT_ALLOWED` permits both `HARVEST_INTERNAL_URL` and
`HARVEST_DOMAIN` to be absent. In that case event realms trust the explicitly
configured `KC_SPI_TRUSTSTORE_URL_URL` bundle, if any. With `REQUIRE_TLS`,
the provider refuses to start without an HTTPS endpoint, even with a global bundle.

Only the background refresh replaces a cached list, also an empty one. It is off
unless `KC_SPI_TRUSTSTORE_URL_REFRESH_INTERVAL_SECONDS` is set. If a refresh
fails, the cached list stays in use, so a CA that was removed from the event is
trusted until a refresh succeeds.

The event's CAs are never used for outgoing HTTPS. Both the CA fetch
(`URLConnection`) and enrollment (`HttpClient`) validate the Harvest server
against the JVM default truststore. A private Harvest CA must be trusted there.
Setting `KC_SPI_TRUSTSTORE_URL_URL` alone does not establish that trust.

### Harvest endpoint and TLS policy

Every extension that calls harvest resolves its base URL the same way
(`packages/keycloak-extensions/harvest-endpoint/`): the truststore provider,
voter enrollment (`lookup-and-update-user`), manual verification, the sign-in
records of the event listener and the `harvest` message sender.

| Variable | Default | Meaning |
|---|---|---|
| `HARVEST_INTERNAL_URL` | unset | Base URL with scheme, for example `https://harvest:8443`. It may end in a path prefix but must not contain credentials, a query or a fragment. Takes precedence over `HARVEST_DOMAIN`. Use the internal address, not the public one that the portals use. |
| `HARVEST_DOMAIN` | | `host:port` of harvest. Used as `http://<HARVEST_DOMAIN>` when `HARVEST_INTERNAL_URL` is not set. A value that already has a scheme is used as it is. |
| `HARVEST_TLS_POLICY` | `PLAINTEXT_ALLOWED` | `PLAINTEXT_ALLOWED` accepts `http` and `https`. `REQUIRE_TLS` requires an explicit `https` base URL. |

With `REQUIRE_TLS`, a missing or non-HTTPS address prevents startup for the
`url` truststore provider, event listener and Harvest message sender when
enabled. The policy also applies to `--spi-message-sender-harvest-url`.
Enrollment refuses requests when the address fails this check.

To move an existing deployment to TLS: serve harvest over HTTPS (directly or
through a TLS proxy in its pod, on its own port), set `HARVEST_INTERNAL_URL` to the
`https` URL, and then set `HARVEST_TLS_POLICY=REQUIRE_TLS`. A service mesh isn't
enough on its own: Keycloak would still use an `http` address, which
`REQUIRE_TLS` refuses.

### Harvest CA Bundle Storage

CA certificates are stored in Postgres in the `sequent_backend_certificate_authority`
table, scoped per election event. Harvest exposes:

- `GET /election-event/{id}/certificate-authorities/pem` — concatenated PEM
  bundle (used by `UrlTruststoreProvider`)
- GraphQL actions via Hasura (`import_certificate_authority`,
  `delete_certificate_authority`) for the admin portal

Permissions: `ca-read` (view) and `ca-write` (add/remove), scoped by
`election_event_id`. `election-event-cas-tab` to allow showing the CAs import tab.

When the admin portal updates the CA list, Keycloak picks up the change within
the next refresh cycle without restart. **The Cloudflare
truststore is not updated automatically.**

### "Login with Certificate" Identity Provider

Certificate-based login is exposed through a Keycloak Identity Provider (IDP)
that brokers back to the **same realm** over an mTLS-terminating endpoint. The
IDP acts as a self-referential OIDC broker: the authorization URL points to the
same realm but via a different network path (port 8443 in dev) that sits behind
nginx configured for mutual-TLS client certificate extraction.

In the dev container, port 8443 is handled by nginx, which terminates the client
certificate and forwards it to Keycloak. In production the equivalent endpoint is
the mTLS-enabled ingress for that environment.

The IDP alias **must remain `digital-certificates`** — this value is hardcoded in
three places and must stay in sync:

- **Keycloak realm import** — `alias` field in the IDP entry of the realm JSON
  (e.g. `.devcontainer/keycloak/import/tenant-*-event-*.json`)
- **Theme template** — `social-providers.ftl` (shared by `register.ftl` and both
  portals' `login.ftl`) filters the IDP out of the social-providers list when
  `voter-certificate-policy` is not `enabled`:
  ```text
  p.alias != 'digital-certificates'
  ```
- **Rust constant** — `sequent_core::types::keycloak::CERTIFICATES_IDP_ALIAS`
  (`packages/sequent-core/src/types/keycloak.rs`)

The Sequent Keycloak themes render the `digital-certificates` IDP as a
social-provider button only when the realm attribute `voter-certificate-policy`
is set to `enabled`. All other IDPs are always shown. The rule lives in the
shared `social-providers.ftl` macro, so it applies identically on both portals'
login pages and on the registration page in login mode.

### X509CertClassifierAuthenticator

`X509CertClassifierAuthenticator` (`packages/keycloak-extensions/conditional-authenticators/`)
runs first in the X.509 authentication flow. It reads the client certificate
from the configured HTTP header (default: `ssl-client-cert`, URL-encoded PEM),
parses it, and writes one of two auth notes depending on the outcome:

**Happy path — certificate present and parseable:**

| Auth note | Value |
|-----------|-------|
| `cert-type` | Issuer CN extracted from the certificate (e.g. `AC FNMT Usuarios`). Falls back to `none` if the CN cannot be extracted. |

**Error path — certificate absent or unparseable:**

| Auth note | Value |
|-----------|-------|
| `deny-type` | `cert-not-provided` |

The `deny-type` / `cert-not-provided` constants are shared with
`message-otp-authenticator` (`Utils.java`), which defines the full set of deny
codes used across authenticators:

| Constant | Value | Meaning |
|----------|-------|---------|
| `AUTH_NOTE_DENY_TYPE` | `deny-type` | Auth note key written on denial |
| `CERT_NOT_PROVIDED` | `cert-not-provided` | No certificate header, or certificate could not be parsed |
| `USER_NOT_FOUND` | `user-not-found` | Certificate valid but no matching user in the realm |
| `ACCESS_DENIED` | `access-denied` | User found but not authorized |

Downstream conditional sub-flows use `ConditionalAuthNoteAuthenticator` to check
`cert-type` and route to the correct `X509/Validate Username Form` execution for
each CA issuer, enabling multiple certificate types in the same realm.

The authenticators are always configured with `trust-proxy-verification=false`
in both dev and production — Keycloak always re-validates the cert chain
independently via `UrlTruststoreProvider`.

### Client Certificate Header Trust

Keycloak receives the client certificate in a request header, so that header
must only come from the proxy that performed the client certificate TLS
handshake:

- Every other route to Keycloak removes the certificate headers. The
  `login-remote-deployment` nginx server block in
  `.devcontainer/nginx/default.conf.template` clears `ssl-client-cert`,
  `Cf-Tls-Client-Cert` and `Client-Cert`. In production, remove
  `Cf-Tls-Client-Cert` from requests to `login-{env}` and keep the Keycloak
  origin reachable only from the proxies and internal services. The dev
  Keycloak port `8090` is published on `127.0.0.1` only.
- `X509CertClassifierAuthenticator` and `X509UserResolutionAuthenticator`
  (`x509-cert-classifier` and `x509-user-resolution`) accept the
  `cert-header-trust-policy` authenticator config:

| Value | Behaviour |
|-------|-----------|
| `ANY_REQUEST` (default) | The forwarded certificate header is used on every request. Existing realms keep this behaviour. |
| `REQUIRE_PROXY_SECRET` | The forwarded certificate header is used only when the request also carries the `X-Client-Cert-Proxy-Secret` header with the value of the `cert-proxy-secret` config. Otherwise the request is handled as if no certificate was presented. An unrecognised policy value behaves the same way. |

To enable `REQUIRE_PROXY_SECRET`:

1. Generate a random secret.
2. Configure the mTLS proxy to send it on every request it forwards to
   Keycloak, for example
   `proxy_set_header X-Client-Cert-Proxy-Secret "<secret>";` in nginx, or a
   request header transform rule on `login-mtls-{env}` in Cloudflare.
3. In the certificate browser flow, set `cert-header-trust-policy` to
   `REQUIRE_PROXY_SECRET` and `cert-proxy-secret` to the secret on the
   `x509-cert-classifier` execution and on every `x509-user-resolution`
   execution.

---

## Multi-Tenancy Design

Each election event has its own Keycloak realm (`tenant-{UUID}-event-{UUID}`).
`UrlTruststoreProvider` fetches only the CAs for that event's realm, providing
full isolation:

- Adding a CA for election event A only affects voters in event A.
- Removing a CA from event A does not affect event B.

---

## Dynamic Certificate Management Flow

```mermaid
sequenceDiagram
    participant UI as Admin Portal<br/>"Certificate Authorities" tab
    participant Hasura as Hasura
    participant Harvest as Harvest
    participant DB as Postgres DB
    participant CF as Cloudflare<br/>mTLS truststore
    participant KC as Keycloak<br/>UrlTruststoreProvider

    UI->>Hasura: GraphQL mutation (import_certificate_authority)
    Hasura->>Harvest: POST action (ca-write permission check)
    Harvest->>DB: INSERT certificate_authority record
    Note over DB,KC: Within refresh-interval-seconds
    KC->>Harvest: GET /election-event/{id}/certificate-authorities/pem
    Harvest->>DB: SELECT CAs for event
    DB->>Harvest: CA records
    Harvest->>KC: Concatenated PEM bundle
    KC->>KC: Update in-memory cache

    Note over CF: ⚠ Not automatic — manual step required
    UI-->>CF: Operator must also upload the CA to<br/>Cloudflare mTLS truststore
```

No Windmill/PGMQ task, no Keycloak restart, and no gitops PR are needed for
the Keycloak layer. **A manual Cloudflare mTLS truststore update is required
whenever CAs are added or removed.**
