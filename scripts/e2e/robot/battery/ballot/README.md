<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Ballot meaning and encryption battery

The Robot suites in this directory check what a ballot *means* after the OVCS code publishes
the ballot style, encodes, encrypts, opens, decrypts and decodes it, under five ballot settings.
One fixed set of voter intentions, written in `ballot-meaning.robot`, is used in every row.

## `battery_audit_ballot`: the audit-ballot example

`packages/sequent-core/examples/battery_audit_ballot/` is a test-support cargo example of the
OVCS `sequent-core` crate. It only deserialises its request, calls `sequent-core` and the `cryptography` crate,
and serialises what they return. Build it from `packages/` with the workspace lock:

```bash
cd packages
CARGO_TARGET_DIR=../.cache/battery-target CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 \
  cargo build --locked -p sequent-core --features default_features --example battery_audit_ballot
# binary: ../.cache/battery-target/debug/examples/battery_audit_ballot
```

`BallotAudit.py` looks for the binary in `$STEP_BALLOT_AUDIT_BIN`, then
`$STEP_E2E_BIN_DIR/battery_audit_ballot`, then `.cache/battery-target/debug/examples/`.

### Calling convention

```bash
battery_audit_ballot <command> [--in request.json] --out response.json
```

The request is one JSON object, read from `--in` or standard input. The response file holds
exactly one JSON document: `{"ok": true, "result": {...}}`, or `{"ok": false, "error": "..."}`
when the request could not be served. Exit status: 0 with `ok: true`, 1 with `ok: false`, 2 when
the arguments are wrong or the response cannot be written. Standard output and standard error are
diagnostics only (product code prints to them); never parse them. A failed verification or a
refused ballot is a normal result (`ok: true`).

Callers must not log the private key, the revealed plaintext or randomness of a ballot, or the
opening of anything that is cast. Only the semantic decode and verdicts below are for logs.

### Commands and the OVCS functions behind them

Line numbers are on the OVCS branch at the battery's base commit.

| Command | Request | Result | OVCS code |
| --- | --- | --- | --- |
| `keygen` | `{}` | `public_key`, `private_key` (base64, synthetic test key) | `cryptography` crate `cryptosystem::elgamal` key generation |
| `publish` | `style_id`, `area`, `election_event`, `election`, `contests`, `candidates` (Hasura rows), `public_key` | `ballot_style`, `refusal` | `sequent-core/src/ballot_style.rs:58` `create_ballot_style`, the function windmill's publication calls; the tool does not run windmill's wrapper (no key ceremony lookup, election dates, ballot box key, credential issuer or DKG `configuration_id`, and no size-limit check) |
| `screen` | `ballot_style`, `selections`, optional `layout` | `layout`, `refusal`, `next_refused`, `warning_dialog`, `contests` | Packed: `ballot_codec/multi_ballot.rs:1295` `test_multi_contest_reencoding`, as `interpretMultiContestSelection`. Single-contest: `encrypt.rs:468` then `plaintext.rs:237` on a disposable challenge; the portal's wasm re-encoding (`wasm/wasm.rs:758`) is not called, so single-contest screen results are not verified to match the portal. Then `util/voting_screen.rs:19` and `:142` |
| `encrypt` | `ballot_style`, `selections`, optional `layout` | `layout`, `encrypted`, `refusal`, `ballot_id`, `auditable_ballot` | `encrypt.rs:468` `encrypt_decoded_contest` / `encrypt.rs:440` `encrypt_decoded_multi_contest` |
| `verify` | `auditable_ballot`, optional `ballot_style`, optional `expected_ballot_id` | see below | `encrypt.rs:139` / `:169` (re-encryption check), `encrypt.rs:592` / `:675` (ballot ID), `plaintext.rs:237` / `:336` (decode) |
| `decrypt` | `auditable_ballot`, `private_key` | `layout`, `plaintexts_match`, `contests`, `decode_error` | `cryptography` crate ElGamal decryption, then the decode of `verify` |
| `packed_plaintexts_equal` | `first`, `second`: each `{ballot_style, selections}` | `equal` (boolean), `refusal` | `encrypt.rs:405` `encode_to_plaintext_decoded_multi_contest` on both; only the verdict is returned |
| `tamper` | `auditable_ballot`, `part`: `plaintext` or `randomness` (the first revealed opening), `ciphertext` (`u_b` and `v_b` swapped), `second-ciphertext` (`u_a` and `u_b` swapped) or `proof` (the two proof commitments swapped) | `auditable_ballot` with the first choice changed | Negative control for `verify` on disposable challenge ballots; `verify_opening` (voting-crypto `ballot.rs:97`) checks the proof, then the components |

