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

The download check of a document (`get_document_election_ids`) and the tally a report is rendered
with (`get_document_tally_bindings`) only read rows that the server writes. `tally_session` and
`tally_session_execution` are not among them: `admin-user` may insert and update every column of
both through Hasura, including a session's `election_ids` and an execution's `results_event_id`,
`documents` and `created_at`. What they say never adds or removes a Post of a document, and never
binds a report to a tally session.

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
`tally_results_provenance`. A report is bound to the tally sessions recorded for the results events
that list it (through the results rows, the results event's files, the signing hold and release
records, its initialization record or its rendered source). The render worker takes the PDF options
from the archive of that results event, never from the session's last execution.

## Legacy tallies

Tallies run before these records existed, and imported tallies, have none. `LegacyTallyPolicy`
(`windmill::postgres::tally_provenance`) names what they get:

- Their Posts come only from the server-written rows: a report or archive that their results rows,
  signing records or initialization record list keeps those Posts. A SQLite or XLSX file that only a
  tally session or execution lists is a document of no Post, as any document no Post lists. This
  does not depend on the policy.
- A render request that names a tally session for a document with no recorded tally follows
  `LEGACY_TALLY_POLICY`, which is `DefaultPdfOptions`: the report is rendered with the default PDF
  options and the session is ignored. Nothing a tally session or execution says is read, and the
  admin portal, which always sends the session, keeps rendering legacy reports. The other variant,
  `RefuseRequestedSession`, answers 400 instead.

A document bound to a recorded tally is still refused (400) when the request names another tally
session.
