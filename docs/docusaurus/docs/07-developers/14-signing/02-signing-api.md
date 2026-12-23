---
id: signing_api
title: Signing API Contract
sidebar_label: API contract
---

<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

The Admin Portal reaches the signing routes through Hasura actions, which forward their
input to Harvest and its JSON answer back. Every action takes `election_event_id` or a
`request_id`; the tenant comes from the token. This page is the contract; the portal
mirrors it in `packages/admin-portal/src/lib/signing/api.ts` (the widget),
`src/queries/SigningSettings.ts` (the Signatures tab) and `src/lib/signing/types.ts`, and
the Rust side in `sequent_core::signing` and the Harvest route types. A change starts here
and is mirrored in all of them.

## Errors

Every signing route answers errors as
`{"message": "…", "extensions": {"code": "<code>", "check": "<check id>"?, "status": "<request status>"?, "reason": "…"?}}`.
Hasura forwards `message` and `extensions`; the portal classifies on `extensions.code` and
falls back to the HTTP status.

| Code | HTTP | When |
|---|---|---|
| `signing-refused` | 422 | A certificate or signature check failed; `check` is its id. |
| `already-signed` | 422 | This user, certificate, key or holder already signed the request. |
| `request-closed` | 409 | The request isn't waiting (`status` says what it is) or it expired. |
| `stale-revision` | 409 | PDF: the prepared revision no longer extends the latest signed one. The only case that makes the client prepare again. |
| `conflict` | 409 | A stale `expected_revision` (rules, checks), a certificate already registered, or another certificate preparing the same PDF revision. |
| `locked-down` | 409 | A rule edit on a locked-down election event. |
| `signing-required` | 409 | The change needs signatures: start its signing request. A transmission send answers it, with `status`, while the Transmit results rule needs signatures and the package's request hasn't run. |
| `signatures-short` | 409 | A transmission package sent without a signing request has fewer uploaded signatures than its threshold. |
| `forbidden` | 403 | A missing permission, a Post outside the user's labels, or a requester the rule doesn't allow. |
| `not-found` | 404 | An unknown request, rule, issuer, certificate, user or Post. |
| `invalid` | 400 | Bad input, such as more signatures than any Post can give. `reason` is `document` (no document to sign, or a signature of the wrong kind), `document-fields` (the PDF's empty fields don't match the request's signatures) or `fresh-login` (a server-held key signs only right after a step-up sign-in with the second factor, `acr` `gold-mfa`). |
| `unauthorized`, `internal` | 401, 500 | As usual. |

Check ids, in display order: `trusted-issuer`, `valid-now`, `signing-key-usage`,
`not-revoked`, `registered`, `registered-to-other`, `already-signed`, `post-binding`,
`signature`.

## Widget actions

| Action | Route | Input | Output | Permission |
|---|---|---|---|---|
| `signingGetRequest` | `POST /signing-requests/get` | `request_id` | `{panel}` (below) | The requester, `sign-<action>` or `signing-requests-read` |
| `signingCheckCertificate` | `POST /signing-requests/<id>/check-certificate` | `request_id`, `chain_pem[]` (leaf first) | `{checks: [{id, ok, detail}], certificate, registration, revocation_status}` | `sign-<action>` |
| `signingPdfPrepare` | `POST /signing-requests/pdf-prepare` | `request_id`, `chain_pem[]` | `{revision, digest_b64, signing_time}` | `sign-<action>` |
| `signingApprove` | `POST /signing-requests/approve` | `request_id`, `chain_pem[]`, `algorithm`, `payload_signature_b64`, `document_signature_b64?`, `pdf_cms_b64?`, `revision?` | `{status, count, required}` | `sign-<action>` |
| `signingServerHeldSigning` | `POST /signing-requests/server-held-signing` | none | `{availability}`: `available` or `not-configured` | Signed in to the tenant |
| `signingApproveServerHeld` | `POST /signing-requests/approve-server-held` | `request_id` | `{status, count, required}` | `sign-<action>`, with a step-up sign-in with the second factor (`acr` `gold-mfa`, gold's level) at most five minutes old |
| `signingOpenFailure` | `POST /signing-requests/open-failures` | `request_id`, `file_name`, `reason` (`wrong-password`, `unreadable`, `no-key`) | `{request_id}` | `sign-<action>` |
| `signingHandover` | `POST /signing-requests/handover` | `request_id` | `{request_id}` | `sign-<action>` or the requester |
| `signingCancel` | `POST /signing-requests/cancel` | `request_id`, `reason?` | `{request_id}` | The requester or `signing-requests-cancel` |
| `signingArchive` | `POST /signing-requests/archive` | `election_event_id`, `request_id`, `change` (`archive` or `unarchive`) | `{request_id, outcome}` (`changed` or `unchanged`) | `signing-requests-cancel`, reaching the request's Post; only an executed, cancelled, expired or failed request is archived, with one audit entry per change |

`detail` per check: `trusted-issuer`, the anchor's name; `not-revoked`, the last good list
download (RFC 3339); `registered`, the registration date, or null on first use;
`registered-to-other`, the other person's display name.

`signingApproveServerHeld` signs with the signer's server-held key instead of a certificate
file. Harvest keeps each member's key as the signing service hands it out, wrapped, and makes
it with the member's first such signature; the service signs the canonical payload, and
Harvest checks the signature against the member's public key before recording it. The
approval has `member_key_id`, and its `SigningRequestSigned` entry carries
`server_held_key.spki_sha256`, the signature and `auth_time`. Harvest reaches the
service with `SIGNING_HSM_URL`, `SIGNING_HSM_CA`, `SIGNING_HSM_CLIENT_CERT` and
`SIGNING_HSM_CLIENT_KEY`; with no URL, `signingServerHeldSigning` answers `not-configured` and
`signingApproveServerHeld` is `forbidden`.

For a PDF, the canonical payload names the held PDF's SHA-256 (`document_sha256`).
Harvest checks that hash, then the same member key also signs the detached CMS attributes
for the next incremental PDF revision (purpose `step-signing-document`). This signature
is the approval's `document_signature`, while the CMS and staff certificate are embedded
in the PDF. Release verifies the recorded approvals and embedded revisions, and checks that
each approval's certificate, by its fingerprint, and its chain are its member key's
(`certificate-mismatch` otherwise). It reports `pdf_signatures_embedded: true` and the
signed revision's SHA-256 only for the final PDF.
Historical approvals that signed only the held report's hash remain separately recorded;
their released PDFs are not labeled as embedded-signed PDFs, and an unfinished historical
request must be regenerated to take new approvals. A PDF does not mix uploaded-certificate
approvals with server-held ones. The intermediate signed PDFs are private to the signing
service; the download serves the released document with its usual protections. On a
rolling upgrade, update and drain old Windmill release workers before enabling PDF
approvals in the new Harvest, so no old worker can release a new request's unsigned base.

For a transmission, the payload names the EML's
SHA-256 (`eml_sha256`), and the key also signs the EML bytes (purpose
`step-signing-document`): that signature is the approval's `document_signature`, as on the
certificate path, and the `SigningRequestSigned` entry's `document_signature.signature`.
Each EML signature is detached, so a transmission's members may mix certificate files and
server-held keys, unlike a PDF.
With the Post's transmission configuration, a member outside it, or one it pins another
certificate to (one their key doesn't have yet included), is `signing-refused` with check
`registered`, before the signing service is asked anything. A member key disabled with
`signingDisableMemberKey` (below) signs nothing (`signing-refused`, check `not-revoked`), and
disabling it cancels the waiting requests it signed (`certificate-revoked`); a member with no
key is `not-found`, and a key already disabled a `conflict`.

A document signature carries the key's staff certificate. At the member's first one, Harvest
has the tenant's issuer key in the signing service (`staff-ca/<tenant>`, purpose
`staff-certificate`) certify the key: the subject's `serialNumber` is the member's user id
and its commonName their name, valid for at most 1825 days, and the request carries the
member's step-up token (`official_token`), which the service checks names that member, the
tenant and one of its trustees. The token comes from the step-up sign-in, which asks for
the `trustee-keys` scope; the service takes each token once. The issuer's own certificate is
self-signed, made once per tenant and issuer key version, and kept. The key keeps its
certificate (`signing_member_key.certificate_pem`, `certificate_chain_pem`,
`certificate_fingerprint_sha256`), and each document approval has its `certificate_pem`,
`chain_pem` (the certificate, then the issuer's) and `fingerprint_sha256`; the entry adds
`server_held_key.certificate_fingerprint_sha256`. A member whose token names no trustee is
`signing-refused` with check `trusted-issuer` before the signing service is asked anything,
and a certificate that doesn't verify under the issuer key, or doesn't certify the member's
key for their user id, is not kept (`signing-refused`, check `signature`). Approvals of
actions without a document carry no certificate. The key's status is its certificate's: a
disabled key's certificate is no longer valid.

`signingPdfPrepare` gives the same answer again for the same signer, certificate and latest
revision; another certificate on the same revision within a few seconds is a `conflict`.
Its refusals are logged like the approve step's.

### The panel

`signingGetRequest` answers:

- the request: `id`, `action`, `status`, `code`, `required`, `count`, `expires_at`,
  `election_id`, `area_id`, `trustee_id`, `subject`, `canonical_payload` (the exact bytes as
  a string), `payload_sha256`, `document_sha256`, `requested_by`, `requested_by_name`,
  `cancel_reason`;
- the rule snapshot;
- `signers`: `[{user_id, username, display_name, title, is_you, status: signed | not-signed, signed_at?, certificate_cn?}]`; a server-held signature of a document has its key certificate's `certificate_cn`;
- `document_url`: a short-lived link to the request's own document, the one whose hash the
  payload names (a PDF's base revision with its empty fields, or a transmission's EML). The
  widget downloads it and checks the hash;
- `document_revision` (PDF only): `{revision, sha256, signed_count, url}`, the document as it
  stands, for viewing only;
- optional `election_name`, `area_name`, `document_name`, `details: [{key, label?, value}]`;
- `time_zone`: the event's primary timezone (`presentation.timezones`, `UTC` when it names
  none), the zone the signature appearance prints.

The widget shows values from the parsed canonical payload and refuses mismatches, so the
backend must satisfy:

- `details[].key` is a field of the payload's subject, and `value` its display form
  (strings as they are, numbers as text, arrays joined with ", ");
- a PDF action's subject carries `document_sha256`, and a transmission's `eml_sha256`, equal
  to `request.document_sha256`;
- the payload is canonical with domain `step-signing/v1`, and its request id, code, action,
  tenant, event, `election_id` and `area_id` equal the request's.

## Settings actions

| Action | Route | Input | Output | Permission |
|---|---|---|---|---|
| `signingPutRule` | `POST /signing-rules/put` | `action`, `requirement`, `signatures`, `requester_signing`, `expires_minutes` (null = no limit), `expected_revision`, `roles?: {add: [group id], remove: [group id]}` | `{revision, cancelled: [uuid], rule, short_posts, applies?, outcome_changes}` (`applies`: `tightens`, `loosens` or `tightens-and-loosens` for an Open/Close voting rule whose need for signatures changed; `outcome_changes`: `[{scheduled_event_id, election_id, before, after}]`) | `signing-rules-write`; with `roles`, also `role-read` and `role-write` |
| `signingRuleCapacity` | `POST /signing-rules/capacity` | `action`, `signatures?` | `{max, posts, posts_short, roles: [{id, name, path}], waiting, config_version}` (`posts` entries are `{election_id, name, count}`) | `signing-rules-read` |
| `signingEventInfo` | `POST /signing-event-info` | `election_event_id` | `{time_zone, titles: {user_id: title}}`; `titles` is empty without `signing-certificates-read` | any of `signing-rules-read`, `signing-certificates-read`, `signing-requests-read` or a `sign-<action>` |
| `signingHeldReportRequests` | `POST /signing-reports/requests` | `election_event_id` | `{requests: [{request_id, code, report_type, election_id, area_id, report_id, results_event_id, tally_session_id, results_document_id, status, transmission_package?}]}` | `signing-requests-read`, either report-sign permission, `report-read`, `miru-create` or `miru-send`; returns only requests the caller may open in their labelled Posts |
| `signingExportRequests` | `POST /signing-requests/export` | `filters?` | `{document_id, sha256, rows}` (a CSV document, downloaded like other documents) | `signing-requests-export` |
| `signingImportIssuers` | `POST /signing-issuers` | `pem?` or `der_base64?` | `{imported, skipped, errors}` | `signing-issuers-write` |
| `signingDeleteIssuer` | `DELETE /signing-issuers/<id>` | `issuer_id` | `{issuer_id}` | `signing-issuers-write` |
| `signingPutChecks` | `PUT /signing-checks` | `revocation_check`, `crl_unavailable`, `registration`, `post_binding`, `expected_revision` | `{revision}` | `signing-checks-write` |
| `signingRegisterCertificate` | `POST /staff-certificates` | `user_id`, `election_id?`, `pem`, `linked_to?` | `{certificate_id}`; a `registered-to-other` refusal adds `extensions.user_id` and `display_name`, so the UI can offer the link | `signing-certificates-register` |
| `signingRevokeCertificate` | `POST /staff-certificates/<id>/revoke` | `certificate_id`, `reason` | `{certificate_id}` | `signing-certificates-revoke` |
| `signingDisableMemberKey` | `POST /signing-member-keys/disable` | `user_id`, `reason` | `{member_key_id, cancelled_request_ids}` | `signing-certificates-revoke` |

The tab reads the tables through Hasura selects with `x-hasura-role` set to the sub-tab's
read permission; the tables carry display names written at write time (`updated_by_name`,
`requested_by_name`, `display_name`, `user_display_name`, `registered_by_name`,
`revoked_by_name`). It shows times in the event's zone from `signingEventInfo`, and the
Certificates sub-tab each holder's title from it (their `title` attribute, else the group
that grants them a sign permission, as the panel's signers).

Signers read without the tab. Each `sign-<action>` role but a trustee's selects
`signing_request` and `signing_approval` rows of its action in the user's Posts (by permission
label): the event header's "Waiting for my signature" list queries once per such role it
holds, as that role. Every `sign-<action>` role, a trustee's included, selects the user's own
`staff_certificate` rows (`user_id = X-Hasura-User-Id`), without the PEM or key hashes.

Held-report references include waiting, completed and executed requests the caller
may open, within the event and their Post labels. `results_document_id` ties a
Tally row to its exact result document. `transmission_package` is omitted unless
the caller holds `miru-create` or `miru-send`; when present, it is limited to that
request's Post and country in the original tally. An executed election-returns
request uses this reference to open its package or signing request. Creating a
missing package still requires `miru-create` and uses the existing task flow.

## Scheduled outcome actions

| Action | Route | Input | Output | Permission |
|---|---|---|---|---|
| `get_scheduled_outcomes` | `POST /get-scheduled-outcomes` | `election_event_id` | `{outcomes: [{scheduled_event_id, election_id, explanation}]}`, one per future scheduled opening or closing and Post | `election-event-read` |
| `preview_scheduled_outcome_change` | `POST /preview-scheduled-outcome-change` | `election_event_id`, `change`: `{scheduled_event: {id?, event_processor, cron_config, event_payload}}`, `{policies: {...}}` or `{rule: {action, required, signatures?}}` | `{applies, applies_message_key, changes: [{scheduled_event_id, election_id, before, after}]}`; nothing is saved | `election-event-read` |
| `save_lifecycle_policies` | `POST /save-lifecycle-policies` | `election_event_id`, `policies` | `{policies, applies, applies_message_key, changes}`, and the `ScheduledOutcomeChanged` entries | `election-event-write` |

## Existing routes

Routes that start a protected action answer their usual output plus an optional
`signing_request: {id, code, required, expires_at}` when the rule is `Required`; their
Hasura output types gain the optional field. The trustee routes (`/confirm-key-custody`,
`/authorize-tally-custody`) take an optional `custody_proof_sha256` and `signing_request_id`.
Their `custody_proof_json` field carries the public custody-proof JSON text;
`custody_proof_sha256` is SHA-256 of that exact UTF-8 text.
The `get_custody_request` action returns public JSON in `custody_request_json`.
The `/custody-proof-signature-status` route returns the approval state. Native
identities and election shares are never transferred through these routes.
A transmission package is sent only when its request is executed.

## Enums

Values are kebab-case strings in JSON and in the database.

| Enum | Values |
|---|---|
| Action | `initialize-voting`, `open-voting`, `close-voting`, `generate-election-returns`, `generate-reports`, `generate-vvpat`, `transmit-results`, `approve-voter`, `authorize-manual-verification`, `approve-configuration`, `key-ceremony`, `tally-key` |
| Requirement | `not-required`, `required` |
| Requester signing | `allowed`, `not-allowed` |
| Request status | `waiting`, `completed`, `executed`, `cancelled`, `expired`, `failed` |
| Cancel reason | `by-requester`, `by-operator`, `rule-changed`, `payload-changed`, `superseded`, `certificate-revoked` |
| Revocation check | `check`, `dont-check` |
| List unavailable | `refuse`, `accept-unchecked` |
| Registration | `on-first-use`, `security-officer-only` |
| Post binding | `one-post`, `any-post` |
| Signature algorithm | `rsa-pkcs1-sha256`, `ecdsa-p256-sha256` |
| Authority purpose | `voter-sign-in`, `staff-signatures` |

## Canonical payload and signing code

The payload every signer signs is UTF-8 JSON with keys sorted recursively by bytes, no
whitespace and no floats. Sort explicitly: Windmill enables serde_json's
`preserve_order`, so a `Map` keeps insertion order there. Common fields:

```json
{"action":"…","area_id":null,"code":"7F3A-91C2","config_revision":"…","created_at":"2026-01-01T10:00:00Z",
 "domain":"step-signing/v1","election_event_id":"…","election_id":"…","expires_at":"…",
 "request_id":"…","requested_by":"…","rule_revision":3,"subject":{…},"tenant_id":"…"}
```

Subjects per action:

| Action | Subject |
|---|---|
| Initialize voting | `{publication_id}`; a country-by-country initialization (initialization scope Post and country) carries the country in `area_id`, one request per country |
| Open voting / Close voting | `{channels, from}`: the channels it changes (sorted) and each one's status before, as `CHANNEL=STATUS`. Opening voting for the whole event (`/update-event-voting-status`) is one request with no Post: `{channels, from, election_ids, posts}`, the event's channels, the Posts it opens (sorted ids) and their names. Before it runs it plans the opening again under the status locks, and a different set of channels, statuses or Posts refuses it with `state-changed` |
| Election returns, other reports | `{report_type, document_sha256, template_id}` |
| Transmit results | `{tally_session_id, package_sha256, eml_sha256, destinations}` |
| Approve a voter | `{application_id, applicant_registry_id, decision: "approve", submitted_at, reason, registry_record}` |
| Approve a configuration version | `{ballot_publication_id, digest, signing_rules, scheduled_events, ballots_and_contests, policies, open_voting, close_voting, schedule, initialization_report_policies}`; each `signing_rules` entry is `ACTION=BEFORE>AFTER` (`off` or the signatures needed; `BEFORE` from the first rule change logged since the last publication), or `ACTION=AFTER` without a logged change. The request's `config_revision` is the version publishing makes: the next one for an event-level publication, the one in force for a Post's. |

The configuration also signs the lifecycle it authorizes; see [scheduled openings and closings](./01-signing-architecture.md#scheduled-openings-and-closings).
| Key ceremony / tally custody confirmation | `{keys_ceremony_id or tally_session_id, trustee_id, custody_proof_sha256, ceremony_name, trustee_name}`; the hash binds the submitted public custody proof |

Everything the dialog shows is in the subject, so what is shown is what is signed.

- `payload_sha256` = SHA-256 of the canonical payload, lowercase hex.
- Signing code = the first 40 bits of
  `SHA-256("step-signing-code" ‖ request_id ‖ SHA-256(canonical(subject)))` in Crockford
  base32, formatted `XXXX-XXXX`. It doesn't depend on the payload, so the payload can carry
  it.
- `payload_signature`: RSASSA-PKCS1-v1_5 or ECDSA P-256 (DER) with SHA-256 over the
  canonical payload bytes. PDF actions add `pdf_cms`; a transmission adds
  `document_signature` over the EML bytes, which the results package carries per signer
  with the signer's public key.


## Configuration approval boundaries

The configuration subject signs the publication ID, a digest of the event, elections and
ballot styles used for publication, plus the displayed change summary. `signing_rules`
encodes Off/signature-count changes only; it is not a complete snapshot of role membership,
requester eligibility, expiry or certificate settings. Publication recomputes its digest.
Rule edits require `signing-rules-write` and are refused while the event is locked down,
but editing the event's presentation can clear that flag. Changing rules or unlocking does
not itself require signatures. The HSM/KMS package signature remains a separate owner hook.

## Generated report tasks

A task's `annotations.signing_request` is present when a report is held for signatures and
a request has been created. The worker writes that annotation with SUCCESS. Ordinary
unsigned reports, previews and failed tasks need not have it. Clients must stop polling on
a terminal task status as well as on the annotation, and process an annotation arriving in
the terminal response. Real participation reports require a Post when GenerateReports is
Required; the report API rejects event-wide generation before enqueueing it. The form and
Reports list explain this when the caller can read the rules. Preview and unsigned
participation reports can cover the whole event.

### Manual identity verification is not an enrollment decision

The **Approvals** tab keeps using `change_application_status` / `approve-voter`. The
**Voters** row action uses `get_manual_verification_pdf` / `authorize-manual-verification`.
They have independent rules and signer permissions. The latter authorizes *issuance*
of one private document; it never accepts an application or verifies the voter.

On the Voters action, generate an `initiation_id` once per deliberate request and reuse
it on retries. A required rule returns `status: awaiting-signatures`, the signing
request summary, and **no document ID**. When that authorization is **Executed**, the
original requester can call the same mutation with the original voter and initiation
and `recover_request_id` set to the exact executed request. Recovery is lookup-only.
An unprotected action, or a settled protected action, returns `pending` and the stable
private document ID. Poll the normal authenticated document route. Do not send, log
or archive bearer credentials. A rendering failure after a possible mint requires a
new deliberate initiation, not another mint for the old authorization.

Keycloak consults Harvest's tenant-service-account authority before both minting
and redeeming. An unbound administrative call or pre-upgrade token is valid only
if the authority affirmatively finds signatures unnecessary for its own event. An
unavailable authority denies. Roll out the schema and direct-profile allowlist
before matching Harvest, Windmill, Keycloak, HSM service and portal builds; do
not enable the new rule against an older token issuer. Existing signer assignments
for enrollment applications are not grants for manual verification.
