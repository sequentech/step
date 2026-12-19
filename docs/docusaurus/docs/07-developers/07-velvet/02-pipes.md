---
id: velvet_pipes
title: Pipes
sidebar_position: 2
---

<!--
SPDX-FileCopyrightText: 2025 Sequent Tech <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

# Pipes

Pipes are the fundamental processing units in Velvet. Each pipe performs a specific transformation or operation on election data.

## Overview

Pipes are designed to be composable and chainable, allowing complex workflows to be built from simple, focused components. Each pipe:

- Takes input from a specified directory
- Performs a specific operation
- Writes output to a designated directory
- Logs its execution

## Available Pipes

### decode_ballots

Decodes encrypted ballots into plaintext votes that can be tallied.

**Location**: `/packages/velvet/src/pipes/decode_ballots/`

*Documentation to be added.*

### do_tally

Executes the counting algorithm on decoded ballots to produce tally results.

**Location**: `/packages/velvet/src/pipes/do_tally/`

#### Ties and lots

A tie is settled by the contest's tie-breaking policy
(`tally_configuration.tie_breaking_policy`, `random` by default) in two
places:

- **A full instant-runoff tie**: every remaining candidate has the same
  votes in a round (see [Instant-Runoff Voting](05-instant-runoff.md#winner-tie)).
- **A tie for the last seats of a count**: in a plurality contest, an area or
  aggregate breakdown, or any result counted without runoff rounds, more
  candidates tie for the last seats than there are seats left. The
  candidates with more votes are elected; the tie decides the rest.

With `random` a lot draws the winner: one tied candidate per seat, one draw
after the other among those not drawn yet. With `external-procedure` no tied
candidate is elected; the result records the pending tie
(`pending_tie_resolution`), and Windmill pauses the tally until an
administrator records the decision, which the next run applies.

A contest nobody voted in (no ballots, or none for a candidate) is no
exception: every candidate it can elect ties at zero votes for its seats,
so `random` draws the seats by lot and `external-procedure` leaves them empty
and pauses the tally like any other tie.

Windmill offers the administrator the ties of contest results only. A tie
for the last seats of an area, an area's aggregate, a tally sheet or a
channel breakdown under `external-procedure` is recorded as pending in that
result, its seats stay empty, and the tally does not pause for it: the
contest's own result is what is resolved, and a resolution names the
contest's tied candidates, so it fills a breakdown's seat only when the
breakdown has the same tie.

Every lot is drawn from a 32-byte seed by the procedure
`velvet-lot-v1:sha256-chacha20-rejection` (`do_tally/lot.rs`): the key of
each draw is SHA-256 over the procedure name, the seed, the contest's scope
(`election__<id>/contest__<id>`), the round (none for a seat tie), the tied
candidates' votes and their ids sorted; a ChaCha20 stream under that key
picks the index among the sorted ids by rejection sampling. A tie for
several seats is drawn once per seat, each draw among the tied candidates
the earlier ones left. The same seed draws the same candidates in every
run, and the same tie draws the same candidate in a contest and its area
breakdowns.

Every record names the procedure that drew it, and velvet redoes a draw
(a carried tie, or a record an auditor checks) by the procedure its record
names (`LotAlgorithm` in `do_tally/lot.rs`). A later procedure is added
under a new name and becomes the one new draws use; velvet keeps every
procedure it ever recorded, drawing exactly as before, so a rerun of a
tally session that holds ties drawn by an earlier procedure still replays
them. A procedure name velvet does not know is an error, never a draw by
another procedure.

The seed comes from the do-tally pipe's configuration, so a recorded tally
can be replayed:

```json
{"id": "do-tally", "pipe": "DoTally", "config": {"lot_seed": "<64 hexadecimal digits>"}}
```

Without `lot_seed` (or with a `null` config) do-tally draws a fresh seed from
the operating system's random generator when the tally runs. Windmill never
passes one: every run of a tally draws its new lots from a fresh seed, so
nobody can work out a draw from a seed already published.

#### Draws carried from an earlier run

A rerun of a tally session (the next run after more ballots arrive, a
recount, the rerun after an administrator resolves an external tie, a run
that forces new results) keeps the draws of the ties any earlier results of
the session already settled by lot, not only its previous results: a tie
that a run drew, that a later run did not meet (a tally sheet changed it)
and that comes back (the sheet was withdrawn) keeps the candidates drawn
then. Of two draws of the same tie the newest results' is carried. Windmill
passes them in the do-tally configuration:

```json
{"id": "do-tally", "pipe": "DoTally", "config": {"carried_ties": [
  {"scope": "election__<id>/contest__<id>", "result": "election__<id>/contest__<id>",
   "contest_id": "<id>", "round": null, "vote_count": 12, "seats": 1,
   "tied_candidate_ids": ["2b1c...", "9f0e..."], "chosen_candidate_ids": ["9f0e..."],
   "origin": {"algorithm": "velvet-lot-v1:sha256-chacha20-rejection",
     "seed": "5d0c...", "results": "<results event id>"}}]}}
```

A tie identical to a carried one (the same result, that is the contest, an
area, an area's aggregate, a tally sheet or a channel breakdown; the same
round, votes, seats and sorted tied candidates) elects the candidates drawn
then, and each of its draws records where it came from (`carried_from`: the
procedure, the seed that drew it and the results that did). A new or changed
tie is drawn from the run's own fresh seed. Before counting anything,
do-tally redraws every carried tie from its origin's seed and refuses the
tally if the draws differ, or if two carried ties disagree on the same tie.
A carried tie keeps its first origin, so every draw leads back to the
results and seed that drew it. Before it passes them, windmill checks each
carried tie's origin: the results event it names must be one of the tally
session's, and the seed and procedure must be the ones that results event's
lots record; otherwise the run fails with an error naming the tie.

Only what was published is carried:

- A run that fails after do-tally but before windmill saves its results
  (rendering the reports, storing the results, any error that rolls the run
  back) leaves no results event, so its draws were never published and are
  not kept: the retry draws those ties again, from its own fresh seed.
- A new tally session draws fresh: only the reruns of one session carry its
  draws, so a second tally session of the same election draws every tie from
  its own seed.

Windmill reads the lots of every results event of the session on each run,
and fails the run if one is missing. Nothing deletes a single results event:
the stored results reference it (`ON DELETE RESTRICT`), no Hasura role may
delete it, and the only code that deletes results events is the deletion of
the whole election event, which deletes its tally sessions with them. A
results event of a live tally session is therefore assumed to stay; one
removed by hand from the database fails every later run of its session
rather than letting it draw those ties again.

The record is part of the output:

- `velvet-do-tally/lot.json`: the seed of the run and where it came from
  (`config` or `os`), the ties carried in (`carried_ties`) and every tie the
  run settled by lot, drawn or carried (`ties`, in the form above). Replay a
  run with its `seed` as `lot_seed` and its `carried_ties`. Windmill stores
  the file in the `annotations` of the results event the run produced
  (`lot`), and every later run of the session carries its `ties`, naming
  that results event as the origin of the ties it drew.
- `process_results.lot` of an instant-runoff contest result, and
  `tie_break.lot` of a result with a tie for its last seats: the procedure,
  the seed, the scope, the result (`result`, its folder in the output) and
  every draw (`draw_index`, `contest_id`, `round`, `vote_count`, `seats`,
  `seat`, `tied_candidate_ids` sorted, `chosen_index`,
  `chosen_candidate_id`, and `carried_from` for a carried draw).
- `tie_break` of a contest result (absent without such a tie):
  `tie_breaking_policy`, `seats`, `vote_count`, `tied_candidate_ids`,
  `elected_candidate_ids`, `tie_resolutions` and `pending_tie_resolution`.

Windmill stores `process_results` and `tie_break` in the `annotations` of
the `results_contest` and `results_area_contest` rows, and the tally archive
holds the whole output. Results written before these fields existed read as
having none.

Example of a recorded draw (a plurality tie for the second of two seats):

```json
"tie_break": {
  "tie_breaking_policy": "random",
  "seats": 1,
  "vote_count": 12,
  "tied_candidate_ids": ["2b1c...", "9f0e..."],
  "elected_candidate_ids": ["9f0e..."],
  "tie_resolutions": [{"round_number": null, "tied_candidate_ids": ["2b1c...", "9f0e..."],
    "vote_count": 12, "method_used": "Random", "resolved_by_candidate_id": "9f0e..."}],
  "pending_tie_resolution": null,
  "lot": {
    "algorithm": "velvet-lot-v1:sha256-chacha20-rejection",
    "seed": "5d0c...",
    "scope": "election__<id>/contest__<id>",
    "result": "election__<id>/contest__<id>",
    "draws": [{"draw_index": 0, "contest_id": "<id>", "round": null, "vote_count": 12,
      "seats": 1, "seat": 0, "tied_candidate_ids": ["2b1c...", "9f0e..."],
      "chosen_index": 1, "chosen_candidate_id": "9f0e..."}]
  }
}
```

Windmill records the tie of a paused tally as a `tally_session_resolution` of
type `irv_tie_break` for any counting algorithm: the stored value predates
plurality ties and stays, as the database constraint and the admin portal
know it (the Rust variant is `TallySessionResolutionType::TieBreak`).

A tie for several seats left to an external procedure has one record per
seat, each for the candidates the earlier seats left; velvet applies a
decision only to the same tied candidates (round none). A rerun keeps a
pending record only for the same tie (round, sorted tied candidates and
votes) and creates one otherwise. A record becomes `superseded`, kept for
the audit trail but never applied nor decided again, when:

- the administrator changes the decision of an earlier seat or round of the
  contest: every later record of the contest, resolved or pending, is set
  aside (its `annotations.superseded` names the revised record), and the
  rerun waits for those seats again in new records, so changing the earlier
  decision back never brings a set-aside decision back without a pause; a
  submission that also decides one of those later records is refused;
- a rerun no longer meets the tie a pending record waits for (it names the
  results event in `annotations.superseded`).

"Later" is the order the records were created in; records created at the
same instant, or without a time, follow the count (a later round after an
earlier one, the last seats after every round, of one tie the seat with fewer
tied candidates), then their ids. Every later record is set aside, whether or
not the latest results still apply the revised decision: the stored results
do not say which recorded decisions a count applied (an instant-runoff result
lists the decisions it was given), so the tie lineage is not known when the
revision is submitted. With the same ballots this costs nothing, since every
revision sets aside all records after it and every rerun the waiting records
it no longer meets, so a record still live is one the latest results apply.
Only a record left from before records were set aside, or a tie the ballots
no longer produce, can be live yet unused; revising it changes no seat but
makes the tally ask again for the later seats. It never applies a wrong
decision. The admin portal lists every resolved record as revisable, also
while a later seat of its contest waits, and warns, when one is revised, how
many later records the change sets aside.

Each set-aside is in the election event's electoral log as a
`TallyTieResolutionsSuperseded` entry per contest: the records set aside and
the record whose revision set them aside (the administrator's act, logged
with the revision), or no record when a rerun no longer meets their ties (the
system's).

A submission without any decision is refused: it would change nothing, yet
resume or recount the tally.

The status needs migration `1796360000000_tally_session_resolution_superseded`
before the new Windmill and Harvest run; its `README.md` gives the rollout
order. A status the running version does not know is read as not applicable:
the record is skipped, with a warning, rather than failing the session.

### generate_db

Creates a SQLite database containing the tally results for efficient querying and reporting.

**Location**: `/packages/velvet/src/pipes/generate_db/`

*Documentation to be added.*

### generate_reports

Produces PDF and CSV reports containing election results in human-readable formats.

**Location**: `/packages/velvet/src/pipes/generate_reports/`

*Documentation to be added.*

### mark_winners

Analyzes tally results to determine which candidates have won according to the electoral rules.

**Location**: `/packages/velvet/src/pipes/mark_winners/`

Publishes the winners the count decided, in `winners.json` beside each
result: for an instant-runoff contest, the winner of the last round (by
majority or by the recorded lot), and nobody while its tie waits for an
external procedure; for any other result, the candidates elected by votes
and those the tie-break of its last seats elected
([Ties and lots](#ties-and-lots)). The explicit blank and explicit invalid
options never win. Winning positions follow the votes, then the name.

### vote_receipts

Generates individual vote receipts that voters can use to verify their votes were counted.

**Location**: `/packages/velvet/src/pipes/vote_receipts/`

*Documentation to be added.*

## Pipe Configuration

Pipes are configured through the Velvet configuration file, which defines:

- The execution order of pipes
- Pipe-specific configuration options
- Input and output directories

Example configuration:

```json
{
  "version": "0.0.0",
  "stages": {
    "order": ["main"],
    "main": {
      "pipeline": [
        {
          "id": "decode-ballots",
          "pipe": "VelvetDecodeBallots",
          "config": {}
        },
        {
          "id": "do-tally",
          "pipe": "VelvetDoTally",
          "config": {
            "invalidateVotes": "Fail"
          }
        }
      ]
    }
  }
}
```

## Implementation

Each pipe implements the `Pipe` trait, which defines:

- `exec()` - Main execution method
- `input()` - Load and validate input data
- `output()` - Write results to output directory

This trait-based design ensures consistency across all pipes and makes it easy to add new pipes to the system.
