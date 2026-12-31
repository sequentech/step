// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The variant check and the credit split on small schemas and entries.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{json, Value as Json};

use super::split::{self, Split};
use super::variants::{self, Mapping, Schema, Shape};
use super::{Case, Entry, Row};

fn definitions(items: &[(&str, Json)]) -> BTreeMap<String, Json> {
    items
        .iter()
        .map(|(name, schema)| ((*name).to_string(), schema.clone()))
        .collect()
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_string()).collect()
}

#[test]
fn unit_variants_are_read_from_enum_one_of_and_const() {
    let defs = definitions(&[
        (
            "Plain",
            json!({"type": "string", "enum": ["random", "custom"]}),
        ),
        (
            "Described",
            json!({"oneOf": [{"type": "string", "enum": ["warn"]}, {"const": "refuse"}]}),
        ),
    ]);
    let option = json!({"anyOf": [{"$ref": "#/definitions/Plain"}, {"type": "null"}]});
    assert_eq!(
        variants::shape(&option, &defs),
        Shape::Enum(Some("Plain".into()), strings(&["random", "custom"]))
    );
    let all_of = json!({"allOf": [{"$ref": "#/definitions/Described"}]});
    assert_eq!(
        variants::shape(&all_of, &defs),
        Shape::Enum(Some("Described".into()), strings(&["warn", "refuse"]))
    );
}

#[test]
fn a_data_variant_is_named_by_its_external_tag() {
    let defs = definitions(&[(
        "Format",
        json!({"oneOf": [
            {"type": "string", "enum": ["iso-local", "date-only"]},
            {"type": "object", "additionalProperties": false,
             "properties": {"custom": {"type": "string"}}, "required": ["custom"]}
        ]}),
    )]);
    assert_eq!(
        variants::shape(&json!({"$ref": "#/definitions/Format"}), &defs),
        Shape::Enum(
            Some("Format".into()),
            strings(&["iso-local", "date-only", "custom"])
        )
    );
}

#[test]
fn booleans_and_free_text_are_not_enums() {
    let defs = definitions(&[]);
    assert_eq!(
        variants::shape(&json!({"type": ["boolean", "null"]}), &defs),
        Shape::Boolean
    );
    assert_eq!(
        variants::shape(&json!({"type": ["string", "null"]}), &defs),
        Shape::Other
    );
    let untagged = json!({"oneOf": [{"type": "string"}, {"type": "integer"}]});
    assert_eq!(variants::shape(&untagged, &defs), Shape::Other);
}

fn schema() -> Schema {
    Schema::from_json(&json!({
        "version": 1,
        "roots": {
            "event.presentation": {
                "type": "object",
                "properties": {
                    "order": {"anyOf": [{"$ref": "#/definitions/Order"}, {"type": "null"}]},
                    "flag": {"type": ["boolean", "null"]},
                    "note": {"type": ["string", "null"]},
                    "receipts": {"anyOf": [{"$ref": "#/definitions/Receipts"}, {"type": "null"}]},
                    "types": {"type": "object", "additionalProperties": {"$ref": "#/definitions/Type"}},
                    "urls": {"type": "array", "items": {"$ref": "#/definitions/Url"}}
                },
                "definitions": {
                    "Order": {"type": "string", "enum": ["random", "custom", "alphabetical"]},
                    "Receipts": {"type": "object", "properties": {"policy": {"$ref": "#/definitions/Policy"}}},
                    "Policy": {"type": "string", "enum": ["disabled", "signed"]},
                    "Type": {"type": "object", "properties": {"layout": {"$ref": "#/definitions/Order"}}},
                    "Url": {"type": "object", "properties": {"is_image": {"type": "boolean"}}}
                }
            },
            "event.presentation.receipts": {
                "type": "object",
                "properties": {"policy": {"type": "string", "enum": ["only-here"]}}
            }
        },
        "types": {
            "Algorithm": {"$schema": "x", "title": "Algorithm", "type": "string",
                          "enum": ["plurality", "borda", "cumulative"]}
        }
    }))
    .unwrap()
}

#[test]
fn a_row_maps_through_its_struct_field_and_the_longest_root() {
    let schema = schema();
    let enum_of = |scope: &str, field: &str| match schema.row_shape(scope, field) {
        Some(Shape::Enum(name, variants)) => (name, variants),
        other => panic!("{scope}.{field}: {other:?}"),
    };
    assert_eq!(
        enum_of("event.presentation", "order").0.as_deref(),
        Some("Order")
    );
    // The root of the nested scope wins over walking from event.presentation.
    assert_eq!(
        enum_of("event.presentation.receipts", "policy").1,
        strings(&["only-here"])
    );
    // Map values and list items.
    assert_eq!(
        enum_of("event.presentation.types", "layout").0.as_deref(),
        Some("Order")
    );
    assert_eq!(
        schema.row_shape("event.presentation.urls", "is_image"),
        Some(Shape::Boolean)
    );
    assert_eq!(schema.row_shape("event.presentation", "missing"), None);
    assert_eq!(schema.row_shape("tally", "anything"), None);
    assert_eq!(
        schema.named("Algorithm"),
        Some(strings(&["plurality", "borda", "cumulative"]))
    );
}

#[test]
fn two_types_of_one_name_cannot_be_told_apart() {
    let errors = Schema::from_json(&json!({
        "version": 1,
        "roots": {"a": {"definitions": {"X": {"enum": ["a"]}}}},
        "types": {"X": {"enum": ["b"]}}
    }))
    .err()
    .unwrap();
    assert!(errors[0].contains("both called X"), "{errors:?}");
}

fn row(scope: &str, field: &str, levels: &[&str]) -> Row {
    Row {
        scope: Some(scope.to_string()),
        field: field.to_string(),
        values: String::new(),
        discrete: strings(levels),
        partition_note: String::new(),
        source: String::new(),
        bindings: Vec::new(),
        binding_changed: false,
        readers: Vec::new(),
        class: None,
    }
}

