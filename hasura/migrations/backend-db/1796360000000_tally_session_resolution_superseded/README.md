<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>

SPDX-License-Identifier: AGPL-3.0-only
-->

# Tie-break records set aside: the `superseded` status

`up.sql` lets `sequent_backend.tally_session_resolution.status` hold
`superseded`, besides `pending`, `resolved` and `cancelled`. Windmill and
Harvest set a tie-break record aside when an administrator changes an earlier
seat's or round's decision of the same contest (the later records, which that
decision shaped), or when a tally rerun no longer comes to the tie a waiting
record waited for. A superseded record is kept for the audit trail, is never
applied nor decided again, and is named in the election event's electoral log
(`TallyTieResolutionsSuperseded`). The rules are in the velvet pipes guide
(`docs/docusaurus/docs/07-developers/07-velvet/02-pipes.md`).

## Rollout order

1. Apply this migration before any new Windmill or Harvest instance starts.
   Without it, the first revision or rerun that sets a record aside fails on
   the `valid_status` check and its transaction rolls back: the decision is not
   recorded and the tally does not resume.
2. Then roll out Windmill and Harvest. Until every instance runs the new
   version, keep tie-break decisions and tally reruns of sessions with seat
   ties waiting for the external procedure to a minimum: an instance of the
   previous version reads the session's records with a strict status parser
   and fails on a `superseded` record (listing the records, resuming or
   recounting the tally, or deciding a tie in that session), until the request
   reaches an upgraded instance.
3. The new version reads a status it does not know as not applicable: the
   record is skipped, with a warning, rather than failing the listing. A
   later status added the same way no longer stops instances one version
   behind.

The new electoral-log statement is appended to the statement enums, so earlier
entries keep their encoding; an older reader of the log does not know the new
kind.

## Going back

`down.sql` turns every `superseded` record into `cancelled` and restores the
previous check, keeping the records and their `annotations.superseded` note.
Roll Windmill and Harvest back first: a new instance would otherwise keep
writing `superseded` and fail. The previous version cannot represent a record
set aside: its status parser knows neither `cancelled` nor `superseded`, and
reading such a record as pending or resolved would wait for it or apply a
decision the count no longer asks for. So a tally session with records set
aside fails in the previous version, as during the rollout; finish such
sessions before going back, or export their records and remove them by hand.
