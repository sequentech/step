---
id: ballot_privacy
title: Ballot privacy
sidebar_position: 21
---

<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

New events that use voter pseudonyms list ballots under random codes such as **7QKM-2HXD**, instead of the voter's identity. A voter keeps the same pseudonym within an election event. The private relationship between the voter and that code is separate from ballots and signed log entries. Historical events and events using the Datafix integration retain their recorded identity mode; the **Data > Privacy** section shows the actual mode, which cannot be changed after creation.

New pseudonym events require device-held voter signing keys and signed ballot receipts. Enable those prerequisites and disable telephone voting before publication; a channel without device signatures cannot use this privacy mode.

## Checking a ballot

When **Show Cast Vote Logs Tab** is enabled, the Voting Portal's **Logs** tab lists cast ballots with their Ballot ID, pseudonym, cast time and channel. The signed-in voter's own ballot appears separately at the top. Use the copy and help icons beside its Ballot ID, or **Check my ballot** to inspect its signatures. Search by the beginning of either code. Results are paged from the last displayed ballot; large searches show a bounded match count and ask for more of the code.

Opening a ballot checks four things on the device:

1. The election event log key signed the relationship between the pseudonym and voter key in the Received entry.
2. The ballot box received a ballot signed by that voter key.
3. The Ballot ID follows from the received signed ballot.
4. The same voter key cast the ballot, and the ballot box confirmed the cast.

The browser uses published keys independently of the proof response. **Still being added to the log** means a required signed entry has not arrived yet; retry later. **A check failed** means available evidence did not verify; do not rely on that entry. A failed check takes precedence even when another entry is pending. Expand **Signed log entries** to inspect the signed bytes, or download them for independent verification. The existing receipt checks-period setting still applies.

In the Admin Portal, open a ballot entry in the event's **Logs** tab to run the same checks. **Ballot and pseudonym** shows the two codes, voter key and ballot-box key, followed by the received and cast entries with their numbers, times and verification results. **This entry** marks the entry you opened. The received row groups the key binding, received ballot and Ballot ID checks; the cast row checks the cast signatures. Missing evidence waits, while a failed check is shown as an error. Other audit explanations, filters and exports remain available. For pseudonym events, a voter's sign-in and sent-message entries name their pseudonym, as their ballot entries do, never their username or user ID, so the **Logs** tab cannot pair a ballot with an account. A voter who has no pseudonym yet is shown without an identity, and a failed sign-in for an account that does not exist as unknown, without the name typed. Staff accounts keep their username. Sent-message entries of pseudonym events record that a message was sent, without its text, which could name the voter. **Voters > User's Logs** therefore holds none of a voter's sign-ins, messages or ballots; it holds the steps of the approval of their enrollment, which name the account the enrollment was approved for. Entries already in the log keep the identity they were written with. Participation remains available without an individual ballot timestamp.

## Auditing a ballot

Auditing reveals the ballot's choices and encryption evidence so they can be checked. Before displaying or downloading that evidence, the portal asks the ballot box to permanently mark the received ballot as audited. An audited ballot cannot subsequently be cast, including by returning to Review. To vote after an audit, prepare a new ballot. A ballot that has already been cast cannot be audited; the portal discards its audit material and keeps its non-disclosing confirmation and receipts.

## Recovering after additional authentication

For elections requiring additional authentication, the portal keeps the exact signed cast request in this tab for at most five minutes. If the cast response cannot be confirmed, Retry sends that same request. Additional authentication may be required again after one minute; it does not extend the saved request's deadline. A resolved login alone never confirms a vote. Expiry does not establish whether a previous cast reached the ballot box: check the Ballot ID before starting again. After expiry, this tab retains only the Ballot ID for the same signed-in voter, so **Check ballot** still works after reloading; the expired signed request cannot be retried. Editing the ballot or signing out clears the saved recovery information.

## Participation exports

Voter exports, including the voter CSV inside an event archive, and messages selected by voted/not-voted status require permission for every included election. The service saves the authorized election set with each task and refuses to expand it when the task runs or retries. Downloading the generated document checks current permissions again. Old participation jobs and exports without a saved authorization set must be recreated by an authorized operator.

## Network data

**Data > Privacy** shows the fixed identity mode in a summary card and the current holders of **Forensic Read** and **Resolve a pseudonym** in a permissions list. **Manage in Users and Roles** opens role management. Under **Network data**, select either policy card:

- **Do not store**: no new network data is retained, and the IP Addresses list is hidden.
- **Keep for forensic review**: successful voter sign-ins and ballot receive and cast requests retain IP address and available country and browser data separately in the forensic store. The dashboard lists pseudonyms, never voter identities, and each read is recorded.

