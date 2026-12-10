<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Coverage checker

`coverage.py` joins three sources and never merges their states:

1. the denominator: release/10.1 rows of
   `docs/docusaurus/docs/07-developers/03-development-environment/testing/election-configuration-fields.md`
   (224 rows in 34 scopes; a different count is reported as a problem);
2. every `battery/*/evidence.json` (schema in `COORDINATION.md`; `suite` is
   repo-relative, an `unreachable` rationale cites `file:line`, value `*`
   marks a whole field unreachable);
3. Robot `output.xml` files, read with `robot.api.ExecutionResult`.

Each entry gets a verdict: PASS, FAIL, SKIP, NOT RUN (the case exists but no
output holds it, or the output came from `--dryrun`) or MISSING (no such case
in the suite, read with Robot's parser). Only PASS counts as verified; a FAIL
tagged `known-defect` (an ordinary functional defect of the release, never a
security finding) is listed as a defect, not as coverage.

```bash
python3 scripts/e2e/robot/battery/coverage/coverage.py --report-only \
    --report-dir /tmp/coverage --robot-output .cache/robot-election/<project>/robot/stack/output.xml
```

`--strict` exits 1 on schema errors, MISSING cases, rows without an observed,
read-back or unreachable entry, discrete values without an entry, and invalid
family files. NOT RUN alone never fails it.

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
