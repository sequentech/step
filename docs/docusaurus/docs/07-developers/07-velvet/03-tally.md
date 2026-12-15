---
id: velvet_tally
title: Tally Engine
sidebar_position: 3
---

<!--
SPDX-FileCopyrightText: 2025 Sequent Tech <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

# Tally Engine

The tally engine is the core component responsible for counting votes and determining election results.

## Overview

The tally engine processes decoded ballots using a specified counting algorithm to produce:

- Vote totals for each candidate
- Percentage of votes received
- Valid, invalid, and blank vote counts
- Extended metrics for analysis
- Winner determination (if applicable)

## Architecture

The tally engine is implemented in the `do_tally` pipe and consists of:

- **Tally struct** - Holds ballot data, contest configuration, and census information
- **Counting algorithms** - Pluggable algorithms that implement different electoral systems
- **Result aggregation** - Combines results from multiple areas or districts
- **Metrics tracking** - Records detailed statistics about the voting process

## Ballot Processing

Ballots go through several stages:

1. **Validation** - Check if ballots are valid, invalid, or blank
2. **Counting** - Apply the counting algorithm based on the electoral system
3. **Aggregation** - Combine results from multiple voting areas
4. **Metric calculation** - Compute percentages and statistics

## Invalid Votes

The tally engine handles valid, blank, declined, and invalid ballots:

- **Explicit invalid** - Voter intentionally marked ballot as invalid
- **Implicit invalid** - Ballot is invalid due to errors (e.g., overvoting)
- **Explicit blank** - Voter selected the contest's explicit blank candidate
- **Implicit blank** - Ballot has no selections
- **Declined** - Ballot is covered by decline-to-vote policy and is not counted
  as valid, invalid, or blank at contest level

Invalid vote handling can be configured per election.

Blank votes are a subset of valid votes. In result data,
`total_valid_votes` is every ballot that is not invalid and not declined,
including explicit and implicit blank votes. Votes for candidates are
`total_valid_votes - total_blank_votes`. A ballot that selects the explicit
blank candidate together with a regular candidate is treated as an implicit
invalid vote, not as a blank vote.

## Extended Metrics

The tally engine tracks detailed metrics including:

- Total ballots cast
- Number of valid ballots
- Number of invalid ballots (explicit and implicit)
- Number of blank ballots
- Voter participation rates
- Per-candidate vote distributions

## Result Structure

Tally results include:

```rust
ContestResult {
    contest: Contest,
    census: u64,
    auditable_votes: u64,
    total_votes: u64,
    total_valid_votes: u64,
    total_invalid_votes: u64,
    total_blank_votes: u64,
    candidate_result: Vec<CandidateResult>,
    extended_metrics: ExtendedMetricsContest,
    // ... percentage fields
}
```

Each candidate result contains:

```rust
CandidateResult {
    candidate: Candidate,
    total_count: u64,
    percentage_votes: f64,
}
```

## Configurable tally operations

The tally engine can be configured to perform different operations at **contest** and **area** level. This is controlled by the `tally_operation` setting, which determines whether ballots are processed in detail or results are just aggregated.

### Available operations

The `tally_operation` value must be one of the variants of the `TallyOperation` enum:

- **`process-ballots-all`** (`TallyOperation::ProcessBallotsAll`)
  - Processes all ballots in the scope (contest or area).
  - Produces full candidate results and participation statistics.
- **`aggregate-results`** (`TallyOperation::AggregateResults`)
  - Does **not** re-process ballots.
  - Aggregates candidate results that were already computed in lower-level areas.
- **`skip-candidate-results`** (`TallyOperation::SkipCandidateResults`)
  - Processes ballots only to compute participation statistics.
  - Does **not** generate candidate-level results in that scope.

### Contest-level configuration

At contest level, the tally operation is read from the contest `annotations` JSON as the `tally_operation` key:

- **Location**: `contest.annotations["tally_operation"]`
- **Type**: string
- **Allowed values**: `"process-ballots-all"`, `"aggregate-results"`, `"skip-candidate-results"`

If `tally_operation` is **not present**, empty, or contains an unknown value, the engine falls back to a default that depends on the counting algorithm (`CountingAlgType`):

