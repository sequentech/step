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

Every lot is drawn from a 32-byte seed by the procedure
`velvet-lot-v1:sha256-chacha20-rejection` (`do_tally/lot.rs`): the key of
each draw is SHA-256 over the procedure name, the seed, the contest's scope
(`election__<id>/contest__<id>`), the round (none for a seat tie), the tied
candidates' votes and their ids sorted; a ChaCha20 stream under that key
picks the index among the sorted ids by rejection sampling. The same seed
draws the same candidates in every run, and the same tie draws the same
candidate in a contest and its area breakdowns.

The seed comes from the do-tally pipe's configuration, so a recorded tally
can be replayed:

```json
{"id": "do-tally", "pipe": "DoTally", "config": {"lot_seed": "<64 hexadecimal digits>"}}
```

Without `lot_seed` (or with a `null` config) do-tally draws a fresh seed from
the operating system's random generator when the tally runs. Windmill passes
none on a first run; a rerun after an administrator resolves an external tie
reuses the seed the previous run recorded.

The record is part of the output:

- `velvet-do-tally/lot.json`: the seed of the run and where it came from
  (`config` or `os`).
- `process_results.lot` of an instant-runoff contest result, and
  `tie_break.lot` of a result with a tie for its last seats: the procedure,
  the seed, the scope and every draw (`draw_index`, `contest_id`, `round`,
  `vote_count`, `tied_candidate_ids` sorted, `chosen_index`,
  `chosen_candidate_id`).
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
    "draws": [{"draw_index": 0, "contest_id": "<id>", "round": null, "vote_count": 12,
      "tied_candidate_ids": ["2b1c...", "9f0e..."], "chosen_index": 1,
      "chosen_candidate_id": "9f0e..."}]
  }
}
```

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
