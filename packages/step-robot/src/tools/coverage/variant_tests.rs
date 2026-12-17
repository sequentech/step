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
        "pub enum Order { Random, Custom, Alphabetical }\npub enum Algorithm {}\n// note and counting_algorithm are free text\n",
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
        "pub enum Order {}\npub enum Algorithm {}\n// layout is never read\nline\nline\nline\nline\nline\nline\n// receipts policy: only-here\n",
    )
    .unwrap();
    let recorded = json!({"version": 1, "unindexed": [
        {"field": "event.presentation.receipts.policy", "enum": "event.presentation.receipts.policy",
         "rationale": "Not configured by events (packages/sequent-core/src/types.rs `receipts policy: only-here`)."},
        {"field": "event.presentation.types.layout", "enum": "Order",
         "rationale": "Never read (packages/sequent-core/src/types.rs `layout is never read`)."},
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
            .any(|p| p.contains("never mention alphabetical")),
        "{:?}",
        far.problems
    );
    // The line itself, or three lines around it.
    assert!(compare(repo.path(), &cite("Alphabetical, // never"), &rows)
        .problems
        .is_empty());
    assert!(compare(repo.path(), &cite("line 12"), &rows)
        .problems
        .is_empty());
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
            .any(|p| p.contains("never mention alphabetical as a whole word")),
        "{:?}",
        checked.problems
    );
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
    let quoted =
        cite("No writer sets it (packages/sequent-core/src/long.rs `Alphabetical, // never`).");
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
    let narrowed = cite(
        "No writer (packages/sequent-core/src/long.rs `impl Order {` > `Alphabetical, // never`).",
    );
    assert!(problems(&narrowed).is_empty(), "{:?}", problems(&narrowed));
    let missing = cite("No writer (packages/sequent-core/src/long.rs `impl Order {` > `Custom`).");
    assert!(
        problems(&missing)
            .iter()
            .any(|p| p.contains("`Custom` after `impl Order {`")),
        "{:?}",
        problems(&missing)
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
         "rationale": "No writer sets it (packages/sequent-core/src/types.rs `pub enum Order`)."}]});
    let checked = compare(repo.path(), &recorded, &rows);
    assert!(checked.problems.is_empty(), "{:?}", checked.problems);
    let variant = &checked.document["enums"][0]["variants"][2];
    assert_eq!(variant["state"], "unreachable");
    assert_eq!(
        variant["rationale"],
        "No writer sets it (packages/sequent-core/src/types.rs `pub enum Order`)."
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
        "no_enum": [{"row": "event.presentation.note", "rationale": "free text (packages/sequent-core/src/types.rs `note and counting_algorithm`)"}]});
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

#[test]
fn an_enum_of_two_rows_joins_their_credits() {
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
    let order = &checked.document["enums"][0];
    assert_eq!(order["rows"].as_array().unwrap().len(), 2);
    assert_eq!(order["variants"][0]["credits"], json!(["runtime", "admin"]));
    assert_eq!(order["variants"][0]["state"], "runtime");
    assert_eq!(order["variants"][2]["documented"], false);
}
