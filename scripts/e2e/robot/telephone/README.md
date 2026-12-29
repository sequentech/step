<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

# Telephone voting through the pinned Beyond IVR simulator (opt-in)

`telephone-voting.robot` is the only Robot case in which ballots are cast through the telephone
channel. It is not part of the configuration battery: it sits outside `scripts/e2e/robot/battery`,
so no default lane, CI shard, pull request job or coverage account runs or counts it
(`scripts/e2e/run.sh` runs `plurality.robot` and the battery in `run_robot`; the harness and the
coverage report read the battery only). The battery's own evidence for the telephone flags stays
what it was: import and read-back of the stored flags, with no call (`battery/event/README.md`,
"Telephone and kiosk channel flags").

## OVCS support

OVCS has everything the case drives: the election flag `voting_channels.telephone`
(`packages/sequent-core/src/types/hasura/core.rs:482-488`), the channel `TELEPHONE`
(`packages/sequent-core/src/ballot.rs:3011-3027`) that `step update-event-voting-status
--voting-channel TELEPHONE` accepts (`packages/step-cli/src/commands/update_event_voting_status.rs`),
the `ivr-voting` client counted as that channel (`packages/sequent-core/src/services/authorization.rs`),
the IVR client secrets windmill gives every imported realm
(`packages/windmill/src/services/import/import_election_event.rs:953-962`), the Keycloak
`ivr-config-provider`, the public driver (`packages/step-cli/scripts/run_telephone_load_test.py`)
and the design notes (`docs/docusaurus/docs/07-developers/12-ivr/`). The channel of each accepted
ballot is stored in the ballot box (`ballot_box_ballot.voting_channel`,
`packages/electoral-log/src/adapters/ballot_box.rs:139-148`, filled by
`packages/windmill/src/services/insert_cast_vote.rs:1210-1222`); the case reads it through
`BatteryElection.stored_ballots()`.

OVCS refuses to import a telephone election in a pseudonymous event
(`packages/sequent-core/src/election_config/validate.rs`); the case's event sets no
`ballot_identity`, so the refusal does not apply.

## Status

The OVCS run with the pinned simulator rejected the call before voting opened and recorded
three telephone ballots after opening. Alice received two votes, Bob one and Carol zero.
The separate run contributes no credit to the public configuration battery.

The `beyond` gitlink is pinned at `35f1f54e047e1d568fb3b1c6cb275f50d27a6db2`. That revision builds
with `cargo build --locked -p ivr-cli --bin ivr-cli`, run from `beyond/packages`, and handles
`EUnderVotePolicy::WARN_AND_CONFIRM_IN_REVIEW` (`voting-engine/src/engine/alerts.rs:186`). STEP and
its public CI carry no Beyond sources or binaries: the operator supplies the built `ivr-cli` and the
session store.

## What the case does

One event, one key ceremony. The election offers online and telephone voting and has one contest in
which each voter chooses exactly one of Alice, Bob and Carol, listed alphabetically. Three synthetic
telephone voters (numeric username, date of birth and PIN; `TelephoneVoting.telephone_voters`) join
the census.

The battery's event fixture (`packages/voting-load/fixtures/election.json`) has the `ivr-service`
and `ivr-voting` clients and the "ivr direct grant - dob pin" flow, but no
`service-account-ivr-service` user. Keycloak then creates that service account with only the default
roles and no `tenant-id`, so its token cannot read the event from Hasura. Before the import the case
adds what the public telephone fixture
(`packages/step-cli/scripts/telephone-load-test-inputs/election-event.json`) has: that user, with
the realm roles `ivr-config-read`, `phone-blacklist-read`, `election-event-read` and `ivr-service`
and this tenant's `tenant-id`, and the event annotations `ivr:config`, `ivr:prompts` and
`ivr:phone-number` (`TelephoneVoting` in step-robot). It checks, field for field, that the clients,
the flows they bind and the service account equal the canonical fixture's, and fails on drift.
Client secrets stay masked in both files.