fn mapping(document: &Json) -> Mapping {
    let (mapping, errors) = Mapping::from_json(document, "ovcs", "enum-map.json");
    assert!(errors.is_empty(), "{errors:?}");
    mapping
}

/// A repository root with one source file a rationale can cite.
fn repository() -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("packages/sequent-core/src/types.rs");
    std::fs::create_dir_all(source.parent().unwrap()).unwrap();
    std::fs::write(
        &source,
        "pub enum Order { Random, Custom, Alphabetical }\npub enum Algorithm {}\npub struct Free { pub note: Option<String>, pub counting_algorithm: String }\n",
    )
    .unwrap();
    directory
}

/// The problems of the reverse direction (schema to index), which the
/// tests of the index-to-enum direction leave out.
fn reverse(problem: &str) -> bool {
    problem.contains("no row of the field index names it") || problem.contains("no row maps to it")
}

fn compare_all(root: &Path, map: &Json, rows: &[Row]) -> variants::Checked {
    variants::compare(
        root,
        "ovcs",
        &schema(),
        &mapping(map),
        rows,
        &BTreeMap::new(),
    )
}

fn compare(root: &Path, map: &Json, rows: &[Row]) -> variants::Checked {
    let mut checked = compare_all(root, map, rows);
    checked.problems.retain(|problem| !reverse(problem));
    checked
}

/// Review F5: `event.presentation.keys_ceremony_policy` documented no
/// finite levels, so its enum was never compared, and a new variant passed.
#[test]
fn a_row_of_fewer_than_two_levels_is_still_compared_with_its_enum() {
    let repo = repository();
    let mut prose = row("event.presentation", "order", &[]);
    prose.values = "Check the stored representation".to_string();
    let checked = compare(repo.path(), &empty_map(), &[prose.clone()]);
    for variant in ["random", "custom", "alphabetical"] {
        assert!(
            checked
                .problems
                .iter()
                .any(|p| p.contains(&format!("Order has the variant {variant}"))),
            "{:?}",
            checked.problems
        );
    }
    // One documented level counts as documented.
    prose.values = "`random` or prose".to_string();
    let checked = compare(repo.path(), &empty_map(), &[prose]);
    assert_eq!(checked.problems.len(), 2, "{:?}", checked.problems);
    // A prose row of a field that is no enum still needs nothing.
    let mut note = row("event.presentation", "note", &[]);
    note.values = "Free text".to_string();
    assert!(compare(repo.path(), &empty_map(), &[note])
        .problems
        .is_empty());
}

/// Review F6: an enum field with no row, or a type no row maps, was silent.
#[test]
fn every_enum_field_and_type_of_the_schema_is_indexed_or_recorded() {
    let repo = repository();
    let rows = [row(
        "event.presentation",
        "order",
        &["random", "custom", "alphabetical"],
    )];
    let checked = compare_all(repo.path(), &empty_map(), &rows);
    let mut found: Vec<&str> = checked
        .problems
        .iter()
        .map(|problem| problem.split(':').next().unwrap_or_default())
        .collect();
    found.sort_unstable();
    assert_eq!(
        found,
        [
            "Algorithm",
            "event.presentation.receipts.policy",
            "event.presentation.types.layout"
        ],
        "{:?}",
        checked.problems
    );
    let source = repo.path().join("packages/sequent-core/src/types.rs");
    std::fs::write(
        &source,
        "pub enum Order {}\npub enum Algorithm {}\nlet layout = never_read();\nline\nline\nline\nline\nline\nline\nlet policy = only_here();\n",
    )
    .unwrap();
    let recorded = json!({"version": 1, "unindexed": [
        {"field": "event.presentation.receipts.policy", "enum": "event.presentation.receipts.policy",
         "rationale": "Not configured by events (packages/sequent-core/src/types.rs `let policy = only_here();`)."},
        {"field": "event.presentation.types.layout", "enum": "Order",
         "rationale": "Never read (packages/sequent-core/src/types.rs `let layout = never_read();`)."},
        {"enum": "Algorithm", "rationale": "Stored elsewhere (packages/sequent-core/src/types.rs `pub enum Algorithm`)."}]});
    let checked = compare_all(repo.path(), &recorded, &rows);
    assert!(checked.problems.is_empty(), "{:?}", checked.problems);
    // A stale entry fails.
    let stale = json!({"version": 1, "unindexed": [
        {"field": "event.presentation.order", "enum": "Order",
         "rationale": "x (packages/sequent-core/src/types.rs `pub enum Order`)"}]});
    let checked = compare_all(repo.path(), &stale, &rows);
    assert!(
        checked
            .problems
            .iter()
            .any(|p| p.contains("remove the unindexed entry")),
        "{:?}",
        checked.problems
    );
}

/// Review F7: a rationale citing any existing line passed.
#[test]
fn a_rationale_must_cite_lines_that_mention_what_it_justifies() {
    let repo = repository();
    let source = repo.path().join("packages/sequent-core/src/long.rs");
    let mut text: Vec<String> = (1..=20).map(|n| format!("line {n}")).collect();
    text[14] = "    Alphabetical, // never written".to_string();
    std::fs::write(&source, text.join("\n")).unwrap();
    let rows = [row("event.presentation", "order", &["random", "custom"])];
    let cite = |quote: &str| {
        json!({"version": 1, "unreachable": [{"enum": "Order", "variant": "alphabetical",
            "rationale": format!("No writer sets it (packages/sequent-core/src/long.rs `{quote}`).")}]})
    };
    let far = compare(repo.path(), &cite("line 5"), &rows);
    assert!(
        far.problems
            .iter()
            .any(|p| p.contains("never names alphabetical")),
        "{:?}",
        far.problems
    );
    // The line itself.
    assert!(compare(repo.path(), &cite("Alphabetical,"), &rows)
        .problems
        .is_empty());
    // Review round 5: a line three lines away counted; only the quoted line
    // itself does.
    let near = compare(repo.path(), &cite("line 14"), &rows);
    assert!(
        near.problems
            .iter()
            .any(|p| p.contains("never names alphabetical")),
        "{:?}",
        near.problems
    );
}

