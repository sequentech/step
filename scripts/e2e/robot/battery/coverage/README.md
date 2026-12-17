<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Coverage checker

`step-robot coverage` joins three sources and never merges their states:

1. the denominator: release/10.1 rows of
   `docs/docusaurus/docs/07-developers/03-development-environment/testing/election-configuration-fields.md`,
   pinned at 224 rows in 34 scopes, 96 finite domains and 225 release levels. A different count
   fails every mode;
2. every `battery/*/evidence.json` (schema in `COORDINATION.md`; `suite` is
   repo-relative, an `unreachable` entry gives a `reason` and cites `file:line`, value `*`
   marks a whole field unreachable);
3. Robot `output.xml` files, read with `robot.api.ExecutionResult`.

Each entry gets a verdict:

- PASS, FAIL or SKIP when the case ran.
- NOT RUN when the case exists but no output holds it. A test from a `--dryrun` output counts as
  NOT RUN, because no library keyword below it ran.
- MISSING when the suite has no such case, read with Robot's parser.

Only PASS counts as verified. Unreachable rows are counted apart and never verified. A FAIL tagged
`known-defect` (an ordinary functional defect of the release, never a security finding) is listed
as a defect, not as coverage.

```bash
step-robot coverage --report-only \
    --require-lanes core,stack --browser-set all \
    --report-dir /tmp/coverage --robot-output .cache/robot-election/<project>/robot/stack/output.xml
```

`--require-lanes` and `--browser-set` declare the run's scope. A case belongs to the scope when its
lane is listed, and, for browser cases with `--browser-set pr`, when it is tagged `pr`. Cases outside
the scope are reported as "outside run scope" and never fail.

`--strict` exits 1 when any of these hold:

- there is no output, or a given output does not exist;
- a shard named with `--expect-shard NAME=LANE[,LANE]` has no output for a lane under
  `--shards-dir`/`--shard-prefix`NAME`/robot/`LANE; the problem names the shard;
- an output is unreadable, for example cut off when its run died; the problem names the lane;
- an output holds no executed test;
- a required lane has no output;
- any case in an output failed or skipped, whether a row needs it or not;
- an in-scope case, row, finite level or family member is not PASS (FAIL, SKIP, NOT RUN or a
  failing known defect);
- MISSING cases, rows or levels without any entry, schema errors or invalid family files;
- a battery case named by no evidence or family entry and not listed, with a reason, in
  `supplementary.json`.

The report also gives each row and each finite level its strongest evidence, over all entries and
over the passing ones: behaviour, admin authoring only, refusal only, or read-back only. A refusal
is an `expected-refusal` entry or a value written `refused: "<value>"` (the import) or
`core-library refusal reason: "<value>"` (the core library); whatever its layer, it never counts
as behaviour.

The integration account repeats that over the entries whose case is tagged `lane-stack` or
`lane-browser` only, so a lane-core pass never satisfies it. Every row and finite level needs one,
whatever its kind: output, derived and read-back values are observed by their stack or browser
read-back. The report gives the raw totals first, `rows_with_integration` out of 224 and
`values_with_integration` out of 225, then the inaccessible rows and levels, then the gaps by name;
the markdown report puts native (all lanes) and integration level counts side by side.

The only way out is an `unreachable` entry with a `reason`: `no-release-reader`,
`no-release-writer`, `not-exposed-on-service-or-portal` (with a `file:line` rationale) or
`external-system-not-in-stack` (with a `system` from the fixed list: `telephony provider`,
`SMS provider`, `email provider`, and a rationale in words). Each `file:line` (or `file:first-last`)
must name a file of the repository, from its root or from `packages/`, and lines within it. An
unreachable entry without one of these is a structural problem, and so is an unreachable entry for a
row, or for one value, that also has observed or read-back evidence. With `--require-integration` (on in the CI coverage job) strict also fails
for every other row or level without a passing stack or browser case.

Each family file gets a table of rows and pairs by the row's `layer` (`core`, `service` or
`portal`). A row without one, with another value, or whose case does not carry the matching lane tag
(`lane-core`, `lane-stack`, `lane-browser`) is a structural problem. Pairs only in open rules and
infeasible pairs are counted apart and never as coverage.

File:line citations in rationales and READMEs point at the release/10.1 source the battery was
first written against, unless the line names a commit. Many lines moved when the branch merged
the release tip `110a58a`.

A required case that did not run therefore fails strict mode. `--report-only` writes the same
report and exits 0, except on denominator drift.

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
    {"id": "A1", "case": "Exact Robot test name",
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

The checker requires exactly five distinct factors, every row setting every
factor to a declared level, a literal `expected` and a `state` (configured,
read back, observed, unreachable), an existing case per row and refusal, every
level pair of every factor pair present in some row unless listed as
infeasible with a reason, matched controls that differ in exactly their factor,
and four corners that vary only their two factors over all four cells. The
report lists each pair with the rows holding it.

`step-robot check-harness` and `step-robot scan-artifacts` are supplementary: lane, layer and
product tags, one CI shard per case for each product, stray cargo workspaces, Bash 3.2 syntax,
battery example formatting, and that no Python file or pip requirements file lives under
`scripts/e2e/robot`; and credentials in the files CI uploads. The scan reads inside zip, tar, gzip
and zlib data, an archive's own bytes, databases, PDF streams, UTF-16 text and base64 runs, and it
fails closed on data it cannot read, including compressed formats it has no decoder for (xz, bzip2,
Zstandard, lzma, 7-Zip, RAR). Credentials are the values of the env file's credential variables; a
variable naming a setting (a `_TYPE`, `_MODE`, `_FILE`...) or a value holding a Compose reference
contributes none of its own.

Failure messages mask tokens and the values (8 characters or more) of environment variables whose
names mark them as credentials, before any cut (`libraries::journeys::diagnostics` in step-robot).
That masking is keyed on variable names, so `step-robot scan-artifacts` remains the guard for every
report CI publishes. When it withholds a shard's report, `step-robot withheld-summary` writes the
scrubbed `withheld.json` and `withheld.md` instead.

The tools are subcommands of step-robot (`packages/step-robot/src/tools/`); their tests run with
step-robot's:

```bash
cd packages && cargo test --locked -p step-robot
```

## Review dispositions

- REVIEW-2 M5 (development values refused only where credentials go): changed so that
  `step-robot scan-artifacts` refuses the positional-only values wherever they appear. Re-probed by the
  integration stream in the task checkout: 22 positional-only values in 11 file shapes were all
  refused, and the 18 long values are refused anywhere. Not yet re-probed by the reviewer.
- REVIEW-2 M10 (two refusals repeated across `election/` and `portal/` under different wording):
  fixed by removing the two portal copies; `election/` keeps each refusal once.
