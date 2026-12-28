<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Coverage checker

`step-robot coverage` joins three sources and never merges their states:

1. the denominator: release/10.1 rows of
   `docs/docusaurus/docs/07-developers/03-development-environment/testing/election-configuration-fields.md`,
   pinned at 225 rows in 34 scopes, 97 finite domains and 235 release levels. A different count
   fails every mode;
2. every `battery/*/evidence.json` (schema in `COORDINATION.md`; `suite` is
   repo-relative, an `unreachable` entry gives a `reason` and quotes the code it cites (below), as any
   rationale that cites code must; value `*`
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

## Rust enum variants

The field index lists levels by hand; the variant check compares them with the Rust types, so a
variant added in Rust is noticed even when nobody edits the index.

- `coverage/rust-enums/<product>.json` (this branch's own product only: `step-robot check-harness`
  fails on another product's file, which nothing here would read or regenerate) is the JSON Schema that
  sequent-core's `battery_enum_schema` example writes from `schemars::JsonSchema`: under `roots`,
  the presentation and status structs by the field-index scope they are stored at (for example
  `event.presentation` is `ElectionEventPresentation`); under `types`, enums whose field is stored
  as text or in a struct without a schema (`CountingAlgType`, `TallyOperation`, `VotingChannel`,
  ...). Variant names are the serialized (serde-renamed) ones. Descriptions and defaults are left
  out, so a doc comment does not change the file. Regenerate it from `packages/`:

  ```bash
  # release 10.1: --features default_features; OVCS: --features default_features,areas
  cargo run --locked -p sequent-core --features default_features \
      --example battery_enum_schema -- --out ../scripts/e2e/robot/battery/coverage/rust-enums/<product>.json
  ```

  The core-lane case `election/enum_schema.robot` runs the example and fails, naming the paths
  that differ, when the committed file is not its output. The example also reads every source
  file of sequent-core (`--sources`, its `src` by default) and fails, naming them, when a
  `JsonSchema` enum is neither a definition reachable from a root, a type, nor listed in its
  `NOT_CONFIGURATION` with what it is instead (a decoding error, a task state, ...): a new
  configuration enum cannot be missed. `--strict` fails a run of the core lane that did not run
  that case.
- A row of finite levels maps to its enum through the struct field it names: the root of the
  longest scope prefix, then each remaining scope segment and the field, through `Option`s, map
  values and list items. Where the field is text or its struct has no schema, `coverage/enum-map.json`
  maps it: `rows` (`row`, `enum`, `reason`). A row whose levels have no Rust enum (TypeScript-only,
  or free text in Rust) is listed under `no_enum` with a quoted citation (below). A row of `false`
  and `true` is a boolean and needs no entry. An entry may carry `product` to apply to one product.
- Every mode fails (as on denominator drift) when a variant has no documented level and no
  `unreachable` entry in `enum-map.json` (`enum`, `variant`, `rationale` with a quoted citation), when a
  documented level names no variant, when a row of finite levels maps to no enum and has no
  `no_enum` entry, or when an entry is stale (its row is gone, the struct field already maps it, the
  variant is documented or does not exist). A row is compared with its enum however many
  backticked levels it lists. The dry run's coverage step therefore catches them.
- The other direction too: every enum field the roots reach and every type must be named by a row
  (directly or through `rows`), or be recorded under `unindexed` in `enum-map.json` (`enum`,
  optionally `field`, `rationale` with a quoted citation), for example the election's voting
  statuses, which only the lifecycle sets, or Keycloak realm attributes. A map or a list of an enum
  is an enum field too, and so are an
  element of a tuple (`field[1]`), the values of a map flattened into its struct (`scope.*`), a
  field of a struct flattened in (at the struct's own path) and a field of an enum's struct or
  newtype variant (`field.<variant>.<inner>`, as serde's external tag lays it out; an internal
  tag is the variant's name, not a field).
- An `enum-map.json` rationale, and any evidence rationale that cites code, cites source code under
  `packages/` (`.rs`, `.ts`, `.tsx`, `.js`, `.jsx`, `.mjs`, `.cjs`, `.py`, `.sql`, `.graphql`) by its
  repository path; documentation, a README or the coverage files themselves are refused, since they
  say whatever their author wrote, and so are the harness's own sources (`packages/step-robot`,
  `packages/election-test-explorer`), tests, test helpers and stories (a `tests`, `test`,
  `testing`, `test_utils`, `test-utils`, `testutils`, `fixtures`, `__fixtures__`, `__tests__`,
  `__mocks__`, `mocks`, `mock`, `__stories__`, `e2e`, `nightwatch` or `.storybook` directory,
  `*_test.rs`, `*_tests.rs`, `tests.rs`, `test.rs`, `test_utils.rs`, `fixtures.rs`, `test_*.py`,
  `*_test.py`, `setupTests.*`, `*.test.*`, `*.spec.*`, `*.stories.*`, `*.fixture.*`, a file whose name starts with `mock`), examples and
  benchmarks (an `examples`, `benches` or `bench` directory or a `bench.rs`, the battery's own `examples/battery_*`
  included), test and load-testing tooling (`packages/test-support`, `ui-test-kit`, `ui-e2e`,
  `loadtesting`, `voting-load`, `workbench`), type declarations (`*.d.ts`), generated code (a `gql`,
  `generated` or `__generated__` directory, `*.generated.*`) and translation tables (a
  `translations`, `locales` or `i18n` directory: they say what a text reads, not what the product
  does), and so is a Rust file that only a test-only `mod name;` declares (under `#[cfg(test)]`,
  `#[cfg(all(test, …))]` or `#[cfg(any(test, …))]`), itself or through a parent module, and a
  Rust file no build compiles: one its parent module (`mod.rs`, `lib.rs`, `main.rs`, the `name.rs`
  beside its directory, or a crate root a Cargo `[lib]` path names there) does not declare with
  `mod name;` or `mod r#name;`, no `#[path = "…"] mod name;` or `include!("…")` names (a test-only
  one makes it a test's) and no Cargo `[lib]` or `[[bin]]` `path` is (a crate root, `lib.rs`,
  `main.rs`, `build.rs` or a `src/bin/` file, needs no declaration).
  Every quote of a citation, a chain's anchors too, must, past its leading whitespace, start in
  code (not in a comment, nor inside a string literal or JSX text; it may start at a literal's
  opening quote), hold no comment at all (quote the code without its trailing comment; Rust's
  `#[doc = …]` and `#[cfg_attr(…, doc = …)]` are comments), name something but keywords, common
  type names (`bool`, `String`, `Vec`, `Option`, `string`, `Promise`, …) and common library names
  (`Default`, `Clone`, `clone`, `Error`, `new`, `vec`, `unwrap`, `map`, `forEach`, `length`, …)
  outside comments and string literals (a raw identifier, `r#type`, is a name; SQL's type names,
  such as `text` or `date`, and `set` are not keywords, since columns are often named after them)
  (`} else {`, `return None;`, `Option<String>` or `import {` is found once by chance, not because
  it is the code meant; a string's text alone, such as a message or an SQL statement, is cited
  through the code that holds it; a serialized value as below, such as a union type's line
  `| "PAUSED"`, names something), and lie outside a Rust test-only item (a module, a function, an
  impl or a `mod name;` under a `cfg` that needs or allows `test` outside a `not(…)`, a function
  under `#[test]`, `#[tokio::test]`, `#[rstest]`, `#[test_case(…)]`, `#[wasm_bindgen_test]` or
  `#[bench]`, or a module an inner `#![cfg(test)]` makes a test's; `feature = "test"` is a
  feature, not `test`; a field, a variant or a match arm under such a `cfg` ends at its `,`, where
  its list closes, or, for a block arm with no `,`, at its block's end (an arm's body starts after
  its pattern's `=>`, a pattern holding braces too, `Self::E { x } =>`, and goes on past
  `} else {`); a field named like an item word, `default: bool`, is a field; a macro's call ends at
  its closing bracket, and a `let`, `const`, `static`, `use` or `type` at its `;`). A type's `<…>`
  holds commas: a `<` against a name and not followed by a space, `=` or `<` opens one, but in an
  arm's body, an expression, only after `::` (`collect::<Vec<A, B>>()`), so `a<b` there compares.
  A test-only field, variant or argument that compares unspaced (`a<b`) outside an arm would run on
  to the end of its list; none of the cited code does, so it is left so.
  The lexer knows each cited language's comments and literals: Rust's raw and byte strings
  (`br#"…"#`) and character literals (`'\''`, never a loop label such as `'outer`), PostgreSQL's
  `E'…'` strings with backslash escapes and dollar-quoted strings (`$$it's$$`, `$x$…$x$`; a
  function's or `DO` body after `AS` or `DO` is code, to its closing tag), a JavaScript string
  continued by a backslash at its line's end (`\n` or `\r\n`), a JavaScript `'` or `"` string ends at its line's end, a template literal's `${…}`
  is code, a regular expression literal is a literal (a backtick in it opens no template; a `/`
  after `value!` or `i++` divides), and JSX text is text, its tags and `{…}` code (an apostrophe
  in it opens no string, even in text that starts with a bracket: `<b>(it's)</b>`).
  It cites the code by quoting it, not by line number, so an edit elsewhere in
  the file (a base branch adding lines above) cannot break it: `` packages/sequent-core/src/ballot.rs
  `pub collapsible_lists: Option<String>` `` names a file and text of one of its lines. Text that
  holds a backtick is quoted as Markdown does, in two backticks and a space:
  ``` `` source={`presentation.audit_button_cfg`} `` ```. The text must be in the file exactly
  once; text found more than once is narrowed by text before it, joined by exactly ` > ` (a
  space, `>` and a space; any other joiner, `→`, `->`, `=>`, `>>`, `›`, `»`, `&gt;`, `>` without
  spaces or a `>` that ends its line, is an error, and so is a colon between the path and its
  quote, `` ballot.rs: `text` ``),
  `` ballot.rs `impl ElectionStatus {` > `self.early_voting_status = new_status.clone();` ``: the
  narrowed text must be there exactly once within the bracket the anchor's line leaves open (the
  `impl`'s body; a signature's or a condition's body after it, which in JavaScript starts on the
  closing bracket's line, since its statements need no `;`), or, when the line leaves none open,
  within the block the anchor is in (an anchor that starts by closing a block, `} else {`, is
  bounded by the block it opens). An anchor in a JSX tag (`<Tab label="a">`) is bounded by the
  element the tag opens, never its siblings. Python's anchors are bounded by indentation (the block a
  line ending in `:` opens, else the block the line is in), SQL's by their statement (to its
  `;`). An anchor that opens nothing and is in no block (a top-level `use`, `import` or
  assignment) is refused: nothing but the end of the file would bound it. Text that is gone or
  ambiguous fails, and so does a `file:line` citation.
- In `enum-map.json`, the code a rationale quotes (a citation's last quote, not the rest of its
  line nor the lines around it) must name what it justifies as a whole word and with its case:
  the field, the enum or variant, as serialized or as a Rust or TypeScript identifier
  (`allowed-with-msg`: `AllowedWithMsg`, `allowedWithMsg`, `allowed_with_msg`,
  `ALLOWED_WITH_MSG`); `voting_status` is not mentioned by `kiosk_voting_status`, nor
  `weighted-voting` by `not-weighted-voting` (a word's bytes are letters, digits, `_` and `-`, so
  `a-PAUSED`, another kebab-case value, does not name `PAUSED`; `(PAUSED)` and `Status::PAUSED` do),
  nor `alphabetical` by `alphaBetical`. The name counts in code only, not in a comment or a
  string literal, but for a literal whose whole text is one word and that is a serialized value:
  in SQL, a value of an `IN (…)`, `AS ENUM (…)` or `ARRAY[…]` list (pg_dump's
  `ARRAY['PAUSED'::text, …]`, `'PAUSED'::character varying` and
  `('PAUSED'::character varying)::text` too, a comment between values or not), after `=`, `<>` or `!=`, after `DEFAULT` or after `ADD VALUE`
  (`CHECK (status IN ('PAUSED'))`); elsewhere, the value of an attribute named `rename`, `alias`,
  `serialize`, `deserialize`, `to_string` or `rename_all` inside a `#[serde(…)]`, `#[strum(…)]` or
  `#[sqlx(…)]` (`#[serde(rename = "PAUSED")]`; `f(alias = "PAUSED")` is an argument), a
  TypeScript enum member's (`FIFTEEN_MINUTES = "15m"`), a Rust `&str` constant's named for its
  value (`const OPEN: &str = "open"`, `STATUS_OPEN`, under doc comments and attributes or not; a
  message constant, `const MESSAGE: &str = "Open"`, names nothing), a match pattern (`"PAUSED" =>`, `Some("PAUSED") =>`, `Ok(…)` and
  `Err(…)` too, `matches!(s, "PAUSED")`, `case "PAUSED":`), an alternative after another literal, a
  `(`, a `=` or first on its line (`| "PAUSED"`, a TypeScript union's line) or a comparison's side
  (`=== "PAUSED"`, `"PAUSED" == s`). A plain assignment (`let s = "PAUSED"`), a JSX prop
  (`label="PAUSED"`), a call's argument (`log("PAUSED")`, also when the call is compared:
  `getItem("isDemo") === "true"` names `true` alone), a closure's result (`|_| "PAUSED"`), a
  message (`bail!("PAUSED is never set")`, `RAISE NOTICE 'PAUSED'`), `#[doc = …]` and JSX text
  name nothing. A citation of unrelated code fails as a problem.
- In an `evidence.json`, a citation whose last quote names the entry's `value` (a single word, as
  above) must name it in the code that handles it: a quote that names the value only in a comment,
  a message or a call's argument (`log("PAUSED")`) fails; a serialized value as above, a property's
  value (`{id: "paused"}`, `{ PAUSED: "paused" } as const`) and a JSX `value="paused"` prop
  handle it. An unreachable entry's citations must quote, in at least one last quote, code that
  names its field in one of its spellings (`pub description: Option<String>,`,
  `annotations.insert("ivr:i18n".to_string(), …)`): citations copied from another field's entry
  fail. A quote need not name the value at all: evidence cites
  the code that handles the field (`pub fn normalize_vote_contest(`), which seldom spells each
  value, so the enum map's rule (the quote names what it justifies) would refuse about 360 rows
  per line that cite the right code.
