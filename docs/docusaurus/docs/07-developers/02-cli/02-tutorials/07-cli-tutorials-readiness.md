---
id: cli_tutorials_readiness
title: Certified Imports and Readiness Checks
position: 7
---

<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

Configure the intended tenant using `step-cli step config` as described in the
[getting-started guide](./01-cli-tutorials-getting-started.md). The account needs
voter import permission for imports and `readiness-check` for readiness checks.
Use the [manager runbook](../../../02-election_managers/01-tutorials/24-admin_portal_tutorials_readiness.md)
for the rehearsal, witnesses, custody, schedules and evidence required around
these commands.

## Import a certified voter file

For signed configuration packages, configure **Required SHA-256** and **Seal at
close** in the source before producing and approving the tested and official
packages. Verify the selected source configuration or preset explicitly includes
both policies before signing. JSON policy fields participate in the signed ballot-design digest; changing an admitted
policy can invalidate publication verification. Obtain corrected higher signed
and approved revisions when the source policy needs correction.

The expected hash must come from the independent certified transmittal. Import
the identical certified full registry into the tested and official events.
Earlier rehearsals may use separately certified test data; the event selected
for readiness comparison must match the official registry:

```bash
step-cli step import-voters \
  --election-event-id "$OFFICIAL_EVENT_ID" \
  --file-path certified-voters.csv \
  --sha256 "$CERTIFIED_SHA256"

step-cli step import-voters \
  --election-event-id "$TESTED_EVENT_ID" \
  --file-path certified-voters.csv \
  --sha256 "$CERTIFIED_SHA256"
```

`--sha256` supplies the declared 64-character hexadecimal SHA-256. The server
compares it to the exact uploaded bytes before writing voters. An event with
`presentation.file_integrity_policy = "REQUIRED_SHA256"` refuses missing hashes.
Older events default to `"OPTIONAL"`; an import without a verified declared hash
cannot establish certified readiness evidence. The command waits for task
completion and exits nonzero on failure or timeout. Retain the successful
`VotersImported` log entry and independently verify its area counts against the
transmittal. Count-map keys are trimmed `area.name` values matched to
`manifest.content.ballot_designs[].area`. Do not substitute the last delta file
for a full certified registry.

When the official event and its final test are imported from a signed
configuration package whose event archive carries the voter file, the package
import loads that file into both events and records the same `VotersImported`
entry for each, with the SHA-256 the signed manifest declares for the file as
the declared hash. Readiness accepts those entries as the events' certified
imports, so these events need no separate `import-voters` run. The ERT event's
entry from its package is valid only for the read-only ERT rehearsal comparison.

A `FAILED` task is terminal. Fix the reported cause and submit a new import
command to create a new task; do not retry the old task. A failure during voter
commit or completed-import receipt persistence requires reconciling the current
registry, area counts and log evidence against the certified transmittal before
submitting the new import. The failed task alone does not prove that no voter
changes occurred.

## Compare the tested and official events

After closing and sealing the tested event and publishing the unopened official
event, run:

```bash
step-cli step readiness-check \
  --official "$OFFICIAL_EVENT_ID" \
  --tested "$TESTED_EVENT_ID" \
  > readiness-after-rehearsal.json
```

Both events must be distinct and belong to the configured tenant. The server
derives the actor from the authenticated account. The command writes the JSON
report to stdout, diagnostics to stderr and exits nonzero when a check fails or
the signed record cannot be confirmed. Inspect the exit status before accepting
the report as a pass.

The report contains `passed`, `checked_at`, named `checks` with their verdicts
and explanations, `evidence` for both events and `log_entry_id` on success. Each
check's `message` is the condition it checks. A failed check also has
`findings`, one per failed condition, each with a stable `code`, the `event`
it was observed on (`official`, `tested` or `both`), the affected `area` or
`election_id` when there is one, the observed `values` and an English
`message`. For example:

