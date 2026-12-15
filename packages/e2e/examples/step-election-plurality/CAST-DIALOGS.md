<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Native Voting Portal cast dialog comparison

```sh
scripts/e2e/run.sh --suite rust-cast-dialogs
scripts/e2e/run.sh --suite rust-cast-dialogs --cast-case PC-07
# PC-08 uses the established native demo path:
scripts/e2e/run.sh --suite rust-pc08-browser
```

PC-01 through PC-07 and companions PC-08a, PC-08b, PC-04c and PC-07c use a fresh private Compose stack without publishing new
ports. They use the existing release CLI, Playwright, audit verifier and tally,
just as the PC-08 native demo does. Rust checks the five published settings,
stops the browser until it has verified the challenge and zero stored ballots,
then checks the fresh receipt against the sole valid stored ballot and verifies
the tally. The browser independently checks the candidate order, review mark
and Audit location, the actual first dialog (or direct receipt), and no second
dialog. Outputs for PC-01 through PC-07 have status manifests only; challenge
openings, browser traces, screenshots and identifiers are not exported.

The legacy Robot suite remains required for every row. In particular, it
still owns the altered-opening negative check, the extra PC-08 browser
screenshots, and other browser smoke and kiosk journeys. The native
comparison does not replace those checks. Isolated Chromium contract tests
check the expected and rejected dialog transitions, not the full election;
full release-stack comparison remains necessary.