- A variant that is declared but not implemented is documented as a level whose expected behaviour
  is a refusal, with a case that shows where the product refuses it. `contest.counting_algorithm`
  lists all ten `CountingAlgType` variants; velvet counts only `plurality-at-large` and
  `instant-runoff`, and the import, publication and vote accept the other eight, so
  `tally/counting_algorithms_stack.robot` holds one election per algorithm whose tally is held with
  `TallyTypeNotImplemented` and stores no results (a `refused-level` each).
- `enum-variants.json` (beside `coverage.md`) gives, per row that maps to an enum (one entry per
  enum and row, so a variant one row's cases cover is never credited to another row of the same
  enum), the enum, its source file, the row and each variant's `documented` (a level of that row),
  `state`, `credits`, `cases` (that row's) and, when unreachable, its `rationale`:

  ```json
  {"version": 1, "product": "release-10.1", "enums": [{"enum": "CountingAlgType",
    "source": "packages/sequent-core/src/types/ceremonies.rs", "rows": ["contest.counting_algorithm"],
    "variants": [{"variant": "borda", "documented": true, "state": "refused", "credits": ["refusal"],
      "cases": [{"source": "scripts/e2e/robot/battery/tally/counting_algorithms_stack.robot",
                 "name": "A contest counted by borda holds the tally without results"}],
      "rationale": null}]}]}
  ```

## Credit split

Each row and finite level also gets the kinds of case its evidence names, except a case that
failed or was skipped in this run (a case not run here still counts; whether the named cases
passed is the row state's business): `runtime` (an observed `portal-behaviour`,
`service-behaviour`, `tally-behaviour` or `core-library` case), `admin` (an observed
`admin-authoring` case), `storage` (a read-back, or a `storage` or `ignored-path` credit),
`refusal` (an `expected-refusal` case). Its state is the strongest of `runtime`, `refused`,
`unreachable` (an unreachable record), `admin-only`, `storage-only` and `missing`. `row-states.json`
adds `credits`, `credit_state` and `level_credits` (`{"<level>": {"credits": [...], "state": "..."}}`)
to each row and `credit_split` (levels per state) at the top, beside the keys readers already use.
`coverage.md` lists the levels "Covered only through the admin form" and "Covered only by storage
read-back" with their cases. The split does not fail the gate yet: it shows where behaviour rests on
the admin form or on a read-back alone.

`--strict` exits 1 when any of these hold:

- there is no output, or a given output does not exist;
- a shard named with `--expect-shard NAME=LANE[,LANE]` has no output for a lane under
  `--shards-dir`/`--shard-prefix`NAME`/robot/`LANE; the problem names the shard;
- an output is unreadable, for example cut off when its run died; the problem names the lane;
- an output holds no executed test;
- a required lane has no output;
- any case in an output failed or skipped, whether a row needs it or not;
- the core lane ran but `election/enum_schema.robot`'s freshness case did not (the gate reads the
  committed schema it keeps fresh);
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
read-back. The report gives the raw totals first, `rows_with_integration` out of 225 and
`values_with_integration` out of 235, then the inaccessible rows and levels, then the gaps by name;
the markdown report puts native (all lanes) and integration level counts side by side.

The only way out is an `unreachable` entry with a `reason`: `no-release-reader`,
`no-release-writer`, `not-exposed-on-service-or-portal` (with a rationale quoting the code) or
`external-system-not-in-stack` (with a `system` from the fixed list: `telephony provider`,
`SMS provider`, `email provider`, and a rationale in words). Each citation quotes the code as above;
a `file:line` citation fails in any evidence rationale. An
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
cargo test --locked --manifest-path packages/step-robot/Cargo.toml --target-dir packages/rust-local-target
```

## Review dispositions

- REVIEW-2 M5 (development values refused only where credentials go): changed so that
  `step-robot scan-artifacts` refuses the positional-only values wherever they appear. Re-probed by the
  integration stream in the task checkout: 22 positional-only values in 11 file shapes were all
  refused, and the 18 long values are refused anywhere. Not yet re-probed by the reviewer.
- REVIEW-2 M10 (two refusals repeated across `election/` and `portal/` under different wording):
  fixed by removing the two portal copies; `election/` keeps each refusal once.
