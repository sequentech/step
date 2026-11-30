<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Protected configuration-package unwrap

The Admin Portal uploads the original V2 `.ezip` to protected staging. It then
makes one authenticated, synchronous `unwrap_configuration_package` mutation
at the installation's regular Hasura endpoint. Hasura forwards the bearer
and the input to Harvest on the internal network. This is not an HTTP
redirect. Harvest verifies the JWT independently and enforces the same tenant,
permission, staging-owner and one-time unwrap checks as before. It returns
just the digest of the staged signed ZIP or a fixed failure category. Preview
and Apply still verify the original signature and their own requirements.

## Rollout blocker: transfer password in failure diagnostics

The password is plaintext to Hasura and the internal Action handler. Never
capture GraphQL variables, webhook bodies, or this request in tracing, proxy
body logging, replays, or client monitoring. Disabling the dedicated
request/body logging types and developer mode is necessary, but **not
sufficient** on Hasura 2.33.1: a webhook timeout, connection failure or
unexpected response puts Action request information in the HTTP error log.
This can include the password even when ordinary HTTP traffic never logs a
body:

- [Action webhook assembles internal diagnostics](https://github.com/hasura/graphql-engine/blob/v2.33.1/server/src-lib/Hasura/GraphQL/Execute/Action.hs#L623-L629)
- [HTTP errors serialize the error object](https://github.com/hasura/graphql-engine/blob/v2.33.1/server/src-lib/Hasura/Server/Logging.hs#L581-L589)
- [Error object's JSON includes the internal diagnostics](https://github.com/hasura/graphql-engine/blob/v2.33.1/server/lib/hasura-base/src/Hasura/Base/Error.hs#L193-L209)

Do not roll out this plaintext-input implementation under default Hasura
settings. Require either proven redaction of Action error diagnostics,
including telemetry and logs, or encryption of the transfer password to a
Harvest-only key before it enters GraphQL. Use a dummy password to verify the
failure as well as the success path in an isolated receiver before any rollout.
The existing deployment's HTTP status telemetry is intentionally unchanged.

Use HTTPS, or loopback HTTP for local deployments. Keep the Harvest webhook
internal; publishing it in a browser ingress is unnecessary. For a rolling
upgrade, deploy Harvest and apply Hasura metadata before serving the new Admin
Portal. The older portal can continue using its existing first-party route.
There is no automatic fallback that resends a transfer password.