Before the first call the case reads the event as the IVR does: a client-credentials token for
`ivr-service` from the event realm, then Hasura's `IvrGetElectionEvent` REST endpoint
(`hasura/metadata/rest_endpoints.yaml:29-36`; the `service-account` role's filter on
`X-Hasura-Tenant-Id`). A refused token, an `invalid-jwt` (the realm's key not yet in the published
key set Hasura reads), any other error code, or an empty read fails the case as a setup fault,
naming the HTTP status and error code only. It is never counted as a telephone refusal.

1. With online voting open and telephone voting not yet open, voter 1 calls to choose Alice. The call
   must not reach the ballot locator, and the event stores no ballot.
2. Telephone voting is opened. Voters 1, 2 and 3 call and choose Alice, Alice and Bob. Each call must
   reach the ballot locator, and the election counts 3 voters on the `TELEPHONE` channel and none on
   any other (`ballot_box_ballot.voting_channel`, see OVCS support). The telephone voters sign in
   with a PIN, so the battery's per-voter ballot read, which signs in with the username as password,
   cannot see their ballots; the administrator's per-channel count can.
3. Telephone and online voting are closed and the tally runs: Alice 2, Bob 1, Carol 0.

Each call is placed by the public load test driver, `place_calls_for_tenant` in
`packages/step-cli/scripts/run_telephone_load_test.py`: it writes the phone configuration, renders the
call's input script and runs `ivr-cli --bundle dev --system-number ... --number ... --input-file ...`
with `PHONE_CONFIG_PATH`, `VALKEY_URL` and the two IVR client ids and secrets. The session store is
found or started by the same script's `resolve_valkey_url`. The call reaches the ballot locator when
the driver's own marker, "ballot locator", is in the call's output.

## What the operator's live run confirms

- The call flow's prompts and key order: the keys follow the public template
  `packages/step-cli/scripts/dtmf-template.example.txt` for the battery event's IVR flow
  (`packages/voting-load/fixtures/election.json`, event annotation `ivr:config`), with one contest
  instead of four; the simulator numbers the candidates in the contest's alphabetical order; a call
  while telephone voting is not open ends at the eligibility check
  (`docs/.../12-ivr/ivr-system-design.md`, phase table, `eligibility_check`) without a ballot locator.
- What `ivr-cli --bundle dev` needs besides the session store, and that the operator's host reaches
  the stack's Keycloak and Hasura at the addresses Robot uses (`KEYCLOAK_URL`, `HASURA_ENDPOINT`).

## How to run it

Only with an `ivr-cli` built from the pinned Beyond revision (see Status), on a host where the battery's stack runs and step-robot has the stack lane's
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
- The two secrets: the values this stack's windmill was started with (`KEYCLOAK_IVR_*` in its
  environment). If windmill has none it generates a secret per imported realm; read that realm's
  `ivr-service`/`ivr-voting` Credentials tab, as the telephone load-testing guide says. Nothing
  logs either secret. Windmill gives them to every
  event realm it imports (`packages/windmill/src/services/import/import_election_event.rs:953-962`);
  the case only signs in to the realm of the synthetic event it imports itself. Use a test stack's
  values, never a customer's credentials.
- `VALKEY_URL`: an isolated, Redis-compatible session store used for nothing else, which the
  operator starts for this run and removes after it (for example one throwaway `valkey` container
  on a network the operator's host and `ivr-cli` reach). The case never starts one. If the variable
  is unset, the public driver looks for one on `127.0.0.1:6379` or starts its own container
  (`run_telephone_load_test.py`, `resolve_valkey_url`), which needs a running container named
  `keycloak`; set `VALKEY_URL` to keep that choice with the operator.

The voters, dates of birth and PINs are synthetic and fixed (`TelephoneVoting.telephone_voters`).
`ivr-cli --bundle dev` runs locally against the stack's Keycloak and Hasura: no telephone provider,
phone number or external service is called. Without `STEP_ROBOT_IVR_CLI` and both secrets the case is
skipped with that reason.