`layout` is `single-contest` or `multiple-contests`. When absent it follows the style's
`election_event_presentation.contest_encryption_policy`, the rule of the voting portal and
`step-cli load encrypt` (absent policy means single-contest). `refusal` holds the product error.

`selections` is the `DecodedVoteContest` list the voting portal's ballot selection holds: one
entry per contest, every candidate with `selected` 0 or -1, the contest's `is_explicit_invalid`
mark, and the `is_decline_to_vote` / `is_blank_ballot` marks the portal sets on every contest.

### `verify`: open an audit ballot downloaded from the voting portal

The portal's audit screen downloads `JSON.stringify(auditableBallot)` (`AuditScreen.tsx`). Pass
that object unchanged as `auditable_ballot`.

```json
{
  "layout": "single-contest | multiple-contests",
  "ciphertext_verified": true,
  "verification_error": null,
  "ballot_id": "hash recomputed from the ballot",
  "ballot_id_in_file": "ballot_hash field of the file",
  "ballot_id_matches_file": true,
  "ballot_id_matches_expected": true,
  "ballot_style_matches": true,
  "contests": [
    {
      "contest_id": "...",
      "selected_candidate_ids": ["..."],
      "ranks": {"<candidate id>": 0},
      "write_ins": {"<candidate id>": "text"},
      "is_explicit_invalid": false,
      "is_decline_to_vote": false,
      "is_blank_ballot": false,
      "invalid_errors": ["errors.implicit.blankVote"],
      "invalid_alerts": []
    }
  ],
  "decode_error": null
}
```

- `layout` follows the file: `contests` is a list for single-contest ballots and one string for
  packed ballots.
- `ciphertext_verified` re-encrypts the revealed plaintext with the revealed randomness under the
  ballot's public key and compares. A ballot that cannot be checked gives `false` with the reason
  in `verification_error`.
- `ballot_id_matches_expected` and `ballot_style_matches` are `null` without the optional input.
  `ballot_style_matches` compares the style inside the file with the published `ballot_style`.
- `contests` lists, sorted, the candidates the decoder reports as selected. With the
  packed layout the decoder lists an explicit invalid mark's candidate among the selections; with
  the single-contest layout it reports only `is_explicit_invalid`. `invalid_errors` and
  `invalid_alerts` are the product message keys.

### Layout check (review REVIEW-1 F5)

Fixed. Before, `BallotAudit.check_layout` compared the expected layout with the
`layout` that `encrypt` echoed back, which was the example's own choice. Now it runs `verify` on the
encrypted file. Each case gives the expected layout as a literal. `verify` reads the layout from the
file the encoder wrote: a contest list is `single-contest` and one packed string is
`multiple-contests` (`audit.rs` `Layout::of_file`). The file must then deserialize as the
`AuditableBallot` or `AuditableMultiBallot`. The rest is by design: the auditable ballot file has no
layout field, so its shape is the only place to read the layout. The same change dropped the "another
ballot style" case. A later change removed the example's copy of the wasm single-contest re-encoding.

## Suites

| Suite | Lane | What it checks |
| --- | --- | --- |
| `ballot-meaning.robot` | `lane-core` | The fixed voters under 29 setting rows: voting screen decision, encryption, opened and decrypted meaning, tamper control |
| `audit-verification.robot` | `lane-core` | Verification and ballot ID of challenge ballots in both layouts, changed openings, another trustee key; the expanded-capacity and legacy packed layouts that the contests' over-vote policy selects |
| `ballot-service-packed.robot` | `lane-stack` | The 11 packed setting rows and the over-vote pair (expanded-capacity and legacy layouts) as elections of one event: published ballot, ballot box and persisted tally of the fixed voters, one tally for all rows |
| `ballot-service-per-contest.robot` | `lane-stack` | The same for the 9 per-contest rows |
| `ballot-published-contests.robot` | `lane-stack` | The published ballot carries write-in, cumulative and ranking contest settings (contract only) |
| `packed-codec.robot` | `lane-core` | Matched pairs: Ada's same selection encodes differently with decline or whole blank ballots flipped, the same with a display-only setting flipped |
| `ballot-backgrounds.robot` | `lane-core` | Non-interference: seeded display backgrounds (candidate order, listing order, audit button, cast confirmation) leave every voter's ballot meaning unchanged |
| `ballot-stack.robot` | `lane-stack` | Encryption x decline corners on the isolated stack: ordinary unopened casts (`BatteryElection.py`, `BallotStack.py`) and the OVCS tally's literal counts |

Run the core lane (no stack), after building the example:

```bash
python3 -m pip install --target "$SCRATCH/robot" -r scripts/e2e/robot/requirements.txt
PYTHONPATH="$SCRATCH/robot" python3 -m robot --pythonpath . --include lane-core \
  --outputdir "$SCRATCH/out" scripts/e2e/robot/battery/ballot
```

Replay the background suite with another seed (default 1; the seed is in the suite metadata, case
names and tags):

```bash
PYTHONPATH="$SCRATCH/robot" python3 -m robot --pythonpath . --variable BACKGROUND_SEED:4711 \
  --outputdir "$SCRATCH/out" scripts/e2e/robot/battery/ballot/ballot-backgrounds.robot
```

### What each factor observes in lane-core

A factor counts as observed only when product output differs for an identical voter selection:

- blank votes, invalid votes: the voting-screen decision (continue, warn, refuse) for Ed's
  and Bo's same selections;
- encryption: the decode of Bo's same selection (packed lists Mayor's invalid option,
  per contest only the mark).

Whole blank ballots and decline: `packed-codec.robot` observes the packed codec output
differ for Ada's identical selection when only that setting flips, and stay equal when a
display-only setting flips. That is a codec-level observation, not a voter-visible effect. In the
meaning rows they are only read back from the published style. Ed's
whole-ballot blank mark and Di's decline are test inputs mirroring the voting portal, given only
where the portal offers them, so a product that ignored either setting would pass. Their effect needs
a voting-portal case. `ballot-stack.robot` and `ballot-backgrounds.robot` are non-interference
checks (read back): equal tallies across layouts, unchanged meaning under display settings.

The service rows cast only the intentions they list, each written in words per voter (a voter
"does not cast" where the published ballot offers no such choice or the voting screen would refuse
it), and check what the service stored and counted, with every expected count labelled in the case.
They do not show that a prohibited intention is blocked: the real voter UI shows that, with no
ballot stored, in the portal stream's `portal/ballot-behaviour.robot` ("BB1 Each blank vote policy
answers an empty contest in its own way", "BB2 Each invalid vote policy answers the explicit
invalid option in its own way", "BB3 Packed contests: whole blank ballots and the decline control
follow the election").

`BallotService.py` drives the service rows (one event per encryption layout; one import, key
ceremony, publication and tally each). Its pure parts are unit-tested in `test_ballot_service.py`
(`python3 -m unittest scripts.e2e.robot.battery.ballot.test_ballot_service`). Every family row has a
`layer`: `core` for the 128 per-voter lane-core rows, `service` for the 20 stack rows, which together
carry all 86 level pairs. Carrying a pair does not mean observing it. At service level, only whole
blank ballots shows an effect of its own setting. So `service_layer.pairs` marks each pair as one of:
- `one level observed` (15 pairs): a row in `whole_blank_observed_in` shows that effect;
- `read back` (71 pairs).

No pair has both levels observed at service.

Two more service observations come from the same rows. Encryption: Packed Row 16 and Per-contest
Row 17 cast the same ballots with whole blank ballots enabled; the persisted election result holds
a whole blank ballot count (0) only for the packed layout (velvet `generate_reports.rs:743-759`).
Marker options: each row's one-selection actions on A, the blank option and the invalid option are
counted as a candidate vote, an explicit blank vote and an explicit invalid vote, following the
options' `is_explicit_blank` and `is_explicit_invalid` flags (velvet `counting_algorithm/utils.rs:81`).
Every option of the service rows states both flags and `is_write_in: false`. The rows claim no
tally effect for `is_write_in`: no row has a write-in candidate to compare with, and a tally that
ignored the flag would count them the same.

On OVCS cast votes live in each event's ballot box, not in `sequent_backend_cast_vote` (dropped by
the Hasura migration `1791308916074`); the service rows count stored ballots with
`BatteryElection.ballot_box_ballots`: the
voters who cast and, for rows whose ballot ID the box itself returned (`ballot_id_source` "box"),
the ballot ID of each receipt. A "receipt" row's ID was recorded at cast, so it is not compared.

## Independent oracle

`test_ballot_oracle.py` states the rules in its docstring, with the OVCS source of each, and
recomputes from them every expected cell of `ballot-meaning.robot`, both service tables and the
`expected` text of every `family.json` row. It never calls the code under test. When a table,
`family.json` or an OVCS rule changes, regenerate the expectation from the stated rule, change the
table by hand and rerun:

```bash
python3 -m unittest scripts.e2e.robot.battery.ballot.test_ballot_oracle
```

`family.json` lists the factors, levels, fixed intentions, rows, pairs, matched controls,
interactions and what is unreachable in this lane. `evidence.json` maps inventory fields and
values to the cases that observe them.