```json
{
  "kind": "certified_voters",
  "passed": false,
  "message": "Both events have the same certified file, full current registry counts per area and signed import evidence",
  "findings": [
    {
      "code": "registry_count_changed",
      "event": "official",
      "area": "Area A",
      "values": {"current": "4", "imported": "3"},
      "message": "The official event's registry has 4 voters in area Area A but the certified import has 3"
    }
  ]
}
```

Passing checks have no `findings`, so a signed report keeps its shape, and
reports written before findings existed still read. Findings carry area names,
election IDs, counts and digests, never voter data. When the check cannot be
completed, the error names the step that stopped it without internal detail.

The report compares approved package content and approvers, certified voter hashes and area
counts, official zero state, official publication designs and tested close/seal
completeness. Each event's evidence includes `current_voter_counts`,
`voter_import_in_progress` and `received_ballot_count`. Current voter counts must
match the certified import, and no import may remain active. Any ordinary
official-event ballot, including a record received at ballot review before
casting, blocks the zero check. Until an explicit practice-ballot designation
and storage isolation are implemented, use isolated practice events;
official-event practice cannot currently be certified. The report is a snapshot
at `checked_at`.

The tested event's active publications are checked as publication admission
checks them: every published ballot must be a signed design of its election,
once, after the runtime values signed designs allow are put back, and each
election published must have all its signed ballots. Elections never published
are not required. Each publication's active ballots must also belong to its own
elections (all of them for an event-wide publication), so a signed ballot of
another election is refused there. A changed, unknown or repeated ballot, a
ballot outside its publication's elections, a style without EML, or an event
without a signed configuration refuses readiness, and
`publication.design_problems` says why. Separate publications per election are
supported, including an election republished on its own after an event-wide
publication; their references are listed in `publication_ids`.

Only the tested elections that took voting must be closed and sealed. An
election took voting when one of its channels is OPEN or PAUSED, has a recorded
start or pause on a channel the seal counts, or its ballot box holds a cast or
received ballot; the event's status and the schedule don't count. An election
whose channels are all NOT_STARTED, or closed directly without starting as Seal
at close allows, took no votes (`activity` is `untouched`). Each election that
took voting (`exercised`) must have finished under the seal's close rule, grace
period included, and every box of its published ballots and every box holding
a ballot must be sealed; with a ballot but no status it can't be shown closed.
Untouched elections, published or not, need neither. An election with no
ballot whose status is missing (the importer writes every election
NOT_STARTED) or one the lifecycle can't produce, such as a stop on a channel
that never started or a start on a channel the seal ignores, is
`indeterminate`: it fails with `status_missing` and never counts as taking
voting. `voting_closed` shows each close. At least one election must have taken
voting. Generated but unpublished drafts and retired styles do not add required
boxes.

A successful invocation appends `ReadinessVerified` to the official event log
as a `USER` event under the authenticated account; a failed check does not. In the existing **Logs** tab, filter statement kind to
`ReadinessVerified`, open the entry and correlate its report with the returned
reference. Export CSV/PDF logs through the existing export action. Keep the
complete JSON alongside the exports.

For the ERT/FTL procedure, compare the closed, sealed FTL event with the official
event, then archive FTL. When the official event's scheduled lockdown starts,
confirm its read-only lockdown status and retain `LockdownChanged`, then run:

```bash
step-cli step readiness-check \
  --official "$OFFICIAL_EVENT_ID" \
  --tested "$TESTED_EVENT_ID" \
  > readiness-at-lockdown.json
```

Here `$TESTED_EVENT_ID` must still identify FTL. Inspect the command exit status
and retain the second `ReadinessVerified` reference alongside the first report
and both events' exported logs in the FTL evidence folder. The readiness verdict
does not require lockdown; verify the reported official `locked_down` value is
`true` for this second execution. ERT has its own evidence folder, including its
tally; FTL has no tally.

An intentional new invocation is a new snapshot. Neither invocation opens voting, clears ballots, changes seals or
replaces the operational approval procedure.