- For **preferential (ranked-choice)** algorithms (`instant-runoff`, `borda`, `borda-nauru`, `borda-mas-madrid`, `pairwise-beta`, `desborda`, `desborda2`, `desborda3`):
  - **Default contest operation**: `process-ballots-all`
- For **non-preferential** algorithms (e.g. `plurality-at-large`, `cumulative`):
  - **Default contest operation**: `aggregate-results`

This behavior is implemented by `get_contest_tally_operation`, which parses `tally_operation` and falls back to `CountingAlgType::get_default_tally_operation_for_contest()` when needed.

### Area-level configuration

At area level, the tally operation is configured via the `area_annotations` associated with each `BallotStyle` and the area identifier:

- **Source**: the `BallotStyle` entry whose `area_id` matches the area being tallied.
- **Location**: `ballot_style.area_annotations.tally_operation`
- **Type**: string
- **Allowed values**: same as contest level – `"process-ballots-all"`, `"aggregate-results"`, `"skip-candidate-results"`.

If no matching `BallotStyle` is found for an area, or if `tally_operation` is missing/invalid in `area_annotations`, the engine uses a default that also depends on the counting algorithm:

- For **preferential (ranked-choice)** algorithms:
  - **Default area operation**: `skip-candidate-results`
- For **non-preferential** algorithms:
  - **Default area operation**: `process-ballots-all`

This behavior is implemented by `get_area_tally_operation`, which selects the corresponding `BallotStyle`, queries its `area_annotations`, and falls back to `CountingAlgType::get_default_tally_operation_for_area()`.

### Summary of defaults

| Counting algorithm type     | Contest default        | Area default              |
| --------------------------- | ---------------------- | ------------------------- |
| Preferential (ranked-choice)| `process-ballots-all`  | `skip-candidate-results`  |
| Non-preferential            | `aggregate-results`    | `process-ballots-all`     |

When in doubt or when configuration is missing, the tally engine will always choose a safe default based on the counting algorithm, so tallying can proceed even without explicit `tally_operation` settings.

## Cast vote status guard

Each ballot in the election event's ballot box carries a status (`pending`,
`valid` or `rejected`, which the portals show as `in-progress`, `valid` and
`discarded`). Ordinary election events accept ballots as `valid`. A Datafix
ballot is accepted as `pending` and becomes `valid` or `rejected` through
`process_cast_vote`. A ballot whose `SetVoted` request could not be delivered,
whose outcome is ambiguous, or that VoterView answered with a SOAP fault, stays
`pending` and is retried automatically by the `review_cast_votes` beat.

VoterView can also refuse `SetVoted`: it answers that the voter has already
voted, or it rejects the request. An "already voted" answer that follows an
earlier `SetVoted` for the same voter that ended without a usable reply
confirms that earlier request, and the ballot becomes `valid`. Any other
refusal follows the event's `datafix:set_voted_conflict_policy` annotation:

| Value | Outcome |
| ----- | ------- |
| `hold-for-review` (default) | The ballot stays `pending` and the beat sends `SetVoted` again. It becomes `valid` once VoterView accepts it, and `rejected` if an operator disables the voter. |
| `validate-and-reconcile` | The ballot becomes `valid`, and the next reconciliation reports the conflict. |
| `discard` | The ballot becomes `rejected`. |

Only `valid` ballots are extracted. To avoid silently under-counting, a tally
session refuses to proceed while its election and area contain a `pending`
ballot. A second check runs immediately before ballot extraction.

Wait for `pending` ballots to drain, then re-run the tally. A ballot that stays
`pending` needs an operator to investigate why `SetVoted` keeps failing to
be delivered, keeps ending in an ambiguous outcome or a SOAP fault, or is held
by the `hold-for-review` policy. The electoral log records each attempt. See
the Datafix / VoterView integration reference in the `beyond` repository
(`docs/docusaurus/docs/engineering/datafix_voterview_integration.md`) for the
state machine and runbook.

## Location

Tally engine implementation: `/packages/velvet/src/pipes/do_tally/`

*Further documentation to be added.*