/// Review round 5: the match ignored case, so `ALPHABETICAL_SORT` or a
/// comment's `alphaBetical` mentioned `alphabetical`. A spelling must match
/// with its case.
#[test]
fn a_mention_keeps_its_case() {
    let repo = repository();
    let source = repo.path().join("packages/sequent-core/src/long.rs");
    let rows = [row("event.presentation", "order", &["random", "custom"])];
    let cite = |quote: &str| {
        json!({"version": 1, "unreachable": [{"enum": "Order", "variant": "alphabetical",
            "rationale": format!("No writer (packages/sequent-core/src/long.rs `{quote}`).")}]})
    };
    for (line, mentioned) in [
        ("    AlphaBetical,", false),
        ("    alphaBetical,", false),
        ("    Alphabetical,", true),
        ("    ALPHABETICAL,", true),
        ("    \"alphabetical\" => x,", true),
    ] {
        std::fs::write(&source, format!("a\n{line}\nb\n")).unwrap();
        let problems = compare(repo.path(), &cite(line.trim()), &rows).problems;
        assert_eq!(problems.is_empty(), mentioned, "{line}: {problems:?}");
    }
}

/// Review round 8: the mention could sit in a comment, a message or a call's
/// string argument on the quoted line, and a chain's anchors were never
/// checked: only its last quote was. The name must be in the quote's code,
/// or be a literal that is the serialized value itself.
#[test]
fn a_mention_is_in_the_quotes_code() {
    let repo = repository();
    let source = repo.path().join("packages/sequent-core/src/long.rs");
    let rows = [row("event.presentation", "order", &["random", "custom"])];
    let cite = |quote: &str| {
        json!({"version": 1, "unreachable": [{"enum": "Order", "variant": "alphabetical",
            "rationale": format!("No writer (packages/sequent-core/src/long.rs {quote}).")}]})
    };
    std::fs::write(
        &source,
        "fn f() {\n    // the order\n    log(\"alphabetical\");\n    bail!(\"alphabetical is never set\");\n    Alphabetical,\n}\n#[serde(rename = \"alphabetical\")]\nfn g() {\n    Alphabetical,\n}\n",
    )
    .unwrap();
    for (quote, why) in [
        ("`log(\"alphabetical\");`", "never names alphabetical"),
        (
            "`bail!(\"alphabetical is never set\");`",
            "never names alphabetical",
        ),
        ("`// the order` > `Alphabetical,`", "a comment"),
    ] {
        let problems = compare(repo.path(), &cite(quote), &rows).problems;
        assert!(
            problems.iter().any(|p| p.contains(why)),
            "{quote}: {problems:?}"
        );
    }
    for quote in [
        "`#[serde(rename = \"alphabetical\")]`",
        "`fn f() {` > `Alphabetical,`",
    ] {
        let problems = compare(repo.path(), &cite(quote), &rows).problems;
        assert!(problems.is_empty(), "{quote}: {problems:?}");
    }
}

/// Review round 9: a word's bytes include `-`, so `weighted-voting` is not named by
/// `not-weighted-voting`.
#[test]
fn a_hyphenated_mention_is_a_whole_word() {
    let repo = repository();
    let source = repo.path().join("packages/sequent-core/src/kind.rs");
    std::fs::write(
        &source,
        "#[serde(rename = \"not-weighted-voting\")]\nNotWeighted,\n#[serde(rename = \"weighted-voting\")]\nWeighted,\n",
    )
    .unwrap();
    let rows = [row("event.presentation", "order", &["random", "custom"])];
    let cite = |quote: &str| {
        json!({"version": 1, "unreachable": [{"enum": "Order", "variant": "weighted-voting",
            "rationale": format!("No writer (packages/sequent-core/src/kind.rs `{quote}`).")}]})
    };
    let problems = compare(
        repo.path(),
        &cite("#[serde(rename = \"not-weighted-voting\")]"),
        &rows,
    )
    .problems;
    assert!(
        problems
            .iter()
            .any(|p| p.contains("never names weighted-voting")),
        "{problems:?}"
    );
    let problems = compare(
        repo.path(),
        &cite("#[serde(rename = \"weighted-voting\")]"),
        &rows,
    )
    .problems;
    assert!(
        !problems.iter().any(|p| p.contains("never names")),
        "{problems:?}"
    );
}

/// Review round 9: a chain joined by anything but ` > ` (`>` without spaces, `→`) was read
/// as its anchor alone.
#[test]
fn a_chain_is_joined_by_space_greater_than_space() {
    let repo = repository();
    let source = repo.path().join("packages/sequent-core/src/chain.rs");
    std::fs::write(&source, "impl Order {\n    fn alphabetical() {}\n}\n").unwrap();
    for rationale in [
        "No writer (packages/sequent-core/src/chain.rs `impl Order {` >`fn alphabetical()`).",
        "No writer (packages/sequent-core/src/chain.rs `impl Order {` → `fn alphabetical()`).",
        "No writer (packages/sequent-core/src/chain.rs `impl Order {`  >  `fn alphabetical()`).",
        // Review round 9c: other arrows.
        "No writer (packages/sequent-core/src/chain.rs `impl Order {` -> `fn alphabetical()`).",
        "No writer (packages/sequent-core/src/chain.rs `impl Order {` => `fn alphabetical()`).",
        "No writer (packages/sequent-core/src/chain.rs `impl Order {` >> `fn alphabetical()`).",
        // Review round 9d.
        "No writer (packages/sequent-core/src/chain.rs `impl Order {` › `fn alphabetical()`).",
        "No writer (packages/sequent-core/src/chain.rs `impl Order {` » `fn alphabetical()`).",
        "No writer (packages/sequent-core/src/chain.rs `impl Order {` &gt; `fn alphabetical()`).",
        "No writer (packages/sequent-core/src/chain.rs `impl Order {` >\n`fn alphabetical()`).",
    ] {
        let quoted = super::quoted_citations("place", rationale, repo.path());
        assert!(
            quoted
                .errors
                .iter()
                .any(|error| error.contains("which is not ` > `")),
            "{rationale}: {:?}",
            quoted.errors
        );
    }
    // Review round 9c: a colon between the path and its quote makes no citation.
    let quoted = super::quoted_citations(
        "place",
        "No writer (packages/sequent-core/src/chain.rs: `fn alphabetical()`).",
        repo.path(),
    );
    assert!(
        quoted
            .errors
            .iter()
            .any(|error| error.contains("followed by a colon")),
        "{:?}",
        quoted.errors
    );
    let quoted = super::quoted_citations(
        "place",
        "No writer (packages/sequent-core/src/chain.rs `impl Order {` > `fn alphabetical()`).",
        repo.path(),
    );
    assert!(quoted.errors.is_empty(), "{:?}", quoted.errors);
}

