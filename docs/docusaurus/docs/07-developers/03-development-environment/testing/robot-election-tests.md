---
title: Readable election integration tests
---

<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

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

On the OVCS branch, use the [backend runner prerequisites](./backend-e2e.md) and Python 3 with pip on the Docker host. From the checkout root run one of the following commands. Each invocation owns its own Compose project and volumes.

```bash
scripts/e2e/run.sh --suite robot

# Enroll a larger census. The same five voters cast ballots.
STEP_ROBOT_ELECTORATE=1000 scripts/e2e/run.sh --suite robot --skip-images --skip-build
```

Reuse cached images and binaries only when their inputs match the checkout. The runner installs the pinned Robot wheel into a temporary directory and mounts it into the driver. An offline host can use a preloaded wheelhouse with pip's `PIP_NO_INDEX` and `PIP_FIND_LINKS`. Open `robot/log.html` under the run's output directory to expand the election steps and see observed values and timings. `robot/report.html` gives the summary and `robot/output.xml` is machine-readable. CI checks the keyword definitions before compiling and reuses the verified wheel offline in the driver. The backend CI workflow uses `--suite all` so the Robot case shares the existing build and bootstrap with the Python journeys. Either suite failing fails the job.

## How to grow coverage

1. **Keep the business rule in the case.** Write one short `.robot` story for each outcome an election officer would recognize. A reviewer should be able to tally the ballot list by hand. Put endpoints, credentials, polling, DTMF prompts and data import in the adapter. Use ordinary [Robot keywords and test templates](https://robotframework.org/robotframework/latest/RobotFrameworkUserGuide.html#different-test-case-styles) for examples that share a lifecycle. Each case owns its event, census and expected results.
2. **Run the same ballot intent through a second channel.** Keep the online case as the first PR smoke test. For the next case, open `TELEPHONE`, create numeric test credentials and run scripted DTMF through Beyond's Rust `ivr-cli` against the event's actual Keycloak realm and Hasura. The STEP setup and call runner already implement these steps. Scope the Valkey container and call IDs to the job before running concurrently. Match the ballot locator to an accepted vote and check the same tally. A separate provider test can cover call routing and audio. [Telephone load-testing guide](../../12-ivr/telephone-load-testing-guide.md)
3. **Choose combinations by the failure they could expose.** Keep a short coverage table with the scenario, branch capability, observable result, owner and CI lane. Use small hand-counted fixtures for high-impact interactions. Use pairwise selection across the remaining supported dimensions after excluding impossible combinations. Add a named regression for each escaped defect. Run the large set of ranking, policy and arithmetic examples at the Rust component layer.
4. **Keep feedback fast.** On PRs, build once, bootstrap once, and run the five-voter case plus journeys selected for the changed subsystem. Retain a small browser journey for display, prompts and submission. Nightly, run the broader matrix and a separate 1,000-**cast** workload. For that workload, repeat the five-ballot pattern 200 times and expect 1,000 distinct receipts, totals of 800/600/200 and the same two winners. Use bounded workers with a private encoder directory and separate voter identity per worker. Record p50/p95 cast latency, ceremony and tally elapsed time, and throughput. Set regression thresholds from repeated runs on the same runner class. Track cold build, bootstrap and case time separately.

| Next integration case | Concrete observation |
| --- | --- |
| IRV with transfers | Nine ballots start A=4, B=3, C=2. Both C ballots rank B next. Check that C is eliminated, two votes transfer, zero ballots exhaust and B wins 5–4. |
| Weighted plurality | One voter of weight 3 selects B and two voters of weight 1 select A. Three accepted ballots produce B=3, A=2. |
| Tally sheets and parent areas | Give each of two child areas distinct online and approved paper totals. Check each child, their sum at the parent, and the unchanged totals after a recount. |
| Invalid-vote policy and channel | Submit a valid control and the same overvote under the supported reject and accept-as-invalid policies. Check receipt or refusal, the invalid bucket, and candidate totals. |
| Ceremonies and revoting | Test a manual trustee quorum separately. For a revote-enabled event, require the final accepted ballot to replace the earlier one and check both turnout and candidate counts. |

## Branch rollout

OVCS has the Python journey clients, the isolated Compose runner, and native trustee and B4 services used here. STEP `release/10.1` has the CLI ceremony commands, voting-load tooling and telephone scripts. Its Compose stack uses Braid trustees, B3, RabbitMQ and ImmuDB. Bring up a disposable 10.1 stack with its own trustees. Port the small fixture builder, voter authentication and published-style reader, multi-selection encoder, and event-scoped results queries. Exercise each adapter against that release’s CLI and GraphQL schema, then run the **same** five-ballot oracle before enabling a release check. Use the Beyond gitlink from each STEP checkout for reproducible IVR builds. Record both SHAs and the fixture on every comparison. [OVCS runner](https://github.com/sequentech/step/tree/ea40ef4f5d69ca3ba95b1da3f68fdcc968eaf5a7/scripts/e2e) · [10.1 service definitions](https://github.com/sequentech/step/blob/2842212ba2e5b77a2df12ef5e75a95e99bf82d43/.devcontainer/docker-compose-base.yml)
