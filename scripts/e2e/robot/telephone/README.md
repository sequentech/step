<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

# Telephone voting through the released IVR simulator (opt-in)

`telephone-voting.robot` is the only Robot case in which ballots are cast through the telephone
channel. It is not part of the configuration battery: it sits outside `scripts/e2e/robot/battery`,
so no default lane, CI shard, pull request job or coverage account runs or counts it
(`scripts/e2e/run.sh:44-47` runs `plurality.robot` and the battery; the harness and the coverage
report read the battery only). The battery's own evidence for the telephone flags stays what it was:
import and read-back of the stored flags, with no call (`battery/event/README.md`, "Telephone and
kiosk channel flags").

## Status: never run; no compatible released simulator exists

This case has never run. It is not evidence for any row of the configuration battery, and nothing in
this repository shows a working 10.1 telephone simulator or a passing telephone story.

A clean `cargo build --locked -p ivr-cli --bin ivr-cli` (Rust/Cargo 1.96.0) against STEP
`110a58a10ea3` fails for both Beyond revisions that could be used:

| Beyond revision | STEP revision | Result |
| --- | --- | --- |
| `b441a07c26368dd3bf14e6b243abd25984df059c` (the `beyond` submodule pin) | `110a58a10ea3` | exit 101, E0004 |
| `4111bc32d7e298ef9739713f4289d8ecf28103a2` (Beyond `release/10.1` tip, unmodified) | `110a58a10ea3` | exit 101, E0004 |

```
error[E0004]: non-exhaustive patterns: `EUnderVotePolicy::WARN_AND_CONFIRM_IN_REVIEW` not covered
  --> voting-engine/src/engine/alerts.rs:186
```

`WARN_AND_CONFIRM_IN_REVIEW` is a variant of the public STEP enum `EUnderVotePolicy`
(`packages/sequent-core/src/ballot.rs:1369,1385`). All 13 STEP `v10.1.0` release candidate tags
(0 to 12) pin Beyond at `b441a07c` and have that variant. The release assets list no `ivr-cli`
binary, and none was installed in the development targets checked.

The case, its unit-tested logic (step-robot's `libraries/telephone_voting.rs`) and the default suites stay as they are.
Do not change the submodule pointer or STEP packages to make the simulator build; the case waits for
an official Beyond revision that builds against this release.

## What the case does

One event, one key ceremony. The election offers online and telephone voting and has one contest in
which each voter chooses exactly one of Alice, Bob and Carol, listed alphabetically. Three synthetic
telephone voters (numeric username, date of birth and PIN; `TelephoneVoting.telephone_voters`) join
the census.

1. With online voting open and telephone voting not yet open, voter 1 calls to choose Alice. The call
   must not reach the ballot locator, and the event stores no ballot.
2. Telephone voting is opened. Voters 1, 2 and 3 call and choose Alice, Alice and Bob. Each call must
   reach the ballot locator, and the event stores 3 ballots, each with voting channel `TELEPHONE`
   (windmill `postgres/cast_vote.rs:138-147`).
3. Telephone and online voting are closed and the tally runs: Alice 2, Bob 1, Carol 0.

Each call is placed by the public load test driver, `place_calls_for_tenant` in
`packages/step-cli/scripts/run_telephone_load_test.py`: it writes the phone configuration, renders the
call's input script and runs `ivr-cli --bundle dev --system-number ... --number ... --input-file ...`
with `PHONE_CONFIG_PATH`, `VALKEY_URL` and the two IVR client ids and secrets. The session store is
found or started by the same script's `resolve_valkey_url`. The call reaches the ballot locator when
the driver's own marker, "ballot locator", is in the call's output.

## Unverified details

- The keys of a call follow the steps of the public template `packages/step-cli/scripts/
  dtmf-template.example.txt` for the battery event's IVR flow (`packages/voting-load/fixtures/
  election.json`, event annotation `ivr:config`), with one contest instead of four. They were not
  captured from a call, as that template's procedure asks.
- That the simulator numbers the candidates in the contest's alphabetical order, and that an English
  name order is the order it reads.
- That a call while telephone voting is not open ends at the eligibility check
  (`docs/.../12-ivr/ivr-system-design.md`, phase table, `eligibility_check`) without a ballot locator.
- That the operator's host reaches the stack's Keycloak and Hasura at the addresses Robot uses
  (`KEYCLOAK_URL`, `HASURA_ENDPOINT`).

## How to run it

Only once you have an `ivr-cli` built from an official Beyond revision that builds against this
release (see Status), on a host where the battery's stack runs and Robot has the stack lane's
environment (`HASURA_ENDPOINT`, `KEYCLOAK_URL`, `SUPER_ADMIN_TENANT_ID` and the rest that
step-robot's `libraries/journeys/client.rs` reads):

```
STEP_ROBOT_IVR_CLI=/path/to/ivr-cli \
KEYCLOAK_IVR_SERVICE_CLIENT_SECRET=<the stack's ivr-service secret> \
KEYCLOAK_IVR_VOTING_CLIENT_SECRET=<the stack's ivr-voting secret> \
VALKEY_URL=redis://<isolated-valkey-host>:6379 \
step-robot --include opt-in-telephone --outputdir <out> scripts/e2e/robot/telephone
```

- `STEP_ROBOT_IVR_CLI`: the compatible `ivr-cli` binary. Nothing from Beyond is copied into STEP.
- The two secrets: the values this stack's windmill was started with. Windmill gives them to every
  event realm it imports (`packages/windmill/src/services/import/import_election_event.rs:1013-1026`);
  the case only signs in to the realm of the synthetic event it imports itself. Use a test stack's
  values, never a customer's credentials.
- `VALKEY_URL`: an isolated, Redis-compatible session store used for nothing else. If it is unset, the
  public driver uses one on `127.0.0.1:6379` or starts its own container
  (`run_telephone_load_test.py`, `resolve_valkey_url`), which needs a running container named
  `keycloak`.

The voters, dates of birth and PINs are synthetic and fixed (`TelephoneVoting.telephone_voters`).
`ivr-cli --bundle dev` runs locally against the stack's Keycloak and Hasura: no telephone provider,
phone number or external service is called. Without `STEP_ROBOT_IVR_CLI` and both secrets the case is
skipped with that reason.