/// Review round 9c: what bounds a mention, deliberately. A word's bytes are
/// letters, digits, `_` and `-`, so `PAUSED` is named by `(PAUSED)`,
/// `"PAUSED"` or `Status::PAUSED`, not by `NOT_PAUSED`, `a-PAUSED` (another
/// kebab-case value) or `PAUSED-x`.
#[test]
fn a_mention_is_bounded_by_anything_but_a_word_byte_or_a_hyphen() {
    for named in [
        "(PAUSED)",
        "\"PAUSED\"",
        "Status::PAUSED",
        "x = PAUSED;",
        "PAUSED",
    ] {
        assert!(variants::mentions("PAUSED", [named]), "{named}");
    }
    for other in ["NOT_PAUSED", "a-PAUSED", "PAUSED-x", "PAUSEDLY"] {
        assert!(!variants::mentions("PAUSED", [other]), "{other}");
    }
}

/// Review round 9c: an evidence rationale could cite `log("PAUSED")` for the
/// value PAUSED: a quote that names the entry's value names it in its code.
#[test]
fn an_evidence_quote_names_its_value_in_code() {
    let repo = repository();
    let source = repo.path().join("packages/sequent-core/src/evidence.rs");
    std::fs::write(
        &source,
        "fn f() {\n    log(\"PAUSED\");\n    // PAUSED is handled here\n    handle(status);\n    if status == \"PAUSED\" {}\n}\n",
    )
    .unwrap();
    let cite = |quote: &str| {
        super::evidence_citations(
            "place",
            &format!("Handled at packages/sequent-core/src/evidence.rs `{quote}`."),
            "PAUSED",
            None,
            repo.path(),
        )
    };
    let logged = cite("log(\"PAUSED\");");
    assert!(
        logged
            .iter()
            .any(|error| error.contains("names PAUSED only outside its code")),
        "{logged:?}"
    );
    assert!(cite("handle(status);").is_empty());
    assert!(cite("if status == \"PAUSED\" {}").is_empty());
}

/// Review round 9d: an unreachable entry's citations must quote code that
/// names its field; copied from another field's entry, they did not.
#[test]
fn an_unreachable_entrys_citations_name_its_field() {
    let repo = repository();
    let source = repo.path().join("packages/sequent-core/src/slate.rs");
    std::fs::write(
        &source,
        "pub struct Slate {\n    pub alias: Option<String>,\n    pub description: Option<String>,\n}\nfn build() {\n    annotations.insert(\"ivr:i18n\".to_string(), text);\n}\n",
    )
    .unwrap();
    let cite = |field: &str, quote: &str| {
        super::evidence_citations(
            "place",
            &format!("Declared at packages/sequent-core/src/slate.rs `{quote}`."),
            "*",
            Some(field),
            repo.path(),
        )
    };
    let copied = cite("description", "pub alias: Option<String>,");
    assert!(
        copied
            .iter()
            .any(|error| error.contains("names description")),
        "{copied:?}"
    );
    assert!(cite("description", "pub description: Option<String>,").is_empty());
    assert!(cite(
        "ivr:i18n",
        "annotations.insert(\"ivr:i18n\".to_string(), text);"
    )
    .is_empty());
}

/// Review round 5: a rationale could cite documentation, a README or the
/// enum map itself, which say whatever their author wrote. A citation names
/// a source file under packages/ by its repository path.
#[test]
fn a_citation_names_a_source_file_under_packages() {
    let repo = repository();
    let rows = [row("event.presentation", "order", &["random", "custom"])];
    for (path, text) in [
        ("docs/order.md", "alphabetical is never written"),
        (
            "packages/sequent-core/README.md",
            "alphabetical is never written",
        ),
        (
            "scripts/e2e/robot/battery/coverage/enum-map.json",
            "\"variant\": \"alphabetical\"",
        ),
        (
            "sequent-core/src/order.rs",
            "// alphabetical is never written",
        ),
    ] {
        let file = repo.path().join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, format!("{text}\n")).unwrap();
        // Also where the old lookup under packages/ found a bare path.
        let under = repo.path().join("packages").join(path);
        std::fs::create_dir_all(under.parent().unwrap()).unwrap();
        std::fs::write(&under, format!("{text}\n")).unwrap();
        let map = json!({"version": 1, "unreachable": [{"enum": "Order", "variant": "alphabetical",
            "rationale": format!("No writer ({path} `{text}`).")}]});
        let problems = compare(repo.path(), &map, &rows).problems;
        assert!(
            problems
                .iter()
                .any(|p| p.contains(&format!("cites {path}, which is not"))),
            "{path}: {problems:?}"
        );
    }
}

/// Review round 4, OVCS F7: `alphabetical` inside a longer identifier is not
/// a mention; the name must stand as a whole word.
#[test]
fn a_mention_is_a_whole_word() {
    let repo = repository();
    let source = repo.path().join("packages/sequent-core/src/long.rs");
    std::fs::write(&source, "a\n    NotAlphabetical, // other\nb\n").unwrap();
    let rows = [row("event.presentation", "order", &["random", "custom"])];
    let map = json!({"version": 1, "unreachable": [{"enum": "Order", "variant": "alphabetical",
        "rationale": "No writer (packages/sequent-core/src/long.rs `NotAlphabetical`)."}]});
    let checked = compare(repo.path(), &map, &rows);
    assert!(
        checked
            .problems
            .iter()
            .any(|p| p.contains("never names alphabetical as a whole word")),
        "{:?}",
        checked.problems
    );
}

