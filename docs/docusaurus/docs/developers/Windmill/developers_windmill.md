---
id: developers_windmill
title: Developers Windmill
---

<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

## Ballot receipt tracker links

Windmill builds receipt tracker links from `VOTING_PORTAL_URL` and the ballot's
authorized tenant, election event, election and ballot ID. Configure an absolute
HTTP(S) base URL without credentials, query parameters or a fragment; a path
prefix and trailing slash are supported. Both portal settings ignore surrounding
whitespace and report their setting name when validation fails.

Harvest marks a receipt as a kiosk receipt when the voter's token was issued to
the `voting-portal-kiosk` client, and passes that to Windmill in the task's
`is_kiosk` argument. A kiosk receipt links to `KIOSK_VOTING_PORTAL_URL` when it
is set, otherwise to `VOTING_PORTAL_URL`, and always adds the `?kiosk` login
flag. Receipts for every other client link to `VOTING_PORTAL_URL`.

The `ballot_tracker_url` request and task fields remain so that current portal
requests and queued tasks stay compatible, but Windmill ignores them. A task
queued without `is_kiosk` gets a normal portal link. Receipt templates still
receive the `ballot_tracker_url` variable as a complete link. Existing deployed
and custom templates need no migration, and all PDF renderer backends receive
the same server-built link. Restart Windmill workers after updating the code or
these URL settings.

## Electoral log queue

Keycloak and Windmill publish electoral log events to
`<ENV_SLUG>_electoral_log_event_queue`. The `electoral_log_batch_dispatcher`
beat task reads them in batches of `DEFAULT_SQL_BATCH_SIZE`, queues a
`process_electoral_log_events_batch` task for each batch and then acknowledges
the batch's events. That task writes the events to their election events'
boards.

Windmill queues its own entries ("internal" events) already signed. One is
stored only if:

- both of its signatures verify, the system one with the election event's
  protocol-manager key;
- it was sent by that key, except a cast vote or cast vote error of an event
  whose voter signing policy is "with signature", which the voter's own key
  sends;
- its statement belongs to the election event the queue entry names, and its
  `user_id` matches the voter pseudonym in the statement.

An event whose board key or electoral log cannot be read is requeued and
retried after 60 seconds, up to 10 times.

These events go to the durable `<ENV_SLUG>_electoral_log_dead_letter_queue`:
internal entries that do not verify, events requeued 10 times, and events whose
requeue fails. Each is an `enqueue_electoral_log_event` task with its requeue
count reset, and the reason in its `x-electoral-log-rejection-reason` header.
Nothing consumes the dead-letter queue: monitor its depth, and once the cause
is fixed, move its messages back to the event queue, for example with a
RabbitMQ shovel.

### Known limits

- Events are acknowledged before they are written. A batch whose processing
  task fails, for example because the Hasura or Keycloak database or immudb
  cannot be reached, is lost. So is an event whose requeue and dead-letter
  publish both fail; Windmill logs `Error dead-lettering electoral log events`
  with their count. release/10.x does not have this limit: it acknowledges each
  event only after it is written.
- The signatures cover the statement only. The `username` and `area_id` of an
  internal entry are stored as queued, unverified. Its `user_id` is checked
  against the signed pseudonym, so a changed username or area shows up against
  the voter's account.
- The sender key of a cast vote sent by the voter's key is not checked against
  the voter's published public key; the system signature is.

# Tally

## Discarded/Auditable Ballots

Discarded Ballots that for some reason are not included in the tally. Possible reasons:

- The voter was disabled.
- The voter was deleted.
- The ballot was cast outside the Voting Period.
- The voter is not authorized for the election of the ballot.
- The voter is not assigned to the area of the ballot.
- The ballot is from a previous revote (only the last vote counts). (Note, this is not counted as a discarded ballot yet).

## Eligible Voters

Eligible voters are voters that can vote. Voters not included here are disabled and deleted voters.

## Report document storage

Generated reports are stored in the private bucket by default, including previews,
manual-verification documents, activity logs, statistical reports, ballot images
and electoral-results reports. Real ballot receipts remain public for voter downloads.
Administrators continue downloading private reports through the authenticated `fetchDocument`
action and its presigned URL. Email delivery attaches the generated file directly.
Explicit public results publications and support materials keep their own upload
behavior.

The public bucket permits anonymous `s3:GetObject` reads only. It does not grant
anonymous listing or uploads. Re-running MinIO configuration replaces the existing
public-bucket policy. S3 buckets provisioned separately need the equivalent policy.

### Existing report objects

Changing the upload policy does not move existing objects. Inventory public report
documents using authenticated administrative access, then copy each non-receipt
report into the private bucket and update its document row to `is_public = false`.
For an event document, the old object key is
`tenant-<tenant-id>/document-<document-id>/<name>` and the private key is
`tenant-<tenant-id>/event-<event-id>/document-<document-id>/<name>`. Verify the private
object and authenticated download before removing the public copy. Include
encrypted `.epdf` files and report previews. Preserve intended public assets and
ballot receipts.

Treat pending manual-verification links contained in previously public files as
exposed. Invalidate those action tokens through the deployment's Keycloak procedure
and re-issue verification documents after migration. Deleting an object alone does
not revoke its token.

Run the configuration regression with
`python3 scripts/test_public_bucket_policy.py`. Report visibility is covered by
Windmill's `document_visibility` unit tests.

# Tenant realm clients

When Windmill creates a tenant realm from the template, it sets these clients:

| Client | Settings |
| --- | --- |
| `admin-portal` | Root URL and home URL `ADMIN_PORTAL_URL`. Valid redirect URIs `<ADMIN_PORTAL_URL>/*`. Web origins and valid post logout redirect URIs `+`. PKCE method `S256`. No valid request URIs. |
| `account-console` | Root URL `${authBaseUrl}`. Valid redirect URIs `/realms/<realm>/account/*`, the realm's own account console. Web origins and valid post logout redirect URIs `+`. PKCE method `S256`. No valid request URIs. |
| `cli-account-admin` | No valid redirect URIs and no web origins. This client is for direct access grants only. |

Set `ADMIN_PORTAL_URL` in Windmill to the admin portal URL, for example
`https://admin.example.com`. Creating a tenant or importing a tenant
configuration fails while it is unset.

The same settings are in the tenant realm template in
`.devcontainer/keycloak/import/`, which Windmill reads from
`KEYCLOAK_TENANT_REALM_CONFIG_PATH`. Deployments that keep their own copy of the tenant realm
template should apply the same settings to it.

Windmill does not change the clients of a realm that already exists. For each
existing `tenant-<id>` realm, apply the settings above to its `admin-portal`,
`account-console` and `cli-account-admin` clients in the Keycloak admin
console, and list every URL that serves the admin portal.
