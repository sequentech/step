---
title: Election Test Explorer migration plan
---

<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Election Test Explorer migration plan

**Status:** the native drivers are retired. The core, plurality and stack lanes run the `.robot` stories with step-robot (`packages/step-robot`), which writes Explorer data for every lane, and CI publishes one Explorer for every shard. The browser lane still runs with Robot Framework and its output is converted for the Explorer. The plan below is kept for its record.

Start on release/10.1 (Step #4999). Do not change OVCS until the pilot proves the interface. Use the repo's existing Rust, Node and browser tooling. The Explorer does not require Storybook, a public website, a database, or new hosted infrastructure.

## Pilot: five ballots elect two council members

1. Preserve the scenario's narrative, stable identifier, inputs and independently specified outcomes: 1,000 eligible voters, five ballots, zero blank/invalid, Alice 4, Bob 3, Carol 1, with Alice and Bob elected in order. Keep the existing tests and strict coverage authoritative during parity work.
2. First move the persisted tally assertion and its safe result into Rust on the real existing execution path. Then move the setup and lifecycle (import, ceremony, publication, open, vote, close, tally) to the stand-alone Rust runner using the same disposable stack and real service interfaces. No test code can switch to a mock silently. Deliberately fail the expected tally to demonstrate assertion failure.
3. Emit a versioned run manifest with the scenario ID, build, status, steps, durations and explicitly registered artifact paths. Write live snapshots atomically and retain a final failure result. Render the same data in the standalone Explorer package. Initially expose approved synthetic results only. Raw logs, credentials, ballot openings, keys, census data and database dumps must not be published.
4. In Codespaces, launch against the disposable test stack and privately forward only the Explorer port. Verify a fresh Codespace can show live progress. Next add actual headed Chromium viewing for a real browser story; steps alone are not a substitute for live visual replay. Link a real portal for inspection only if login and access work with the preview setup.
5. In Actions, publish a downloadable, read-only Explorer bundle only after the existing artifact scan. Open the extracted index without a server. A failed case should remain inspectable without treating a packaging or scan failure as a test pass. Show what was produced, not an invented report. Add the product-created tally archive and individually downloadable PDF/HTML as the runner gains safe export support. Keep any re-importable demo configuration separate from run output; verify an actual round-trip before labeling it importable.

## Removing Robot

Port one lane at a time. Preserve readable scenario definitions outside the runner, exact identities, branch-specific expectations and independently known outcomes. Benchmark the same images and fixtures with cold and cached CI, separating compilation, stack startup and execution. Before removing Robot and the Python tooling unique to the battery, replace its XML coverage input and prove the replacement still catches missing, skipped and duplicate cases and lost field/value coverage. Keep the 1,010-case baseline for 10.1. Port OVCS only after its separate baseline and branch-specific behavior can be checked.

The manifest and viewer are reusable building blocks for a larger system. That system can index the same CI outputs later, without introducing a separate testing DSL, duplicating artifacts, or making live runs accessible publicly.

### Coverage handover

A native result replaces a Robot case only when it runs the same release code
at the same layer (core, service stack, or real browser), uses equivalent
inputs, and asserts the same behavior. A configuration read-back is not a
replacement for a voting and tally scenario. A core assertion is not a
replacement for a browser assertion.

- Keep the current Robot workflow required while migrating the core,
  stack and browser lanes. Store each native case's stable ID and exact
  original suite/case identity separately from its human-readable description.
- Compare native and Robot results on the same revision. Preserve the existing
  family and field/value coverage ledger, including branch-specific exclusions.
  Unmapped, duplicate, skipped and failing cases must not count as migrated.
- In order: complete the ballot and tally core families; migrate the service
  journeys on the same disposable stack; then migrate the real Admin and
  Voting Portal journeys with the existing browser tooling. Do not replace a
  UI journey with a simulated screen snapshot.
- Only remove the Robot runtime, XML reporting and battery-specific Python
  after every baseline case is accounted for by a passing replacement and
  the replacement gate fails deliberately on missing or skipped cases.