/// Review round 6: a citation could quote a comment, a string, a test or the
/// harness's own sources, which say whatever their author wrote. The quoted
/// line must be the product's code.
#[test]
fn a_citation_quotes_product_code() {
    let repo = repository();
    let rows = [row("event.presentation", "order", &["random", "custom"])];
    let source = "pub enum Order {\n    Random, // alphabetical is never written\n}\nconst NOTE: &str = \"alphabetical never\";\n#[cfg(test)]\nmod tests {\n    fn alphabetical_unused() {}\n}\n";
    let file = repo.path().join("packages/sequent-core/src/order.rs");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, source).unwrap();
    let cite = |path: &str, quote: &str| {
        json!({"version": 1, "unreachable": [{"enum": "Order", "variant": "alphabetical",
            "rationale": format!("No writer ({path} `{quote}`).")}]})
    };
    for (quote, why) in [
        ("alphabetical is never written", "a comment"),
        ("alphabetical never", "a string literal"),
        ("fn alphabetical_unused", "#[cfg(test)] item"),
    ] {
        let problems = compare(
            repo.path(),
            &cite("packages/sequent-core/src/order.rs", quote),
            &rows,
        )
        .problems;
        assert!(
            problems.iter().any(|p| p.contains(why)),
            "{quote}: {problems:?}"
        );
    }
    for (path, why) in [
        ("packages/step-robot/src/order.rs", "own harness"),
        ("packages/election-test-explorer/order.mjs", "own harness"),
        ("packages/sequent-core/tests/order.rs", "a test or a story"),
        (
            "packages/sequent-core/src/order_tests.rs",
            "a test or a story",
        ),
        (
            "packages/admin-portal/src/Order.test.tsx",
            "a test or a story",
        ),
        (
            "packages/admin-portal/src/Order.stories.tsx",
            "a test or a story",
        ),
        ("packages/admin-portal/src/gql/graphql.ts", "generated code"),
    ] {
        let file = repo.path().join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "const alphabetical = 1;\n").unwrap();
        let problems = compare(repo.path(), &cite(path, "const alphabetical = 1;"), &rows).problems;
        assert!(
            problems.iter().any(|p| p.contains(why)),
            "{path}: {problems:?}"
        );
    }
}

/// Review round 4, 10.1 CI: the base added lines above every cited line, and
/// each `file:line` citation then pointed at other code. A quoted citation
/// follows its text; a line number is refused; text that is gone or found
/// twice fails.
#[test]
fn a_citation_quotes_its_line_and_survives_edits_above_it() {
    let repo = repository();
    let source = repo.path().join("packages/sequent-core/src/long.rs");
    let rows = [row("event.presentation", "order", &["random", "custom"])];
    let cite = |rationale: &str| {
        json!({"version": 1, "unreachable": [{"enum": "Order", "variant": "alphabetical",
            "rationale": rationale}]})
    };
    let quoted = cite("No writer sets it (packages/sequent-core/src/long.rs `Alphabetical,`).");
    let body = "line\n    Alphabetical, // never written\nline\n";
    std::fs::write(&source, body).unwrap();
    assert!(compare(repo.path(), &quoted, &rows).problems.is_empty());
    // 53 lines added above it: the quote still finds it.
    std::fs::write(&source, "// added\n".repeat(53) + body).unwrap();
    assert!(compare(repo.path(), &quoted, &rows).problems.is_empty());
    let problems = |map: &Json| compare(repo.path(), map, &rows).problems;
    // A line number is refused even where it is right.
    let numbered = cite("No writer sets it (packages/sequent-core/src/long.rs:55).");
    assert!(
        problems(&numbered)
            .iter()
            .any(|p| p.contains("by line number")),
        "{:?}",
        problems(&numbered)
    );
    // The quoted text is gone.
    std::fs::write(&source, "line\n    Sorted, // never written\n").unwrap();
    assert!(
        problems(&quoted)
            .iter()
            .any(|p| p.contains("no longer holds the quoted text")),
        "{:?}",
        problems(&quoted)
    );
    // The quoted text is ambiguous.
    std::fs::write(
        &source,
        "    Alphabetical, // never written\n    Alphabetical, // never read\n",
    )
    .unwrap();
    assert!(
        problems(&quoted).iter().any(|p| p.contains("2 times")),
        "{:?}",
        problems(&quoted)
    );
    // Narrowed by the text before it, it is found again.
    std::fs::write(
        &source,
        "impl Sorted {\n    Alphabetical, // never written\n}\nimpl Order {\n    Alphabetical, // never written\n}\n",
    )
    .unwrap();
    let narrowed =
        cite("No writer (packages/sequent-core/src/long.rs `impl Order {` > `Alphabetical,`).");
    assert!(problems(&narrowed).is_empty(), "{:?}", problems(&narrowed));
    let missing = cite("No writer (packages/sequent-core/src/long.rs `impl Order {` > `Custom`).");
    assert!(
        problems(&missing)
            .iter()
            .any(|p| p.contains("`Custom` within the block of `impl Order {`")),
        "{:?}",
        problems(&missing)
    );
    // Text that holds a backtick is quoted in two backticks and a space.
    std::fs::write(
        &source,
        "const a = 1;\n    <TextInput source={`presentation.alphabetical`} />\n",
    )
    .unwrap();
    let templated = cite(
        "No writer (packages/sequent-core/src/long.rs `` <TextInput source={`presentation.alphabetical`} /> ``).",
    );
    assert!(
        problems(&templated).is_empty(),
        "{:?}",
        problems(&templated)
    );
    // Review round 7: a narrowed quote was the first match anywhere after its
    // anchor. Past the anchor's block it is not found, and twice within it is
    // ambiguous.
    std::fs::write(
        &source,
        "impl Order {\n    fn a() {}\n}\nimpl Sorted {\n    Alphabetical, // never written\n}\n",
    )
    .unwrap();
    assert!(
        problems(&narrowed)
            .iter()
            .any(|p| p.contains("within the block of `impl Order {`")),
        "{:?}",
        problems(&narrowed)
    );
    std::fs::write(
        &source,
        "impl Order {\n    Alphabetical, // never written\n    Alphabetical, // never read\n}\n",
    )
    .unwrap();
    assert!(
        problems(&narrowed)
            .iter()
            .any(|p| p.contains("2 times within the block")),
        "{:?}",
        problems(&narrowed)
    );
}

