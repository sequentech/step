---
id: windmill_tally_provenance
title: Tally provenance
sidebar_position: 5
---

<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

# Tally provenance

The download check of a document (`get_document_post_scope`) and the tally a report is rendered
with (`get_document_tally_bindings`) only read rows that the server writes. `tally_session` and
`tally_session_execution` are not among them: `admin-user` may insert and update every column of
both through Hasura, including a session's `election_ids` and an execution's `results_event_id`,
`documents` and `created_at`. What they say never adds or removes a Post of a document, and never
binds a report to a tally session. Neither does the `document` row itself: every column of it,
its `election_event_id` included, is editable by `admin-user`.

## Binding a document by tenant and id

Both lookups read the server-written rows that list a document by tenant and document id, in every
event of the tenant. The document row's event never decides whether they are read or which of them
match; it is only checked against them afterwards:

- No row lists the document: it is `DocumentPostScope::Unlisted`, the one case the download check
  leaves as it was before it existed.
- The rows are all of the document row's event: it is `DocumentPostScope::Posts`, with the Posts
  they name.
- The rows are of more than one event, or of another event than the document row (or the row has
  no event): the download and the render are refused with 403. An admin's edit of the document row,
  or a document id reused in another event, can cause this, so it is treated as a refusal rather
  than a server fault. A failed lookup is a 500 and never opens the document.

## The records

Migration `1796120000000_tally_provenance` adds two tables that Hasura does not track:

- `tally_results_provenance`: for each results event a tally creates, the tally session it ran for
  and the Posts it counted. `execute_tally_session` writes it in the transaction that inserts the
  results event, from its task's session and its results, never from a tally session or execution
  row.
- `tally_document_provenance`: the tally files that no results row lists, with the results event
  they belong to: the execution's SQLite (written with the results), the SQLite that post-tally
  rewrites and the XLSX export (both copied from the SQLite they are made from, which must be of the
  same tally session).

Both are never updated. A trigger refuses an `UPDATE`, and a `DELETE` unless it comes from the
cascade of the results event or the election event. A document has no foreign key from these rows,
so deleting a document row and inserting another with the same id keeps the file's Posts.

A tally file's Posts are those of its results event's results rows and those recorded in
`tally_results_provenance`.

## The tally a report is rendered with

A render takes its PDF options from the exact results event that produced its HTML: the one results
event that lists it (through the results rows, the results event's files, the signing hold and
release records, its tally file record, its initialization record or its rendered source). A
requested tally session must be the one `tally_results_provenance` records for that results event,
and the options come from that results event's archive: never from the session's newest results
event, its last execution or any other `tally_session_execution` row. A report that two results
events list is refused (403) whether or not a session is requested, as the results event that made it
is not known. Post-tally renders the PDFs of its archive with the options of the results event it
holds in memory, the one its SQLite was checked against.

## Legacy tallies

Tallies run before these records existed, and imported tallies, have none. `LegacyTallyPolicy`
(`windmill::postgres::tally_provenance`) names what they get:

- Their Posts come only from the server-written rows: a report or archive that their results rows,
  signing records or initialization record list keeps those Posts, and its event is checked as for
  any other document. A SQLite or XLSX file that only a tally session or execution lists is
  unlisted, as any document no server-written row lists. This does not depend on the policy: a
  missing provenance row never makes a listed document unlisted.
- A render request that names a tally session for a document that no results event lists, or whose
  one results event has no recorded tally session, follows `LEGACY_TALLY_POLICY`, which is
  `DefaultPdfOptions`: the report is rendered with the default PDF options and the session is
  ignored. Nothing a tally session or execution says is read, and the admin portal, which always
  sends the session, keeps rendering legacy reports. The other variant, `RefuseRequestedSession`,
  answers 400 instead. The policy only changes the PDF options, never who may download or render the
  report.

A document bound to a recorded tally is still refused (400) when the request names another tally
session.
