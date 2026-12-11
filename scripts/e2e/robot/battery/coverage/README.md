<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Coverage checker

`coverage.py` joins three sources and never merges their states:

1. the denominator: release/10.1 rows of
   `docs/docusaurus/docs/07-developers/03-development-environment/testing/election-configuration-fields.md`,
   pinned at 224 rows in 34 scopes, 96 finite domains and 225 release levels. A different count
   fails every mode;
2. every `battery/*/evidence.json` (schema in `COORDINATION.md`; `suite` is
   repo-relative, an `unreachable` rationale cites `file:line`, value `*`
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
python3 scripts/e2e/robot/battery/coverage/coverage.py --report-only \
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

`check_harness.py` and `scan_artifacts.py` are supplementary: lane tags and
stray cargo workspaces, and credentials in the files CI uploads.