/// Review round 4, OVCS 9: a map or a list of an enum was invisible to the
/// walk, so `election.status.lifecycle_windows` needed no row and no record.
#[test]
fn an_enum_below_a_map_or_a_list_is_an_enum_field() {
    let document = json!({"version": 1,
        "roots": {"election.status": {"title": "ElectionStatus", "type": "object", "properties": {
            "windows": {"type": ["object", "null"], "additionalProperties": {"$ref": "#/definitions/WindowState"}},
            "states": {"type": "array", "items": {"$ref": "#/definitions/WindowState"}},
            "nested": {"type": "object", "additionalProperties": {"type": "array", "items": {"$ref": "#/definitions/WindowState"}}}
        }, "definitions": {"WindowState": {"type": "string", "enum": ["OPEN", "CLOSED"]}}}},
        "types": {}});
    let schema = Schema::from_json(&document).unwrap();
    let fields = schema.enum_fields();
    for name in [
        "election.status.windows",
        "election.status.states",
        "election.status.nested",
    ] {
        assert_eq!(
            fields.get(name).map(String::as_str),
            Some("WindowState"),
            "{fields:?}"
        );
    }
    assert!(matches!(
        schema.row_shape("election.status", "windows"),
        Some(variants::Shape::Enum(Some(_), _))
    ));
}

const EMPTY_MAP: &str = r#"{"version": 1, "rows": [], "no_enum": [], "unreachable": []}"#;

fn empty_map() -> Json {
    serde_json::from_str(EMPTY_MAP).unwrap()
}

#[test]
fn matching_levels_pass_and_name_the_enum_and_its_source() {
    let repo = repository();
    let checked = compare(
        repo.path(),
        &empty_map(),
        &[
            row(
                "event.presentation",
                "order",
                &["random", "custom", "alphabetical"],
            ),
            row("event.presentation", "flag", &["false", "true"]),
            row("tenant", "mail", &["false", "true"]),
        ],
    );
    assert!(checked.problems.is_empty(), "{:?}", checked.problems);
    let document = &checked.document;
    assert_eq!(document["version"], 1);
    assert_eq!(document["product"], "ovcs");
    let only = &document["enums"][0];
    assert_eq!(document["enums"].as_array().unwrap().len(), 1);
    assert_eq!(only["enum"], "Order");
    assert_eq!(only["source"], "packages/sequent-core/src/types.rs");
    assert_eq!(only["rows"], json!(["event.presentation.order"]));
    assert_eq!(
        only["variants"][0],
        json!({"variant": "random", "documented": true, "state": "missing",
               "credits": [], "cases": [], "rationale": null})
    );
}

#[test]
fn a_variant_without_a_level_fails_unless_recorded_unreachable() {
    let repo = repository();
    let rows = [row("event.presentation", "order", &["random", "custom"])];
    let checked = compare(repo.path(), &empty_map(), &rows);
    assert_eq!(checked.problems.len(), 1, "{:?}", checked.problems);
    assert!(checked.problems[0].contains("Order has the variant alphabetical"));
    assert_eq!(
        checked.document["enums"][0]["variants"][2]["state"],
        "missing"
    );
    assert_eq!(
        checked.document["enums"][0]["variants"][2]["documented"],
        false
    );

    let recorded = json!({"version": 1, "unreachable": [
        {"enum": "Order", "variant": "alphabetical",
         "rationale": "No writer sets it (packages/sequent-core/src/types.rs `pub enum Order { Random, Custom, Alphabetical }`)."}]});
    let checked = compare(repo.path(), &recorded, &rows);
    assert!(checked.problems.is_empty(), "{:?}", checked.problems);
    let variant = &checked.document["enums"][0]["variants"][2];
    assert_eq!(variant["state"], "unreachable");
    assert_eq!(
        variant["rationale"],
        "No writer sets it (packages/sequent-core/src/types.rs `pub enum Order { Random, Custom, Alphabetical }`)."
    );

    let uncited = json!({"version": 1, "unreachable": [
        {"enum": "Order", "variant": "alphabetical", "rationale": "No writer sets it."}]});
    let checked = compare(repo.path(), &uncited, &rows);
    assert!(
        checked
            .problems
            .iter()
            .any(|p| p.contains("needs a citation that quotes a line")),
        "{:?}",
        checked.problems
    );
}

#[test]
fn a_level_that_names_no_variant_fails() {
    let repo = repository();
    let checked = compare(
        repo.path(),
        &empty_map(),
        &[row(
            "event.presentation",
            "order",
            &["random", "custom", "alphabetical", "by-size"],
        )],
    );
    assert_eq!(checked.problems.len(), 1, "{:?}", checked.problems);
    assert!(checked.problems[0].contains("the documented level by-size is not a variant of Order"));
}

#[test]
fn a_documented_variant_recorded_unreachable_is_a_contradiction() {
    let repo = repository();
    let map = json!({"version": 1, "unreachable": [
        {"enum": "Order", "variant": "random", "rationale": "x (packages/sequent-core/src/types.rs `pub enum Order`)"},
        {"enum": "Order", "variant": "sideways", "rationale": "x (packages/sequent-core/src/types.rs `pub enum Order`)"}]});
    let checked = compare(
        repo.path(),
        &map,
        &[row(
            "event.presentation",
            "order",
            &["random", "custom", "alphabetical"],
        )],
    );
    assert!(checked
        .problems
        .iter()
        .any(|p| p.contains("so it is not unreachable")));
    assert!(checked
        .problems
        .iter()
        .any(|p| p.contains("sideways is not a variant of Order")));
}