Sign-in capture runs in a bounded background worker after a successful authentication transaction, so service calls do not hold the login response. Keycloak checks the event policy before sending attribution directly to the internal Harvest service; Harvest checks it again before storage. Ordinary sign-in audit records and queues contain no network data. Keycloak’s configured audit database also stores a sanitized copy for event realms while retaining normal audit queries and expiry. Failed sign-ins, tenant administrator sign-ins, unpublished events and events whose private mapping has been purged are not captured.

New election-realm login sessions, including offline sessions, also omit the IP address under both policies. Upgrading from a version that retained addresses requires the operator to invalidate existing election-realm sessions during maintenance, following the [session cleanup procedure](../../07-developers/06-keycloak/developers_keycloak.md#existing-election-realm-sessions). Affected voters sign in again. Historical backups remain subject to the authority's retention procedure.

Temporary service failures and a pending voter registration are retried with the same delivery identifier; each attempt checks the current policy again. Retries stop if storage is disabled. Delivery uses bounded process memory, with no durable queue containing network data. A prolonged outage, exhausted capacity or a process restart can still leave a gap, while the completed sign-in remains valid. The forensic store therefore does not establish a lossless history of sign-in addresses.

Forensic attribution is available only for new events using voter pseudonyms. Historical and Datafix events retain their existing identity mode; their Privacy settings do not offer forensic storage.

Open **Dashboard > IP Addresses** on the election event or an individual election. The section appears below both standard and custom monitoring dashboards, and remains available while monitoring is loading or unavailable. The IP Addresses list requires the dedicated **Forensic Read** permission on the server and in the portal. Opening an address shows its ballot records and records another read. List controls include columns, filters, export, selection, row actions and pagination. An address marked **Shared** has ballots from several pseudonyms; this can happen on a shared office or hotel network and does not identify a voter.

No preset role grants **Forensic Read** or **Resolve a pseudonym**. Privacy settings show the role assignments returned by the service and link to **Users and Roles**. A failed permissions lookup is shown as an error rather than as an empty assignment list.

Each new `ForensicRead` log entry records the reader's user ID and, when supplied by their authenticated token, username. These identify the operator who accessed the forensic store. Older entries and tokens without a username retain the user ID.

## Authorized resolution

There is no portal screen for resolving a pseudonym. An explicitly authorized operator can use the CLI with its configured endpoint and authentication token:

```sh
step-cli step resolve-voter-pseudonym \
  --election-event-id 11111111-1111-4111-8111-111111111111 \
  --pseudonym 7QKM-2HXD \
  --reason "Election protest EP-2028-014, order of 19 May 2028"
```

The command requests the `voter-pseudonym-resolve` role and resolves one code. The required reason is free text: after trimming surrounding whitespace, it must be nonempty, at most 512 UTF-8 bytes, and contain no control characters. The service records the text as given, together with the requesting actor and pseudonym, in the signed resolution log. Do not include voter names, voter identifiers or network data in the reason; keep those details in private case records. Historical signed records keep their original bytes. The returned voter ID goes only to the requester. Handle the command's output as private information.

## Retention and limitations

The identity mapping and forensic records have separate retention requirements. The election authority must approve those periods and the operational purge procedure, including replicas and backups. Changing to **Do not store** stops new retention and disables forensic reads, including reads of previously stored records. Existing records remain retained until an explicit purge; changing policy does not erase them or their backups. Public signed ballot evidence remains verifiable after the identity mapping is removed.

Operators invoke the internal Windmill `purge_vote_privacy(tenant_id, election_event_id, scope)` task with the authority-approved scope. It is not a public endpoint and has no default schedule or retention duration:

- `{"kind":"mappings"}` removes the event's private voter-to-pseudonym mappings. The first batch records a permanent tombstone that prevents replacement mappings from being created; ballot verification remains available.
- `{"kind":"network","before":"2026-01-01T00:00:00Z"}` removes network records older than the supplied UTC cutoff. The date is an example, not a recommended retention period.

Each invocation visits the active event database and every retained copy of that event, committing a separate transaction of at most 5,000 removals per copy. It returns the aggregate removed count; repeat the same scope until that aggregate is zero. The task verifies the tenant and retains purge evidence containing the scope, cutoff where applicable, and removed count. Operators must retain the batch results and separately apply the approved procedure to replicas, backups and any exported copies.

New voter receipt downloads require the requesting voter's authenticated access, and newly generated receipts use private storage. Historical public receipt objects and copies already downloaded are not retroactively erased by this change.

The approved vote confirmation email may include the Ballot ID. Someone with access to that mailbox or the email provider can therefore link that ballot to its recipient. SMS and chat confirmations must not include the Ballot ID. Historical signed logs retain their historical contents; the new privacy mode does not rewrite those signatures.
