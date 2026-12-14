<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Optional native PC-08 Actions comparison

The optional CI job is enabled only when the `native_pc08_compare` dispatch
input is explicitly selected. The pinned Playwright client/server
has rendered a page inside an isolated Docker container with networking
disabled; the complete election journey has not been run in Actions.

## Reuse the same run's release build

1. Dispatch the existing `robot-election.yml` with `native_pc08_compare` set
   to true. The sibling requires a successful build and waits for the Robot
   shard artifacts, but neither the default PR matrix nor its coverage gate
   waits for it. Its dedicated concurrency group leaves ordinary runs alone.
2. Check out the same SHA and use the existing binary and image tags from the
   shared build job. Download the three same-run artifacts
   `robot-election-10-1-binaries`, `robot-election-10-1-stack-images`, and
   `robot-election-10-1-overlay-images`. Restore executable bits and load the
   two archives back into Docker using the same launcher as the browser shard.
   Reuse its Voting Portal image; do not run a separate portal build.
3. Build only `driver` and `portal-browser` from the optional native Compose
   overlay after loading the release images. Use the same
   `STEP_E2E_RUNTIME_IMAGE` as the shared build and the pinned Playwright Node
   package and Chromium image. Allow the Job's runner only its existing Docker
   capacity; the self-contained Compose project has no host ports. Use a unique
   run/attempt/case-specific `STEP_E2E_PROJECT` and clean output location, then
   run `scripts/e2e/run.sh --suite rust-pc08-browser --skip-images --skip-build`
   without `--keep`. This reuses built Rust binaries, including the release
   opening verifier, instead of compiling another suite on the runner.
4. With the existing artifact scanner and Explorer exporter, upload a separate
   private native PC-08 result with the usual short retention. Surface its
   passed/failed stages in the Actions job summary. Never upload the browser
   scratch space, audit openings, receipt IDs, real voter data, or any raw
   browser logs. Do not publish a site. Keep the baseline Robot artifact and
   coverage report separate and continue to require the existing gates.

## What counts as comparison evidence

The job checks both scanned Explorer reports are from this exact build and
both reported pass with their unmarked ballot capture. This is a comparison
of the recorded evidence, not automatic pixel or stage parity. For human
review, inspect both browser versions, each implementation’s milestones, and
the asserted ballot count and candidate totals. Compare the unmarked ballot content
and candidate order, not pixel hashes across Chromium releases. The native
result must reflect actual Voting Portal login, review, audit and cast, as
well as persisted receipt/tally checks; a browser connectivity smoke is not
enough. Review remaining differences, including Robot's altered-opening
negative control and its richer diagnostics, before proposing any coverage
substitution. Keep the native job informational until those checks have passed
and replacement has been separately approved.