#[test]
fn text_fields_map_explicitly_or_are_recorded_without_an_enum() {
    let repo = repository();
    let rows = [
        row(
            "contest",
            "counting_algorithm",
            &["plurality", "borda", "cumulative"],
        ),
        row("event.presentation", "note", &["a", "b"]),
    ];
    let checked = compare(repo.path(), &empty_map(), &rows);
    assert_eq!(checked.problems.len(), 2, "{:?}", checked.problems);
    assert!(checked
        .problems
        .iter()
        .all(|p| p.contains("maps to no Rust enum")));

    let map = json!({"version": 1,
        "rows": [{"row": "contest.counting_algorithm", "enum": "Algorithm", "reason": "stored as text"}],
        "no_enum": [{"row": "event.presentation.note", "rationale": "free text (packages/sequent-core/src/types.rs `pub note: Option<String>, pub counting_algorithm: String`)"}]});
    let checked = compare(repo.path(), &map, &rows);
    assert!(checked.problems.is_empty(), "{:?}", checked.problems);
    assert_eq!(checked.document["enums"][0]["enum"], "Algorithm");
    assert_eq!(
        checked.document["enums"][0]["rows"],
        json!(["contest.counting_algorithm"])
    );
}

#[test]
fn stale_or_unneeded_mapping_entries_fail() {
    let repo = repository();
    let map = json!({"version": 1,
        "rows": [{"row": "event.presentation.order", "enum": "Order", "reason": "x"},
                 {"row": "gone.field", "enum": "Algorithm", "reason": "x"}],
        "no_enum": [],
        "unreachable": []});
    let checked = compare(
        repo.path(),
        &map,
        &[row(
            "event.presentation",
            "order",
            &["random", "custom", "alphabetical"],
        )],
    );
    assert!(checked
        .problems
        .iter()
        .any(|p| p.contains("already maps to Order through its struct field")));
    assert!(checked
        .problems
        .iter()
        .any(|p| p.contains("gone.field is not a row")));
}

#[test]
fn mapping_entries_of_the_other_product_are_left_out() {
    let document = json!({"version": 1, "no_enum": [
        {"row": "a.b", "product": "release-10.1", "rationale": "x"},
        {"row": "a.c", "rationale": ""}]});
    let (_, errors) = Mapping::from_json(&document, "ovcs", "enum-map.json");
    assert_eq!(errors, ["enum-map.json#no_enum[1]: rationale must be text"]);
}

#[test]
fn a_missing_schema_file_is_a_problem() {
    let repo = repository();
    let checked = variants::check(
        repo.path(),
        &repo.path().join("battery"),
        "ovcs",
        &[],
        &BTreeMap::new(),
    )
    .unwrap();
    assert_eq!(checked.problems.len(), 1);
    assert!(checked.problems[0].contains("does not exist"));
}

fn entry(value: &str, state: &str, layer: &str, extra: &Json) -> Entry {
    let mut data = json!({"scope": "event.presentation", "field": "order", "value": value,
        "state": state, "layer": layer, "kind": "configurable", "rationale": "r",
        "suite": "s.robot", "case": format!("{layer} {value}")});
    for (key, item) in extra.as_object().unwrap() {
        data[key] = item.clone();
    }
    let mut entry = Entry::new(data);
    if state != "unreachable" {
        entry.case = Some(Case {
            verdict: "PASS".into(),
            tags: vec!["lane-stack".into()],
            in_scope: true,
        });
        entry.class = Some("verified".into());
    }
    entry
}

/// Review F14: a case that failed or was skipped in the run still earned the
/// level its credit.
#[test]
fn a_failed_or_skipped_case_earns_no_credit() {
    let none = json!({});
    for class in ["failed", "skipped"] {
        let mut ran = entry("custom", "observed", "portal-behaviour", &none);
        ran.class = Some(class.into());
        let split = split::level_split(std::slice::from_ref(&ran), "custom");
        assert!(split.credit_list().is_empty(), "{class}");
        assert_eq!(split.state(), "missing", "{class}");
    }
    let mut not_run = entry("custom", "observed", "portal-behaviour", &none);
    not_run.class = Some("not run in scope".into());
    assert_eq!(
        split::level_split(std::slice::from_ref(&not_run), "custom").credit_list(),
        ["runtime"]
    );
}

#[test]
fn each_level_gets_its_credit_kinds_and_strongest_state() {
    let none = json!({});
    let entries = vec![
        entry("random", "observed", "admin-authoring", &none),
        entry(
            "random",
            "read-back",
            "import-persistence-publication-contract",
            &none,
        ),
        entry("custom", "observed", "portal-behaviour", &none),
        entry("custom", "observed", "admin-authoring", &none),
        entry(
            "alphabetical",
            "read-back",
            "import-persistence-publication-contract",
            &none,
        ),
        entry(
            "sideways",
            "observed",
            "expected-refusal",
            &json!({"credit": "refused-level"}),
        ),
        entry(
            "hidden",
            "unreachable",
            "service-behaviour",
            &json!({"reason": "no-behaviour-reader", "rationale": "x.rs:1"}),
        ),
        entry(
            "admin-but-storage",
            "observed",
            "admin-authoring",
            &json!({"credit": "storage"}),
        ),
    ];
    let state = |level: &str| split::level_split(&entries, level);
    assert_eq!(state("random").credit_list(), ["admin", "storage"]);
    assert_eq!(state("random").state(), "admin-only");
    assert_eq!(state("custom").credit_list(), ["runtime", "admin"]);
    assert_eq!(state("custom").state(), "runtime");
    assert_eq!(state("alphabetical").state(), "storage-only");
    assert_eq!(state("sideways").credit_list(), ["refusal"]);
    assert_eq!(state("sideways").state(), "refused");
    assert_eq!(state("hidden").state(), "unreachable");
    assert_eq!(state("hidden").unreachable.as_deref(), Some("x.rs:1"));
    assert_eq!(state("admin-but-storage").state(), "storage-only");
    assert_eq!(state("nothing").state(), "missing");
    assert_eq!(state("custom").cases.len(), 2);
}

