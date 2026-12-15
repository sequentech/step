<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Native OVCS election test pilots

Both stories use the OVCS CLI and product interfaces in a disposable Compose
project. The shared stack bootstrap is still Python. Robot still runs as the
authoritative coverage gate, including these stories.

| Rust suite | Existing case | What the native story checks |
| --- | --- | --- |
| rust-plurality | plurality.robot | Import, synthetic electorate, two-trustee ceremony, publish/open, five independent authenticated portal casts and matching receipts, close/tally, persisted turnout, candidate totals (Alice 4, Bob 3, Carol 1), and elected order. |
| rust-revote-contract | battery/access/revote-limit.robot, first two cases | One synthetic voter; persisted limit of two ballots, online enabled and kiosk disabled, no grace, and cast confirmation; automatic ceremony and publication; published limit of two, no grace, and a one-mark contest. |

The revote contract story does not cast a ballot or verify a rejected third
attempt or results. The separate opt-in suite
`scripts/e2e/run.sh --suite rust-revote-stack` runs all four OVCS revote
cases with independent events, including replacement through tally and
the missing-limit case. Neither this nor the service trial substitutes
for the baseline. The reports contain assertion statuses, not raw imported
documents or service responses.
A full battery run also starts a sibling native job; targeted dispatches skip it.

Run from the repository root with Docker available:

    scripts/e2e/run.sh --suite rust-revote-contract

This starts a fresh disposable stack; use a separate output directory from any
prior plurality run. The launcher prints the directory for the run. Pass its
explorer subdirectory to the Explorer to browse the timeline.

## Optional OVCS publication contracts

Run `scripts/e2e/run.sh --suite rust-event-contracts` from the repository
root on a disposable Docker host. This explicit suite is not part of the
default run or required CI. It does not replace Robot coverage.

The three suites under `scripts/e2e/robot/battery/event/` map one-to-one by
title into `contracts.json`: candidates (44), event-record (25), and
event-presentation-details (44). Two further cases verify stored voting-channel flags from voting-channels.robot. Each typed case points to a shared OVCS
`configured-events.json` fixture (A, B, C, D, G or H). The runner imports
each fixture once, completes a ceremony for A before publishing, and reads
the real stored rows and published style. Results are separate Explorer
records under the run's explorer directory. A failure in a shared stage
marks all its dependent cases failed. The checks cover stored and published
values, not browser behavior or execution of the scheduled policies.

## Optional election, contest and publication contracts

Run `scripts/e2e/run.sh --suite rust-election-contracts` separately.
The typed cases in `election-contracts.json` select 15 election_stack,
5 contest_stack and 41 publication_stack cases. They use the original
OVCS election/stack-events.json overlays, plus the inline "allowed" variant
from publication_stack.robot. Import-only fixtures do not start a ceremony
or publish. The contest-south tie-break check explicitly publishes, as do
the fixtures marked for publication.

54 titles match the 55-case release/10.1 batch. OVCS checks slate IDs and
names without the release-only metadata. Six further branch-specific tests
cover two candidate layouts, one election timezone, planned closes with
and without a timezone, and the allowed over-vote encoding. These are
opt-in service checks, not a claim of parity with the entire Robot suite.

## Optional import, voting and access checks

Use a fresh disposable stack per command:

    scripts/e2e/run.sh --suite rust-import-checks
    scripts/e2e/run.sh --suite rust-voting-checks
    scripts/e2e/run.sh --suite rust-access-checks

The import suite follows all 76 OVCS settings-refused-at-import cases.
One unchanged control must import; each refused election must be absent
by its synthetic external ID. For the 57 task refusals, both the step and
the specific reason must be in the same fresh failed task log entry.
Raw logs, CLI answers and request bodies are not exported.

Voting checks cover four transitions each before and after publication,
and two online ballot channel decisions. Access checks follow A1–A10,
including the OVCS A6 outcome: missing initialization blocks opening
but does not prevent closing. Both use the synthetic voter's own ballot
list, not a release-only administrator table.

## Validating all optional cases as one trial

On an exclusive, disposable Linux Docker host with the normal backend E2E
prerequisites and Node 20+, run `scripts/e2e/validate-service-trial.sh`
from a clean checkout. It builds once, then runs five independent Compose
projects sequentially using those same binaries and images. A fresh results
directory and commit SHA bind the 115 event, 61 election, 76 import, 10
voting and 10 access records. Budget for five stack startups plus up to
30 minutes of driver time each. Never run alongside another image build.

The script returns nonzero for any lane failure, changed checkout, missing,
duplicate, unexpected, stale, failed or unfinished record, failed export
or failed artifact scan. A partial private report can still help diagnose
failures. Do not share the source output tree, including Compose files or
logs. This opt-in trial neither runs nor substitutes for the required
465 native cases, the separate browser capture or the Robot baseline.

## OVCS settings and publication readback

Run `scripts/e2e/run.sh --suite rust-authoring` only on a disposable
stack. Sixteen tenant settings use an administrator session and restore
the original column. Two results website cases refresh the index, check
its election event and enabled flag, and verify the stored configuration.
This separate suite does not cover audit log exports, use a browser,
or contribute to the default count or the optional 272-case trial.
