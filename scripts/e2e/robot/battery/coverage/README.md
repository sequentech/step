<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Coverage checker

## Changes from the release/10.1 checker (read first)

The evidence and family schemas are the release ones; every new key is optional.

- The denominator is the **OVCS** rows of the field index: 246 rows in 38 scopes, 113 finite domains,
  260 levels, with the OVCS levels of a branch-labelled cell (`voter_signing_policy` has
  `with-credential`). The election column `initialization_report_generated` and the presentation key
  `election.presentation.initialization_report_generated` are two rows. Evidence for a release-only
  row is a structural problem.
- Each row and each finite level gets **two credits**, storage and behaviour (below). A read-back
  never credits behaviour, whatever the value's kind.
- New optional entry keys:
  - `credit`: `storage`, `ignored-path`, `refused-level` or `behaviour`. `behaviour` on a
    storage-only entry is a structural problem.
  - `reader_search`: what was searched, required with the new reason `no-behaviour-reader`.
  - `binding`: the repository path of the OVCS reader or writer the case exercises, for example
    `packages/ui-essentials/src/ballot/Question.tsx`. A shared row whose OVCS reader or writer differs
    from the release's (marked `moved`) needs a passing stack or browser case naming one of its OVCS
    bindings; a portal binding (admin portal, voting portal, ui-essentials, ui-core) needs a browser
    case.
- Strict also fails on a repeated evidence entry, a case executed in more than one output, and a
  shard artifact that no `--expect-shard` names.
- New output `row-states.json`, and the two-credit table at the top of `coverage.md`.

## Inputs

`step-robot coverage` joins three sources and never merges their states:

1. the denominator: OVCS rows of
   `docs/docusaurus/docs/07-developers/03-development-environment/testing/election-configuration-fields.md`
   (a row whose source cell links the OVCS revision), pinned at 246 / 38 / 113 / 260. A different
   count fails every mode;
2. every `battery/*/evidence.json`, a list of entries:
   `scope`, `field`, `value` (a finite level, `""` for the row, `*` for the whole row when
   unreachable), `layer`, `state` (`observed`, `read-back`, `unreachable`, `configured-only`),
   `kind` (`configurable`, `container`, `alias`, `output`, `immutable`, `derived`), `rationale`,
   repo-relative `suite` and exact `case`, and optionally `credit`, `reader_search` and `binding`.
   An `unreachable` entry gives a `reason` and cites `file:line`;
3. Robot `output.xml` files, read with `robot.api.ExecutionResult`.

## Two credits

Every option needs at least one named Robot test that ran and passed. Storage and behaviour are
credited separately, and a storage case never counts as behaviour.

| Credit | Evidence entry |
| --- | --- |
| Storage contract | a `read-back` case (any layer) that writes the value and reads it back; or an `observed` case with `"credit": "ignored-path"` whose rationale says what stayed the same when the setting was set |
| Behaviour covered | an `observed` case in `portal-behaviour`, `service-behaviour`, `tally-behaviour`, `core-library` or `admin-authoring` |
| Behaviour unsupported | an `unreachable` entry: `reason` `no-behaviour-reader` with a `file:line` rationale and a `reader_search`, or one of the release reasons (`no-release-reader`, `no-release-writer`, `not-exposed-on-service-or-portal` with `file:line`; `external-system-not-in-stack` with a `system`) |
| Refused level | an `observed` `expected-refusal` case with `"credit": "refused-level"` naming one finite level the product always refuses |

A no-reader record is refused when the field index lists an OVCS runtime reader for the row. An
unsupported record beside passing behaviour evidence for the same row or level is a structural
problem; storage and ignored-path cases belong beside it.

A refusal shows only that one value is refused. It credits the level's behaviour only with
`refused-level`, and only when another level of the same row has covered behaviour, as with
`area.annotations.tally_operation = aggregate-results` (refused by both counting methods) beside the
observed `process-ballots-all` and `skip-candidate-results`. A refusal that holds only in some
combination with other settings is `refusal only`.

## Row states

Every row and every finite level ends in exactly one state. A row passes only when it and each of its
levels pass.

| State | Meaning | Strict |
| --- | --- | --- |
| covered | a named passing case observes the behaviour | passes |
| storage contract, behaviour unsupported | a passing storage or ignored-path case, and proof that there is no behaviour | passes |
| storage contract, container | a passing storage case of a container or alias, whose children carry the behaviour | passes |
| refused, accepted counterpart covered | a passing `refused-level` case, beside a covered level of the same row | passes |
| outside run scope | the case's lane or tag was not in this run | passes |
| no evidence | no entry, or none for a level | fails |
| missing case | an entry names a case its suite does not have | fails |
| failed, skipped, not run in scope, known defect | a named case did not pass in this run | fails |
| stored only | a storage contract without behaviour or proof that there is none | fails |
| unsupported, no storage case | proof that there is no behaviour, but no named passing case | fails |
| refusal only | only a refusal, without `refused-level` or an accepted counterpart | fails |
| core only | with `--require-integration`, only a `lane-core` case passed | fails |
| value gap | the row passes but a finite level does not | fails |
| binding not verified | the row's OVCS binding moved and no passing case names it | fails |

The report totals rows as behaviour covered, storage contract with behaviour unsupported, storage
contract of a container, and open. `row-states.json` lists each row with its state, its storage and
behaviour columns, each level's state and two columns, readers, bindings, and cases (suite, case,
value, lane, observation, credit, verdict) or unsupported reason. `if_every_named_case_passed` gives
the state the row would reach if every case it names ran and passed; it plans work and is never
coverage.