#[test]
fn a_case_its_suite_lacks_gives_no_credit_and_a_whole_row_record_reaches_every_level() {
    let mut missing = entry("random", "observed", "portal-behaviour", &json!({}));
    missing.class = Some("missing case".into());
    let whole = entry(
        "*",
        "unreachable",
        "service-behaviour",
        &json!({"reason": "no-behaviour-reader", "rationale": "y.rs:2"}),
    );
    let split = split::level_split(&[missing, whole], "random");
    assert!(split.credits.is_empty());
    assert_eq!(split.state(), "unreachable");
}

/// Review round 5: an enum mapped by two rows joined their credits, so a
/// variant one row's cases covered showed as covered for the other row too.
/// Each row is reported on its own.
#[test]
fn each_row_of_one_enum_is_credited_on_its_own() {
    let repo = repository();
    let mut runtime = Split::default();
    runtime.credits.insert(split::RUNTIME);
    let mut admin = Split::default();
    admin.credits.insert(split::ADMIN);
    let splits: BTreeMap<String, Vec<(String, Split)>> = [
        (
            "event.presentation.order".to_string(),
            vec![("random".to_string(), admin.clone())],
        ),
        (
            "event.presentation.types.layout".to_string(),
            vec![("random".to_string(), runtime)],
        ),
    ]
    .into_iter()
    .collect();
    let rows = [
        row(
            "event.presentation",
            "order",
            &["random", "custom", "alphabetical"],
        ),
        row("event.presentation.types", "layout", &["random", "custom"]),
    ];
    let map = json!({"version": 1, "unreachable": []});
    let checked = variants::compare(
        repo.path(),
        "ovcs",
        &schema(),
        &mapping(&map),
        &rows,
        &splits,
    );
    // The second row leaves alphabetical out, so it is undocumented there.
    let problems: Vec<&String> = checked.problems.iter().filter(|p| !reverse(p)).collect();
    assert_eq!(problems.len(), 1, "{problems:?}");
    let entries = checked.document["enums"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    let order = &entries[0];
    assert_eq!(order["enum"], "Order");
    assert_eq!(order["rows"], json!(["event.presentation.order"]));
    assert_eq!(order["variants"][0]["credits"], json!(["admin"]));
    assert_eq!(order["variants"][0]["state"], "admin-only");
    assert_eq!(order["variants"][2]["documented"], true);
    let layout = &entries[1];
    assert_eq!(layout["enum"], "Order");
    assert_eq!(layout["rows"], json!(["event.presentation.types.layout"]));
    assert_eq!(layout["variants"][0]["credits"], json!(["runtime"]));
    assert_eq!(layout["variants"][0]["state"], "runtime");
    assert_eq!(layout["variants"][2]["documented"], false);
    assert_eq!(layout["source"], order["source"]);
}

/// Review round 5: the walk skipped the elements of a tuple, a map
/// flattened into its struct, a struct flattened in as alternatives, and the
/// fields of an enum's struct and newtype variants, so an enum there needed
/// no row and no record.
#[test]
fn the_walk_reaches_tuples_flattened_maps_and_variant_fields() {
    let document = json!({"version": 1,
        "roots": {"event.presentation": {"title": "Presentation", "type": "object",
            "properties": {
                "pair": {"type": "array", "items": [{"type": "string"}, {"$ref": "#/definitions/Mode"}],
                         "maxItems": 2, "minItems": 2},
                "pairs": {"type": ["array", "null"], "items": {"type": "array",
                          "items": [{"$ref": "#/definitions/Mode"}, {"type": "integer"}]}},
                "rule": {"anyOf": [{"$ref": "#/definitions/Rule"}, {"type": "null"}]},
                "tagged": {"$ref": "#/definitions/Tagged"}
            },
            "additionalProperties": {"$ref": "#/definitions/Level"},
            "allOf": [{"$ref": "#/definitions/Extra"}],
            "definitions": {
                "Mode": {"type": "string", "enum": ["on", "off"]},
                "Level": {"type": "string", "enum": ["low", "high"]},
                "Extra": {"type": "object", "properties": {"extra_mode": {"$ref": "#/definitions/Mode"}}},
                "Rule": {"oneOf": [
                    {"type": "string", "enum": ["none"]},
                    {"type": "object", "required": ["limited"], "additionalProperties": false,
                     "properties": {"limited": {"type": "object", "properties": {
                         "level": {"$ref": "#/definitions/Level"}, "count": {"type": "integer"}}}}},
                    {"type": "object", "required": ["fixed"], "additionalProperties": false,
                     "properties": {"fixed": {"$ref": "#/definitions/Mode"}}}
                ]},
                "Tagged": {"oneOf": [
                    {"type": "object", "required": ["kind", "mode"],
                     "properties": {"kind": {"type": "string", "enum": ["a"]}, "mode": {"$ref": "#/definitions/Mode"}}},
                    {"type": "object", "required": ["kind"],
                     "properties": {"kind": {"type": "string", "enum": ["b"]}}}
                ]}
            }}},
        "types": {}});
    let schema = Schema::from_json(&document).unwrap();
    let fields = schema.enum_fields();
    let expected: BTreeMap<String, String> = [
        ("event.presentation.pair[1]", "Mode"),
        ("event.presentation.pairs[0]", "Mode"),
        ("event.presentation.*", "Level"),
        ("event.presentation.extra_mode", "Mode"),
        ("event.presentation.rule", "Rule"),
        ("event.presentation.rule.limited.level", "Level"),
        ("event.presentation.rule.fixed", "Mode"),
        ("event.presentation.tagged.mode", "Mode"),
    ]
    .into_iter()
    .map(|(field, name)| (field.to_string(), name.to_string()))
    .collect();
    // The internal tag `kind` is the variant's name, not a field.
    assert_eq!(fields, expected);
    // A row of a field flattened in maps through it.
    assert_eq!(
        schema.row_shape("event.presentation", "extra_mode"),
        Some(Shape::Enum(Some("Mode".into()), strings(&["on", "off"])))
    );
}
