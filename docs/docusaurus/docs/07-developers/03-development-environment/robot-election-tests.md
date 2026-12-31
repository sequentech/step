---
title: Run the Robot election on release/10.1
---

<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

The [Robot case](https://github.com/sequentech/step/blob/release/10.1/scripts/e2e/robot/plurality.robot) follows one two-seat council election from census import to the stored tally. Five different voters cast Alice and Bob, Alice and Bob, Alice and Carol, Bob, and Alice. Five valid ballots produce eight selections. The test expects Alice 4, Bob 3 and Carol 1, with Alice first and Bob second.

The [election configuration test plan](./testing/election-configuration-batteries.md) gives named admin, voting portal, ballot and tally scenarios. Its [field index](./testing/election-configuration-fields.md) traces the branch-specific configuration surface.

## Run the election

Use the pinned Rust toolchain, Docker Engine and Compose 2.24.4 or newer on Linux.
Configure [Git access to the pinned Rust engine](./testing/election-configuration-battery-run.md#rust-runner).
From the repository root, select the five-ballot story with the plurality lane and exclude benchmarks.

```bash
scripts/e2e/run.sh --suite robot --lanes plurality --exclude benchmark
```

The runner builds this checkout’s binaries and starts a fresh Compose network, databases, MinIO, Keycloak and Hasura. Harvest and Windmill use RabbitMQ and ImmuDB. Two Braid trustees carry out the automatic ceremony on the gRPC B3 board. step-robot and step-cli run in a driver container on that network. The suite exercises the portal over its API. Running the React voting portal in a browser or voting by telephone requires a separate case. Each voter signs in, downloads the published ballot style, encrypts through the release’s native encoder and submits the portal’s GraphQL operation. Its authenticated vote history must contain one valid entry matching that voter’s receipt. The final assertions read the eligible census, ballot categories, candidate counts and seats from the tally session that the case started.

The default census has five eligible voters. To register 1,000 while keeping five actual casts, use the same checkout and its cached service images and binaries.

```bash
STEP_ROBOT_ELECTORATE=1000 scripts/e2e/run.sh --suite robot --lanes plurality --exclude benchmark --skip-images --skip-build
```

The runner prints the project and output directory. The `.robot` file is run by **step-robot** (`packages/step-robot`), a Rust runner that reads Robot Framework's test data format and implements its keyword libraries in Rust: no Robot Framework or Python runs in the driver for it. It writes Robot's `robot/plurality/output.xml` (schema 5), so existing result tools keep working, and Election Test Explorer data under `robot/plurality/explorer/`. Open the run with `node packages/election-test-explorer/index.mjs serve <output dir>/robot`; the Explorer shows each test's Given/When/Then steps, arguments, timings and failures. CI archives `output.xml` and the Explorer data with the service status. If a ceremony stalls, the log shows its last observed state. The default output is `.cache/robot-election/<project>`. Docker removes the test containers and volumes when the run finishes. To keep a run for inspection, set a fresh project name and use `--keep`.

```bash
export STEP_E2E_PROJECT=step-robot-10-1-inspect
scripts/e2e/run.sh --suite robot --lanes plurality --exclude benchmark --keep
docker ps --filter "label=com.docker.compose.project=$STEP_E2E_PROJECT"
scripts/e2e/run.sh --down
```

`STEP_E2E_OUTPUT_DIR` selects the output directory. Keep it set to the same path for teardown. `STEP_E2E_COMPOSE_OVERLAY` can supply locally built service images on a development host. The same five-ballot story also runs on OVCS with its native trustees and B4. [Cross-branch coverage plan](https://github.com/sequentech/step/blob/81ac583fcaf0778980d3923477117957d6df8766/docs/docusaurus/docs/07-developers/03-development-environment/testing/robot-election-tests.md)

## Extend the release suite

Keep the ballots and hand-counted expectations in each Robot story. Put service startup, authentication, encryption, polling and GraphQL operations behind reusable election keywords. Use the same stories and expected results on both branches, with branch-specific adapters for the trustee stack and portal queries.

| Run | Cases | What to verify |
| --- | --- | --- |
| Pull request | Credential-free smoke checks | Shell syntax, locked revision, Rust formatting and Explorer reports. |
| Plurality lane | Five-ballot story | Per-voter receipts, census size, valid/blank/invalid totals, candidate totals and seats. |
| Next focused cases | IRV transfers, weights, invalid-vote policies, tally sheets and parent areas | For IRV, specify each round and transfer. For weights, distinguish ballots from weighted votes. For tally sheets, reconcile each child area's online and paper totals with the parent. Pair a rejected overvote with one accepted as invalid. |
| Scheduled cross-service runs | A browser voter, a telephone voter driven by Beyond's Rust harness, and a manual trustee ceremony | Use the Beyond revision pinned by STEP. Check each channel's observable outcome and reconcile the stored result with the same independent count. |
| Scheduled volume run | Enroll 1,000 distinct users and cast 1,000 predetermined ballots with bounded concurrency | Check distinct accepted receipts, final turnout and candidate totals. Record build, stack startup, census import, casting and tally times separately. |

Start each new rule with a small fixture whose expected count a reviewer can reproduce. Combine settings when their interaction can change an observed result, such as vote weights and an area rollup. A new production regression gets the smallest case that would have caught it.