## Commands

```bash
step-robot coverage --report-only --require-integration \
    --report-dir /tmp/coverage --robot-output <results>/robot/stack/output.xml
```

Sharded CI downloads one artifact per shard and names each with its lanes:

```bash
step-robot coverage --strict --require-integration \
    --require-lanes core,stack,browser --shards-dir <downloads> --shard-prefix <artifact prefix> \
    --expect-shard core-plurality=core,stack --expect-shard stack-event=stack ... --report-dir <dir>
```

The outputs of every shard are merged: a case keeps its worst verdict, and a case executed in two
outputs fails. `--require-lanes` and `--browser-set pr|all` declare the run's scope.

`--strict` exits 1 when any of these hold:

- there is no output, a given output does not exist, is unreadable or holds no executed test (an
  empty selection);
- a shard named with `--expect-shard NAME=LANE[,LANE]` has no output for a lane, or its report was
  withheld by the publication scan, or a shard artifact is not named by any `--expect-shard`;
- a required lane has no output;
- any case in an output failed or skipped, or ran in more than one output;
- a row or level is in a failing state above;
- schema errors, repeated entries, entries for rows outside the denominator, invalid family files;
- a battery case named by no evidence or family entry and not listed, with a reason, in
  `supplementary.json`.

`--report-only` writes the same reports and exits 0, except on denominator drift.

The report also keeps the release accounts: strongest evidence per row and level, and the
integration account over `lane-stack` and `lane-browser` cases only. The only way out of that
account is an `unreachable` entry with a `reason`: `no-release-reader`, `no-release-writer`,
`not-exposed-on-service-or-portal` (with a `file:line` rationale; the names are kept from the
release and mean "on this branch") or `external-system-not-in-stack` (with a `system`: `telephony
provider`, `SMS provider` or `email provider`, and a rationale in words). Each `file:line` must name a
file of this repository, from its root or from `packages/`, and lines within it. An unreachable entry
beside observed or read-back evidence for the same row or level is a structural problem.

## family.json

```json
{
  "name": "access",
  "suite": "scripts/e2e/robot/battery/access/access-family.robot",
  "fixed_intention": "One voter signs in while voting is open, casts Alice, then Bob, ...",
  "factors": [
    {"name": "revote limit", "scope": "election", "field": "num_allowed_revotes", "levels": [1, 0]}
  ],
  "rows": [
    {"id": "A1", "case": "Exact Robot test name", "layer": "service",
     "settings": {"revote limit": 1, "...": "..."},
     "expected": "literal outcome per observation", "state": "observed"}
  ],
  "infeasible_pairs": [{"factors": {"a": 1, "b": "x"}, "reason": "why the product cannot hold it"}],
  "matched_controls": [
    {"row": "A2", "partner": "A1", "factor": "revote limit",
     "must_differ": ["second ballot"], "must_equal": ["first ballot", "late ballot"]}
  ],
  "four_corners": [{"factors": ["revote limit", "grace period"], "rows": ["A1", "A2", "A3", "A4"],
                    "interaction": "what changes"}],
  "refusals": [{"case": "Exact Robot test name", "refused": "what the product refuses"}]
}
```

The checker requires exactly five distinct factors, every row setting every factor to a declared
level, a literal `expected`, a `state` (configured, read back, observed, unreachable), a `layer`
(`core`, `service`, `portal`) matching its case's lane tag, an existing case per row and refusal,
every level pair of every factor pair in some row unless listed as infeasible with a reason, matched
controls that differ in exactly their factor, and four corners that vary only their two factors over
all four cells. Pairs only in open rules and infeasible pairs are never counted as coverage.

## Other checks

`step-robot check-harness` needs no stack: lane, layer and product tags, one CI shard per case for
each product, stray cargo workspaces, Bash 3.2 syntax, battery example formatting, and that no Python file
or pip requirements file lives under `scripts/e2e/robot`.
`step-robot scan-artifacts` refuses to publish results that hold
configured credentials, token shapes, private keys, auditable-ballot openings or encryption
randomness. It reads inside zip, tar, gzip and zlib data, an archive's own bytes, databases, PDF
streams, UTF-16 text and base64 runs, and it fails closed on data it cannot read, including
compressed formats it has no decoder for (xz, bzip2, Zstandard, lzma, 7-Zip, RAR). Credentials are
the values of the env file's credential variables; a variable naming a setting (a `_TYPE`, `_MODE`,
`_FILE`...) or a value holding a Compose reference contributes none of its own. The battery records service names,
state, health and exit codes. It tells the backend
launcher to omit raw startup logs, which can contain credentials. The dry run scans the generated
coverage report before CI builds the images.
OVCS uses its local database name in the signer policy field and three source links. The
scanner recognizes those exact references and still refuses the bare credential.

Failure messages mask tokens and the values of environment variables whose names mark them as
credentials (`libraries::journeys::diagnostics` in step-robot); `step-robot scan-artifacts` remains
the guard for every report CI publishes. When it withholds a shard's report,
`step-robot withheld-summary` writes the scrubbed `withheld.json` and `withheld.md` instead.

The tools are subcommands of step-robot (`packages/step-robot/src/tools/`); their tests run with
step-robot's:

```bash
cd packages && cargo test --locked -p step-robot
```
