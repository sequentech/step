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

- No row lists the document and no tally row references it: it is `DocumentPostScope::Unlisted`,
  the one case the download check leaves as it was before it existed.
- The rows are all of the document row's event: it is `DocumentPostScope::Posts`, with the Posts
  they name.
- A tally row references the document and the rows give it no Post: it is a legacy tally file,
  `DocumentPostScope::EventWide` (see [Legacy tallies](#legacy-tallies)).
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
- `tally_document_provenance`: every file a tally stores, with the results event it belongs to,
  written in the transaction that stores it:
  - the execution's SQLite (written with the results), the SQLite that post-tally rewrites and the
    XLSX export (copied from the SQLite it is made from, which must be of the same tally session),
    with `kind` `sqlite` or `xlsx`;
  - every file the results rows of that results event list once the tally stored them
    (`record_results_documents_provenance`): the archives `tar_gz`, `tar_gz_original` and, from
    post-tally, `tar_gz_pdfs`, and each Post's, country's and contest's reports (`pdf`, `html`,
    `json`, `all_areas_html`, `all_areas_json`, ...), with `kind` the key they are listed under. A
    file that one Post's rows list, and no other row, has that Post in `election_id`; any other is
    a file of the whole tally;
  - a report released after its signatures for a Post (`set_result_pdf`), with that Post, which
    the results event must have counted.

  Migration `1796130000000_tally_document_provenance_scope` adds `kind` and `election_id`. Each
  file gets one row: a rerun (post-tally again, a recount, a release) records only its new files,
  and an earlier file keeps its row. The tally records the results event's provenance before its
  files, and records nothing for a results event that counts no Post.

Both are never updated. A trigger refuses an `UPDATE`, and a `DELETE` unless it comes from the
cascade of the results event or the election event. A document has no foreign key from these rows,
so deleting a document row and inserting another with the same id keeps the file's Posts.

A file of the whole tally has the Posts of its results event's results rows and those recorded in
`tally_results_provenance`; a Post's file has its Post. Both come from these rows too, so a file
keeps its Posts when its results row no longer lists it (a later post-tally replaces
`tar_gz_pdfs`, for one).

## The tally a report is rendered with

A render takes its PDF options from the exact results event that produced its HTML: the one results
event that lists it (through the results rows, the results event's files, the signing hold and
release records, its tally file record, its initialization record or its rendered source). A
requested tally session must be the one `tally_results_provenance` records for that results event,
and the options come from that results event's archive: never from the session's newest results
event, its last execution or any other `tally_session_execution` row. A report that two results
events list is refused (403) whether or not a session is requested, as the results event that made it
is not known. Post-tally renders the PDFs of its archive with the options of the results event its
task names, once that results event is checked as below.

## What post-tally reads

`post_tally_task` takes the results event it works on as a task argument, `results_event_id`. The
board (`process_board`) queues it with the newest results event `tally_results_provenance` records
for the session, never with what the session or its executions name. In its transaction,
`get_post_tally_run` (`windmill::postgres::tally_provenance`) then decides, from server-written rows
only:

- The results event must be recorded in `tally_results_provenance` for exactly that tenant, event
  and tally session. One recorded for another session, one not recorded in a session that has
  recorded results, and an id that is not a UUID are refused: post-tally fails and writes nothing.
- The source SQLite is the newest `tally_document_provenance` row of kind `sqlite` for that results
  event, and the SQLite's own results event must be that one. None recorded is refused. Rows
  written before migration `1796130000000_tally_document_provenance_scope` have no kind and are
  never taken as a source.
- A results event that a newer recorded one of the session superseded (a recount ran since the task
  was queued) is skipped: nothing is written, and the board queues post-tally again for the newer
  one.
- A task queued before the argument existed has no results event and is refused without writing
  anything. Such tasks expire 15 seconds after they are queued, and the board queues the session
  again, now with its results event.

Two more cases write no files. A task that starts after another one completed the session's
post-tally is skipped. When the tally session's configuration disables PDFs (`TallyPdfPolicy`), the
tally has already stored and recorded every file it made, so post-tally reads none, adds no archive
and no execution, and only marks itself as completed in the session.

A newer execution that admin-user inserts, or an edited one, never changes the results event or the
SQLite post-tally reads: the execution rows are read only to skip a run whose execution head
changed, and to copy their own editable fields into the execution post-tally adds.

Post-tally reads the tally archive (`tar_gz`) from the results event's own row, never from the copy
of the file list inside the SQLite. It then sets only the `tar_gz_pdfs` link in that row
(`set_results_event_tar_gz_pdfs`), so every other link stays as the row has it, and records the new
archive in `tally_document_provenance` in the same transaction. An archive it replaces keeps its
row, so it stays its tally's Posts' file after no results row lists it. A results event that the
tally worker never recorded gets no record from post-tally's writer, and its files keep only the
Posts their results rows give.

## Legacy tallies

Tallies run before these records existed, and imported tallies, have none. `LegacyTallyPolicy`
(`windmill::postgres::tally_provenance`) names what they get:

- Their Posts come only from the server-written rows: a report or archive that their results rows,
  signing records or initialization record list keeps those Posts, and its event is checked as for
  any other document. A missing provenance row never makes a listed document unlisted.
- A legacy tally file that those rows give no Post follows `LEGACY_TALLY_FILE_POLICY`, which is
  `LegacyTallyFilePolicy::Restrict` (see below).
- A render request that names a tally session for a document that no results event lists, or whose
  one results event has no recorded tally session, follows `LEGACY_TALLY_POLICY`, which is
  `DefaultPdfOptions`: the report is rendered with the default PDF options and the session is
  ignored. Nothing a tally session or execution says is read, and the admin portal, which always
  sends the session, keeps rendering legacy reports. The other variant, `RefuseRequestedSession`,
  answers 400 instead. The policy only changes the PDF options, never who may download or render the
  report.

A document bound to a recorded tally is still refused (400) when the request names another tally
session.

Post-tally of a session with no provenance at all follows `LEGACY_POST_TALLY_POLICY`, which is
`LegacyPostTallyPolicy::Refuse`: its results event and SQLite could only come from the session and
execution rows, so it fails before it downloads or writes anything, and the board does not queue it.
There is no variant that reads those rows. Such a session keeps the files its tally stored, with the
Posts the server-written rows give them.

### Legacy tally files

A document is a tally file when a tally row references it (`get_tally_file_reference`):

- a value of a `tally_session_execution.documents` of the tenant, under any key and at any depth,
  compared in lower case;
- a value of the `documents` of a results event of the tenant that has no
  `tally_results_provenance` row.

A PDF rendered from such a document counts too, through its `rendered_document_source`. The
execution rows are editable by `admin-user`, so they are read only to restrict a document, never to
open one or to give it a Post.

A tally file that the server-written rows give no Post (a legacy SQLite or XLSX that only an
execution references, or an archive of a legacy results event that no results row gives a Post)
follows `LEGACY_TALLY_FILE_POLICY`, which is `LegacyTallyFilePolicy::Restrict`. It is
`DocumentPostScope::EventWide`: it is downloaded and rendered only by callers whose permission
labels reach every election of the document row's event, an event-wide admin; everyone else gets
403. A tally file whose document row has no event is refused (403). Posts from the server-written
rows still apply as before, and the most restrictive answer wins: a reference never removes a Post,
and a document that the rows place in another event stays refused. Documents that no tally row
references, such as event exports, keep their access.

Files of tallies run with these records are unchanged by the policy: they have Posts from their
provenance, so neither a reference nor its removal changes their access.

**Regeneration.** There is no endpoint that writes provenance for a legacy file, and none is added.
Files with Posts come from running the tally again: a recount whose run creates a new results event
records it in `tally_results_provenance`, and its files, and those its post-tally stores, in
`tally_document_provenance`, with the Posts it counted. Post-tally of a recorded results event
records the PDF archive it writes. Post-tally of a legacy session is refused
(`LEGACY_POST_TALLY_POLICY`), and a run that creates no results event in a legacy session records
nothing, so a legacy tally needs a recount that creates results. The old files keep the restriction
above.

**Admin edits.** A legacy tally file has no server-written record, so the restriction depends on the
references above. An `admin-user` who removes an execution's reference to a legacy SQLite or XLSX
reopens it to every holder of `document-download`. That is the state before this policy existed, and
regeneration closes it for the new files. An admin edit never opens a file that has provenance.
