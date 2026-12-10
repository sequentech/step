<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Ballot meaning and encryption battery

The Robot suites in this directory check what a ballot *means* after the release code encodes,
encrypts, opens, decrypts and decodes it, under five ballot settings. They use one fixed set of
voter intentions, written in the `.robot` files, for every row.

## `step-ballot-audit`: the audit-ballot tool

`audit-tool/` is a small test-support binary. It links the release `sequent-core` and `strand`
crates and calls the functions the voting portal reaches through WASM
(`packages/sequent-core/src/wasm/wasm.rs`) and the function windmill uses to publish a ballot
style (`sequent_core::ballot_style::create_ballot_style`). It is not part of the product and is not
in the `packages/` Cargo workspace.

Build (from `packages/`, so the workspace's Cargo configuration applies):

```bash
cd packages
CARGO_TARGET_DIR=../.cache/battery-target CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 \
  cargo build --offline --locked \
  --manifest-path ../scripts/e2e/robot/battery/ballot/audit-tool/Cargo.toml
# binary: ../.cache/battery-target/debug/step-ballot-audit
```

The Robot library finds the binary through `STEP_BALLOT_AUDIT_BIN`, then
`<checkout>/.cache/battery-target/debug/step-ballot-audit`.

### Interface

```bash
step-ballot-audit <command> < request.json > response.json
```

Every command reads one JSON object on standard input and writes one JSON object on standard
output. The exit status is 0 whenever a response was written, including a failed verification or a
refused ballot. It is 2 when the request cannot be read; the response is then
`{"error": "<message>"}`. Field names below are stable.

#### `verify`: open an audit ballot downloaded from the voting portal

The portal's audit screen downloads `JSON.stringify(auditableBallot)` (`AuditScreen.tsx`). Pass
that object unchanged.

```json
{
  "auditable_ballot": { "...": "the downloaded file, parsed" },
  "ballot_style": { "...": "optional: the published ballot style (ballot_eml) the voter received" },
  "expected_ballot_id": "optional: the ballot ID the review screen showed"
}
```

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
  packed multiple-contests ballots.
- `ciphertext_verified` re-encrypts the revealed plaintext with the revealed randomness under the
  ballot's public key and compares (`verify_auditable_ballot_ciphertexts` /
  `verify_auditable_multi_ballot_ciphertext`, the functions behind
  `verify_auditable_ballot_ciphertext_js`). A structural problem (bad key, contests that do not
  match the style) gives `false` with the reason in `verification_error`.
- `ballot_id` is `hash_ballot` / `hash_multi_ballot` over the ballot, as the portal computes it.
  `ballot_id_matches_expected` and `ballot_style_matches` are `null` when the optional input is
  absent. `ballot_style_matches` compares the style embedded in the file with `ballot_style`.
- `contests` decodes the revealed plaintext against the embedded style
  (`decode_auditable_ballot_js` / `decode_auditable_multi_ballot_js`). Only selected candidates
  appear in `selected_candidate_ids`, sorted. `invalid_errors` and `invalid_alerts` are the
  message keys the product reports. An explicit blank or explicit invalid *candidate* is listed
  among the selections when the product decodes it as selected.

#### `encrypt`: make a synthetic audit ballot with the release encoder

```json
{
  "ballot_style": { "...": "a BallotStyle" },
  "selections": [ { "...": "DecodedVoteContest, as the portal's ballot selection holds it" } ],
  "layout": "optional: single-contest | multiple-contests"
}
```

`layout` defaults to the style's `election_event_presentation.contest_encryption_policy`, the rule
the portal and `step-cli load encrypt` use (absent means single-contest). Response:
`{"layout", "encrypted": true, "refusal": null, "auditable_ballot": {...}, "ballot_id"}`, or
`{"layout", "encrypted": false, "refusal": "<product error>"}` when the release encoder refuses.

#### `tamper`: negative control

`{"auditable_ballot": {...}, "part": "plaintext | randomness"}` returns
`{"auditable_ballot": {...}}` with the first contest's revealed plaintext (one bit) or randomness
(a fresh value) changed and everything else, including the ciphertext, kept.

#### `keygen`, `publish` and `decrypt`

- `keygen` (`{}`) returns `{"public_key", "private_key"}`: a fresh Ristretto ElGamal key pair,
  base64 as the ballot style stores keys. Synthetic, for tests only.
- `publish` builds the ballot style from Hasura-shaped rows with `create_ballot_style`:
  `{"style_id", "area", "election_event", "election", "contests", "candidates", "public_key"}` →
  `{"ballot_style": {...}}` or `{"refusal": "<product error>"}`.
- `decrypt` (`{"auditable_ballot", "private_key"}`) decrypts every ciphertext with the private key
  as a trustee would and returns `{"layout", "plaintexts_match", "contests"}`: whether the decrypted
  plaintexts equal the revealed ones, and the decoding of the *decrypted* plaintexts.

#### `screen`: what the voting screen decides

`{"ballot_style", "selections", "layout"?}` re-encodes the selections as the portal's
`interpretContestSelection` / `interpretMultiContestSelection` do, then asks
`check_voting_not_allowed_next_util` and `check_voting_error_dialog_util`:

```json
{"layout": "...", "refusal": null, "next_refused": false, "warning_dialog": true, "contests": [ ... ]}
```

`next_refused` means the voter must change the ballot before continuing; `warning_dialog` means a
confirmation is shown first. `refusal` is the product error when the selection cannot be encoded.

## Suites

| Suite | Lane | What it checks |
| --- | --- | --- |
| `ballot-meaning.robot` | `lane-core` | The five-voter table under each configured row: decoded meaning, flags, voting-screen decision |
| `ballot-refusals.robot` | `lane-core` | Ballots the release encoder refuses, each as its own case |
| `audit-verification.robot` | `lane-core` | Ciphertext verification, ballot ID and tamper controls |

Run the core lane (no stack):

```bash
python3 -m pip install --target "$SCRATCH/robot" -r scripts/e2e/robot/requirements.txt
PYTHONPATH="$SCRATCH/robot" python3 -m robot --pythonpath . --include lane-core \
  --outputdir "$SCRATCH/out" scripts/e2e/robot/battery/ballot
```

`family.json` lists the factors, levels, fixed intentions, rows, pairs, matched controls,
interactions and refusals. `evidence.json` maps each inventory field and value to the case that
observes it.
