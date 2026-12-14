<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Native 10.1 election test pilots

These stories use the release CLI and product interfaces in a disposable Compose
project. The shared stack bootstrap is still Python. Robot still runs as the
authoritative coverage gate, including these stories; this does not migrate OVCS.

| Rust suite | Existing case | What the native story checks |
| --- | --- | --- |
| rust-plurality | plurality.robot | Import, synthetic electorate, two-trustee ceremony, publish/open, five independent authenticated portal casts and matching receipts, close/tally, persisted turnout, candidate totals (Alice 4, Bob 3, Carol 1), and elected order. |
| rust-event-contracts | event-record, event-presentation-policies, event-presentation-details, candidates | Import eight named event fixtures once each, publish, then read the persisted event and candidates and the real ballot style. Another nine configurations exercise stored elections, contests, slate IDs and published settings, including exact slate member order after import. The same lane checks 16 reversible tenant settings with the tenant administrator token and two results website settings written via step-cli. Four channel cases compare persisted flags and accepted or refused portal API ballots, including the valid count. Five more imports check ceremony reference remapping, recognized policies and omitted or empty permission labels. All 240 cases check product fields, not what a browser displays. |
| rust-import-checks | settings-refused-at-import | Import one unchanged control and 61 variations including slate configuration errors. Check the exact refusal reason and verify that no election was stored for each refused input. Then check eight election status transitions before and after publication. |
| rust-mayoral | areas, ceremony, sheets, tally_configuration | 28 service cases plus 13 end-to-end area counts and 12 contest tally cases (ties, permitted blank and over-vote rules, acclamation, winners, tally policies). Read actual published area styles, check the trustee ceremony records, submit and review paper counts and inspect tally configuration. The 13 counted rows cast nine ballots each, inspect stored area and contest results and verify the winner. The area background uses --seed, then STEP_ROBOT_BACKGROUND_SEED, then 1; replay the same sample with --suite rust-mayoral --seed N. These are service-level elections, not browser checks. |
| rust-revote-contract | mandatory combined revote contract | Verify stored and published limits and policies on the same event as before. |
| rust-revote-stack | battery/access/revote-limit.robot, all three cases | One synthetic voter; persisted limit of two ballots, online enabled and kiosk disabled, no grace, and cast confirmation; automatic ceremony and publication; published limit of two, no grace, and a one-mark contest. The same lane runs A1–A10 in the voting portal API with one synthetic login per row. |

The optional revote stack suite runs three isolated synthetic events. The third signs in
one of two eligible voters, accepts Alice then Bob, rejects Carol at the
two-ballot limit, checks both persisted receipts and tallies Bob alone.
Each event has a separate Explorer record. No raw ballots or service
responses are exported. Keep the Robot gate until stack parity is verified.

Run from the repository root with Docker available:

    scripts/e2e/run.sh --suite rust-event-contracts
    scripts/e2e/run.sh --suite rust-import-checks
    scripts/e2e/run.sh --suite rust-revote-contract
    scripts/e2e/run.sh --suite rust-revote-stack

This starts a fresh disposable stack; use a separate output directory from any
prior plurality run. The launcher prints the directory for the run. Pass its
explorer subdirectory to the Explorer to browse the timeline.

### Native PC-08 browser pilot (not a coverage replacement yet)

`step-election-plurality --pc08-browser` uses a disposable Compose stack and the
real Voting Portal. Rust authors the one-voter fixture, verifies the published
settings, proves the challenged ballot opens without being stored, checks the
fresh receipt against the one saved ballot and verifies the tally. The
Playwright helper runs only browser interactions in a fresh Chromium context.
Only the unmarked ballot body can be attached, after the complete case passes.

Run from the repository root on a disposable Docker-capable Linux host:

```sh
scripts/e2e/run.sh --suite rust-pc08-browser
```

This selects the private browser overlay: client and server use the same locked
Playwright release, without installing the Python browser library. The browser
runs beside the portal on the Compose network; there are no new host ports.
Retain Robot PC-08 in CI until both implementations are compared on the same
release and disposable infrastructure. Native exports only the unmarked ballot
body, not full-page Robot screenshots.

### Ballot service
Run `scripts/e2e/run.sh --suite rust-ballot-service` in the isolated test stack.
Two opposite contest configurations check ten settings in storage and in
publication. The packed and per-contest suites run one election per row,
sharing an event, ceremony and tally per suite. They verify accepted casts,
the stored ballot count and the actual persisted result. A voter marked
"does not cast" makes no request; these are not browser prevention tests.

The same lane runs twenty individual service stories: four additional
council counts, two area-specific early voting cases, five election
publication cases and nine event-policy checks. Reports contain only
scenario titles and check descriptions, never raw service responses.

## Optional hosted stack validation (10.1 only)

The normal plan stays at 462 cases: 460 core, the council election and
the original combined revote contract. Robot remains authoritative. A
separate ledger, `scripts/e2e/native-stack-cases.tsv`, is checked only
during an explicitly requested comparison. These 426 checks are service
evidence, not browser coverage or proven Robot equivalence.

To opt in on a same-repository release/10.1 PR authored by a member, owner
or collaborator, include the literal marker
`<!-- sequent-opt-in:native-stack-compare -->` in the PR body **before**
the next synchronize event. A body edit alone does nothing. Remove the
marker before further pushes to stop requesting runs. After the workflow
is dispatchable, the alternative is the default-off `native_stack_compare`
input. Neither a scheduled run nor an unmarked PR requests comparison.

Five independent hosted jobs use the same build's binaries and stack
images, without rebuilding: event-contracts (240), revote (13),
import-checks (70), mayoral (53), ballot-service (50). At most three
jobs run in parallel. Each uses a fresh project and the workflow seed,
including the mayoral background. A failed lane may still publish a
scanned Explorer index; only a fully verified lane writes coverage.json.
The reduced evidence contains case IDs, SHA, schema, statuses and seed,
not raw driver output. The aggregate requires all five lanes from one
run attempt with the exact planned IDs, matching SHA and seed, all steps
passed, and successful jobs. Rerun the whole comparison, not just one
failed shard: mixing attempts is deliberately rejected. Review the
individual Explorer reports against Robot before proposing any cutover.
