---
id: developers_voting_portal
title: Developing the Voting Portal
---

## Public ballot lookup

The page at
`/tenant/<tenant>/event/<event>/election/<election>/public-ballot-locator#<ballot-id>`
checks a Ballot ID without a login. It calls Hasura's `public_locate_ballot`
action at the Voting Portal's `HASURA_URL`, with no token, so Hasura runs it as
its unauthorized role (`HASURA_GRAPHQL_UNAUTHORIZED_ROLE`, which must be
`unauthorized`). Hasura forwards the request to harvest inside the deployment;
harvest needs no public address. The Ballot ID travels in the URL fragment and
in the request body, so it is never part of a request path or query.

The page and the receipt links to it are used only when the event's **Public
ballot lookup** policy is enabled. No other setting turns them on.

The page reads the policy from the event's `election_event_config.json` in the
public bucket, which is rewritten only when a ballot publication is generated.
Harvest reads the policy from the database on every request. Enabling the
policy therefore reaches the page only after the next publication, while
disabling it takes effect at once: harvest answers `not-offered`, and the page
says that the check is not available. The Confirmation screen takes the policy
from the published ballot, so its link changes with the page. The printed
receipt is different: windmill reads the policy from the database, so receipts
link to the public URL as soon as the policy is enabled. Publish right after
enabling the policy; until then a receipt's link opens a page that says the
check is not available.

A lookup covers only the election in the link. The page shows the event's name
and, when a ballot is not found, tells voters with several ballots to use the
link of the receipt they want to check. It does not name the election, because
the public configuration holds only the event's data.

### Answers of the public lookup

The action answers with a `status`, `found` or `not-found`, or with an error
whose `extensions.code` says why there is no answer:

| Code              | Meaning                                                            | What the page says         |
| ----------------- | ------------------------------------------------------------------ | -------------------------- |
| `invalid-request` | An identifier in the link is damaged                               | The link is not valid      |
| `not-offered`     | The policy is not enabled, the event is unknown or lookups are off | The check is not available |
| `busy`            | No lookup could start within a second                              | Try again later            |
| `internal-error`  | The database did not answer in time, or harvest failed             | Try again later            |

Harvest sends every one of these errors with a `4xx` status, also its own
failures. For any other status Hasura hides the error from the caller and logs
the whole request, which puts the Ballot ID next to the caller's address.

### Limits on the public lookup

The action takes no credentials, so harvest bounds what it may use:

- Each process runs at most `PUBLIC_BALLOT_LOOKUP_MAX_CONCURRENT` lookups at
  once (default `4`), and never more than a quarter of its database pool, so
  lookups cannot take the connections that casting a vote needs. A pool of
  fewer than 8 connections runs one lookup at a time.
- Further requests wait up to 1 second for their turn, without a database
  connection, and are then refused as `busy`.
- A lookup waits at most 2 seconds for a connection, and its query is cancelled
  after 2 seconds. A connection that stops answering is dropped after 4
  seconds.

Set `PUBLIC_BALLOT_LOOKUP_MAX_CONCURRENT` to `0` and restart harvest to turn
the public lookup off in the whole deployment.

These limits protect the database. They do not tell clients apart, so a single
client can still use up all the lookups and leave everyone else with "try again
later". **Limit unauthenticated requests to Hasura's GraphQL endpoint per client
address** at the proxy or gateway that publishes it. One request can carry many
lookups, as GraphQL aliases or as a batch of operations, so limit the size of
those requests too: the page sends less than 1 KB.

### Logs of the public lookup

Hasura writes no Ballot ID to its logs, except when it gets no answer from
harvest at all, for example while harvest restarts. It then logs an error with
the whole request in `error.internal`, next to the caller's address. Remove that
field where logs are collected. Do not enable Hasura's `query-log`, which
records the variables of every request, nor `HASURA_GRAPHQL_DEV_MODE`, which
shows the same details to the caller.

### Upgrading

Earlier 10.1 release candidates needed an extra deployment setting before any
link pointed to the public page. Now the policy alone decides. Before upgrading
a deployment where an event enabled the policy:

- Generate and publish that event's ballots again, unless they were published
  after the policy was enabled. Otherwise receipts link to a page that says the
  check is not available.
- Deploy Hasura and harvest before the Voting Portal. Until Hasura has the
  action, the page asks visitors to try again later.

## Dedicated kiosk URLs

An environment can expose kiosk voting through separate voting portal and
Keycloak hostnames. Configure these optional settings:

| Setting                   | Used by                               | Example                                          |
| ------------------------- | ------------------------------------- | ------------------------------------------------ |
| `KIOSK_VOTING_PORTAL_URL` | Voting Portal, Admin Portal, Windmill | `https://voting-example-kiosk.sequent.vote`      |
| `KIOSK_KEYCLOAK_URL`      | Voting Portal                         | `https://login-example-kiosk.sequent.vote/auth/` |
| `VOTING_PORTAL_URL`       | Voting Portal                         | `https://voting-example.sequent.vote`            |

When `KIOSK_VOTING_PORTAL_URL` is configured, kiosk links generated by the
Admin Portal use it. A kiosk request made through the normal voting portal is
redirected to the configured kiosk origin while retaining its path, query and
fragment. The `voting-portal-kiosk` Keycloak client also receives this URL as
its root URL and login base URL.

When `KIOSK_KEYCLOAK_URL` is configured, the Voting Portal uses it for kiosk
authentication. Normal voting continues to use `KEYCLOAK_URL`. If either
kiosk setting is absent or empty, the corresponding normal URL is used for
backwards compatibility.

Voters scan the QR code on a kiosk's Confirmation screen with their own phone.
When the event offers the [public ballot lookup](#public-ballot-lookup), that
link must open the normal portal, because a kiosk hostname may accept only
kiosks. Set `VOTING_PORTAL_URL` to the normal portal's address on the Voting
Portal that serves the kiosks. Without it, the QR code links to the hostname the
kiosk uses.

Keycloak must generate frontend URLs from the requested, proxy-controlled
hostname when normal and kiosk login hostnames serve the same realms. Use
dynamic hostname resolution with trusted proxy headers, and restrict the
proxy routes to the declared normal and kiosk hostnames. Client certificate
enforcement, if required, is configured separately at the edge.
