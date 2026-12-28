---
title: Readable election integration tests
---

<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

The [election configuration test plan](./election-configuration-batteries.md) gives named admin, voting portal, ballot and tally scenarios. Its [field index](./election-configuration-fields.md) traces the branch-specific configuration surface.

## Run the first case

Five synthetic voters elect two council members in one plurality-at-large contest. Each voter may select one or two candidates. The ballot list and the independently specified expected result live together in [the executable Robot case](https://github.com/sequentech/step/blob/ovcs/scripts/e2e/robot/plurality.robot).

| Ballot | Voters casting it | Alice | Bob | Carol |
| --- | ---: | ---: | ---: | ---: |
| Alice and Bob | 2 | 2 | 2 | 0 |
| Alice and Carol | 1 | 1 | 0 | 1 |
| Bob | 1 | 0 | 1 | 0 |
| Alice | 1 | 1 | 0 | 0 |
| **Five valid ballots** | **5** | **4** | **3** | **1** |

The test imports the event and census, waits for two trustees to generate the public key, publishes the ballot style and opens online voting. Each voter logs in through Keycloak, downloads the published style, encrypts a ballot and receives a distinct matching receipt. Its authenticated vote history must contain exactly one valid record matching the server’s receipt ID. The administrator closes voting and starts an electoral-results tally through `step-cli`. The assertions read the contest produced by **that tally session**. They check the eligible census, five valid ballots, zero blank or invalid ballots, every candidate's count, and the stored winner positions of Alice first and Bob second. The fixture uses automatic ceremonies, online voting, zero grace period and the explicit do-not-seal policy.

On the OVCS branch, use the [backend runner prerequisites](./backend-e2e.md). From the checkout root run one of the following commands. Each invocation owns its own Compose project and volumes.

```bash
scripts/e2e/run.sh --suite robot

# Enroll a larger census. The same five voters cast ballots.
STEP_ROBOT_ELECTORATE=1000 scripts/e2e/run.sh --suite robot --skip-images --skip-build
```

Reuse cached images and binaries only when their inputs match the checkout. The `.robot` files are run by **step-robot** (`packages/step-robot`), a Rust runner that reads Robot Framework's test data format and implements its keyword libraries in Rust: no Robot Framework or Python is installed for it. It writes Robot's `robot/output.xml` (schema 5), so existing result tools keep working, and Election Test Explorer data under `robot/explorer/`. Open that run with `node packages/election-test-explorer/index.mjs serve <output dir>/robot`; the Explorer shows each test's Given/When/Then steps, arguments, timings and failures. The [configuration battery](./election-configuration-battery-run.md) runs the plurality story in Rust. The separate backend CI job keeps its existing journeys and does not fetch the private runner. Use `--suite all` locally to run both on one stack.

The [configuration battery](./election-configuration-battery-run.md) runs this case as its `plurality` lane, beside the core, stack and browser lanes, with `scripts/e2e/run-battery.sh`. Its CI workflow runs it with 1,000 registered voters in a shard of its own.

## How to grow coverage

1. **Keep the business rule in the case.** Write one short `.robot` story for each outcome an election officer would recognize. A reviewer should be able to tally the ballot list by hand. Put endpoints, credentials, polling, DTMF prompts and data import in the adapter. Use ordinary [Robot keywords and test templates](https://robotframework.org/robotframework/latest/RobotFrameworkUserGuide.html#different-test-case-styles) for examples that share a lifecycle. Each case owns its event, census and expected results.
2. **Exercise the same intent through a second channel.** The separate Robot case in `scripts/e2e/robot/telephone/` runs scripted DTMF through Beyond’s Rust `ivr-cli` against the event’s Keycloak realm and Hasura. It checks refusal before opening, three telephone ballots and their tally. Calls remain local to the simulator. See the [telephone load-testing guide](../../12-ivr/telephone-load-testing-guide.md).
3. **Choose combinations by the failure they could expose.** Keep a short coverage table with the scenario, branch capability, observable result, owner and CI lane. Use small hand-counted fixtures for high-impact interactions. Use pairwise selection across the remaining supported dimensions after excluding impossible combinations. Add a named regression for each escaped defect. Run the large set of ranking, policy and arithmetic examples at the Rust component layer.
4. **Keep feedback fast.** Run one named case locally while debugging. The PR builds once and distributes the complete battery across isolated jobs. In the plurality job 1,000 voters register and five cast. Load testing is a separate exercise.

| Example integration case | Concrete observation |
| --- | --- |
| IRV with transfers | Nine ballots start A=4, B=3, C=2. Both C ballots rank B next. Check that C is eliminated, two votes transfer, zero ballots exhaust and B wins 5–4. |
| Weighted plurality | One voter of weight 3 selects B and two voters of weight 1 select A. Three accepted ballots produce B=3, A=2. |
| Tally sheets and parent areas | Give each of two child areas distinct online and approved paper totals. Check each child, their sum at the parent, and the unchanged totals after a recount. |
| Invalid-vote policy and channel | Submit a valid control and the same overvote under the supported reject and accept-as-invalid policies. Check receipt or refusal, the invalid bucket, and candidate totals. |
| Ceremonies and revoting | Test a manual trustee quorum separately. For a revote-enabled event, require the final accepted ballot to replace the earlier one and check both turnout and candidate counts. |

## Branch rollout

The same five-ballot Robot story has an isolated runner on each branch. OVCS uses native trustees and B4. Release 10.1 uses Braid trustees and B3. The branch-specific adapters exercise the respective CLI and GraphQL schema. The baseline runs without Beyond. The optional telephone call-flow suite uses the Beyond revision pinned by the matching STEP checkout. [OVCS draft](https://github.com/sequentech/step/pull/4996) · [release/10.1 draft](https://github.com/sequentech/step/pull/4999)
