<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Protected configuration-package unwrap

The Admin Portal explicitly requests V2 staging from `get_upload_url` and
uploads the original `.ezip` unchanged. The same upload response includes a
public P‑256 recipient for exactly that staging document. The portal seals the
password and optional expected inner digest to that recipient as a compact JWE
(`ECDH-ES`, `A256GCM`) and sends **only the document ID and ciphertext** to the
synchronous `unwrap_configuration_package` Hasura action.

Hasura forwards the caller's bearer and the ciphertext to Harvest on the
internal network. This is not an HTTP redirect. Harvest verifies the JWT,
every required import permission, the tenant, and the original staging owner
before reading even the encrypted private key. The key is bound to the tenant,
document, owner and one-hour expiry, and it resides only in the untracked
staging table encrypted using the site's existing vault master secret.
Any Harvest replica with the installation's existing vault can use it. No
new key provisioner, sticky session or cloud dependency is needed.

Harvest publishes the staged signed ZIP and the messaging-credentials vault
entry in one transaction. Success consumes the temporary key in that
transaction; a wrong password, digest mismatch or failed publication does
not consume it. Windmill's existing staged-credentials sweeper also clears
expired keys. The transport marker remains, so expiry does not turn a sealed
upload into a legacy plaintext upload. A pending sealed upload also has
no legacy owner slot; even a pre-upgrade Harvest refuses its direct
route. The verified owner is restored for the unchanged Preview and Apply
checks when the signed ZIP is published.

## Transport and observability

Use the installation's configured HTTPS GraphQL endpoint (loopback HTTP is
also allowed for local development). The public key comes from the trusted
installation's authenticated staging response. This prevents accidental
plaintext exposure in GraphQL request variables and Hasura diagnostics; it
does not assume that a malicious gateway can be trusted with key distribution.
Keep the internal Harvest webhook off the browser ingress. Existing HTTP
status logging is unchanged. Continue to avoid recording full request bodies
and authentication headers.

Hasura 2.33.1 can include the Action body in default HTTP error diagnostics
on upstream connection failure, even when query logging is off. This is why
the transfer is sealed before GraphQL:
[webhook exception details](https://github.com/hasura/graphql-engine/blob/v2.33.1/server/src-lib/Hasura/GraphQL/Execute/Action.hs#L623-L629),
[HTTP log context](https://github.com/hasura/graphql-engine/blob/v2.33.1/server/src-lib/Hasura/Server/Logging.hs#L581-L589)
and [error serialization](https://github.com/hasura/graphql-engine/blob/v2.33.1/server/lib/hasura-base/src/Hasura/Base/Error.hs#L193-L209).

## Rollout order

1. Start the new **Hasura** image and let its CLI-migrations entrypoint apply
   the schema and metadata. Verify the staging columns and the GraphQL action
   are ready. The normal baked Hasura image does this on startup; a Step PR
   merge alone does not deploy the image.
2. Complete the **Harvest** and **Windmill** upgrade. Even the new legacy
   handler reads the new staging columns, so do not roll it before the
   migration is applied.
3. Serve the new **Admin Portal** only after the Harvest webhook is ready.
   Older portals continue to use the existing first-party route for legacy
   staging. Ordinary ZIPs do not request keys.

If the release would update all services together, use readiness-gated
GitOps sync waves or stage the rollouts in that order. Do not infer the
sequence from one image-tag bump. There is no automatic plaintext fallback.
Before rolling back the database migration, clear pending sealed staging
documents; the migration refuses to drop the marker while any remain.
