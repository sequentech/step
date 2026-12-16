// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Offline checks of what the browser libraries read from the checkout: the
//! classes they select and the Hasura columns they query. The checkout's
//! product is `scripts/e2e/product`, not `STEP_E2E_PRODUCT`: the source on
//! disk is that product's.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use regex::Regex;

use super::fixtures::repository_root;

/// This crate's source file `path`, without its unit tests.
fn library_source(path: &str) -> String {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join(path);
    let text = std::fs::read_to_string(&file)
        .unwrap_or_else(|error| panic!("{}: {error}", file.display()));
    match text.find("\n#[cfg(test)]\nmod ") {
        Some(end) => text[..end].to_string(),
        None => text,
    }
}

/// The product `scripts/e2e/product` of the checkout names.
fn checkout() -> String {
    let path = repository_root().join("scripts/e2e/product");
    std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        .trim()
        .to_string()
}

fn is_word(character: char) -> bool {
    character.is_alphanumeric() || character == '_' || character == '-'
}

/// Whether `name` occurs in `text` with no word character or `-` on either side.
fn has_whole(text: &str, name: &str) -> bool {
    text.match_indices(name).any(|(start, _)| {
        let before = text[..start].chars().next_back();
        let after = text[start + name.len()..].chars().next();
        !before.is_some_and(is_word) && !after.is_some_and(is_word)
    })
}

/// Ported from `test_selectors.py`. Each Python library's selectors now live in its port.
mod selectors {
    use super::*;
    use crate::libraries::{ballot_layout, portal_voter};
    use crate::test_support::in_child;

    /// The Rust ports of `PortalVoter.py`, `BallotLayout.py`, `BallotBehaviour.py` and
    /// `browser_session.py`.
    const LIBRARIES: [&str; 4] = [
        "libraries/portal_voter.rs",
        "libraries/ballot_layout.rs",
        "libraries/ballot_behaviour.rs",
        "browser/session.rs",
    ];
    /// Classes a library names only to report a page, never to act or assert:
    /// Keycloak and PatternFly error boxes of other theme versions.
    const DIAGNOSTIC_ONLY: [&str; 4] = [
        "kc-feedback-text",
        "pf-c-alert__title",
        "pf-v5-c-alert__title",
        "alert-error",
    ];

    fn ui_sources() -> [PathBuf; 3] {
        let root = repository_root();
        [
            root.join("packages/voting-portal/src"),
            root.join("packages/ui-essentials/src"),
            root.join("packages/keycloak-extensions/sequent-theme/src/main/resources/theme"),
        ]
    }

    /// `.name` in a selector string: a class. Ids (#x), attributes and pseudo-classes are not read.
    fn classes_in(literal: &str) -> Vec<String> {
        let class = Regex::new(r"^\.([a-z][a-z0-9_]*-[a-z0-9_-]*[a-z0-9])").unwrap();
        let mut found = Vec::new();
        let mut from = 0;
        while let Some(offset) = literal[from..].find('.') {
            let start = from + offset;
            let preceded = literal[..start].chars().next_back().is_some_and(is_word);
            match class.captures(&literal[start..]).filter(|_| !preceded) {
                Some(name) => {
                    found.push(name[1].to_string());
                    from = start + name[0].len();
                }
                None => from = start + 1,
            }
        }
        found
    }

    /// Classes in the string literals of a source that look like CSS selectors.
    pub(super) fn selector_classes(source: &str) -> BTreeSet<String> {
        let string = Regex::new(r#""((?:[^"\\\n]|\\.)*)""#).unwrap();
        let prose_class = Regex::new(r"\.[a-z]+-[a-z]").unwrap();
        let mut found = BTreeSet::new();
        for literal in string.captures_iter(source) {
            let literal = &literal[1];
            let opening = literal.trim_start();
            if literal.trim().contains(' ')
                && ![".", "#", "input", "["]
                    .iter()
                    .any(|start| opening.starts_with(start))
                && !prose_class.is_match(literal)
            {
                continue;
            }
            found.extend(classes_in(literal));
        }
        found
    }

    /// The selectors only one product renders, by product (`BY_PRODUCT`).
    fn by_product(ovcs: bool) -> [String; 2] {
        [
            portal_voter::dialog_paper_for("unfilled", ovcs).unwrap(),
            ballot_layout::slate_applied_for(ovcs).to_string(),
        ]
    }

    /// The initialiser of every `const NAME: &str` item of a source.
    fn constants(source: &str) -> Vec<&str> {
        let item = Regex::new(r"(?ms)^\s*(?:pub(?:\([a-z]+\))? )?const [A-Z0-9_]+: &str =(.*?);$")
            .unwrap();
        item.captures_iter(source)
            .map(|found| found.get(1).unwrap().as_str())
            .collect()
    }

    /// Classes only another product's `BY_PRODUCT` selectors name: not this
    /// product's, and not in a library's other selector constants.
    pub(super) fn other_product_classes() -> BTreeSet<String> {
        let ovcs = checkout() == "ovcs";
        let quoted = |css: &str| selector_classes(&format!("\"{css}\""));
        let mut mine: BTreeSet<String> = by_product(ovcs)
            .iter()
            .flat_map(|css| quoted(css))
            .collect();
        let theirs: BTreeSet<String> = by_product(!ovcs)
            .iter()
            .flat_map(|css| quoted(css))
            .collect();
        for name in LIBRARIES {
            for value in constants(&library_source(name)) {
                mine.extend(selector_classes(value));
            }
        }
        theirs.difference(&mine).cloned().collect()
    }

    fn collect(directory: &Path, text: &mut String) {
        let Ok(entries) = std::fs::read_dir(directory) else {
            return;
        };
        let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
        paths.sort();
        for path in paths {
            if path.is_dir() {
                collect(&path, text);
                continue;
            }
            let name = path.file_name().unwrap().to_string_lossy();
            let suffix = path.extension().map(|s| s.to_string_lossy().into_owned());
            if matches!(suffix.as_deref(), Some("tsx" | "ts" | "ftl" | "js"))
                && !name.contains(".test.")
                && !name.contains(".stories.")
            {
                text.push_str(&String::from_utf8_lossy(&std::fs::read(&path).unwrap()));
                text.push('\n');
            }
        }
    }

    fn rendered_classes() -> String {
        let mut text = String::new();
        for base in ui_sources() {
            collect(&base, &mut text);
        }
        text
    }

    #[test]
    fn every_selected_class_is_rendered_by_the_checkouts_voter_screens() {
        let rendered = rendered_classes();
        let mut skipped = other_product_classes();
        skipped.extend(DIAGNOSTIC_ONLY.iter().map(|name| (*name).to_string()));
        let mut missing = Vec::new();
        for name in LIBRARIES {
            for css in selector_classes(&library_source(name)).difference(&skipped) {
                if !has_whole(&rendered, css) {
                    missing.push(format!("{name}: .{css}"));
                }
            }
        }
        assert_eq!(missing, Vec::<String>::new());
    }

    #[test]
    fn a_class_from_another_release_is_caught() {
        let foreign = if checkout() == "ovcs" {
            "slate-dialog-paper"
        } else {
            "slate-apply-status"
        };
        let source = format!("pub const PAPER: &str = \".unfilled-contests-dialog .{foreign}\";");
        assert_eq!(
            selector_classes(&source),
            ["unfilled-contests-dialog", foreign]
                .map(String::from)
                .into()
        );
        assert!(!has_whole(&rendered_classes(), foreign));
        assert!(other_product_classes().contains(foreign));
    }

    fn unfilled_dialog_source() -> String {
        let path = repository_root().join(
            "packages/voting-portal/src/components/UnfilledContestsDialog/UnfilledContestsDialog.tsx",
        );
        std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
    }

    #[test]
    fn the_unfilled_positions_dialog_is_the_shared_dialog_on_ovcs() {
        if checkout() == "ovcs" {
            let source = unfilled_dialog_source();
            assert!(source.contains("styled(Dialog)"));
            assert!(source.contains("className=\"unfilled-contests-dialog\""));
        }
        let env = [("STEP_E2E_PRODUCT", std::ffi::OsStr::new("ovcs"))];
        if !in_child(
            module_path!(),
            "the_unfilled_positions_dialog_is_the_shared_dialog_on_ovcs",
            &env,
        ) {
            return;
        }
        assert_eq!(
            portal_voter::dialog_paper("unfilled").unwrap(),
            ".unfilled-contests-dialog .dialog-paper"
        );
        assert_eq!(
            portal_voter::dialog_paper("confirm").unwrap(),
            ".confirm-cast-ballot-dialog .dialog-paper"
        );
    }

    #[test]
    fn the_unfilled_positions_dialog_is_a_slate_dialog_on_release() {
        if checkout() == "release-10.1" {
            assert!(unfilled_dialog_source().contains("<SlateDialog"));
        }
        let env = [("STEP_E2E_PRODUCT", std::ffi::OsStr::new("release-10.1"))];
        if !in_child(
            module_path!(),
            "the_unfilled_positions_dialog_is_a_slate_dialog_on_release",
            &env,
        ) {
            return;
        }
        assert_eq!(
            portal_voter::dialog_paper("unfilled").unwrap(),
            ".unfilled-contests-dialog .slate-dialog-paper"
        );
        assert_eq!(
            portal_voter::dialog_paper("confirm").unwrap(),
            ".confirm-cast-ballot-dialog .dialog-paper"
        );
    }
}

/// Ported from `test_schema_shape.py`: every table column the portal libraries
/// read exists in the repo's Hasura metadata.
mod schema_shape {
    use super::*;
    use crate::libraries::battery_election::KINDS;

    /// The Rust ports of `BallotBehaviour.py`, `BallotLayout.py`, `PortalVoter.py`
    /// and `shared_events.py`.
    const LIBRARIES: [&str; 4] = [
        "libraries/ballot_behaviour.rs",
        "libraries/ballot_layout.rs",
        "libraries/portal_voter.rs",
        "libraries/shared_events.rs",
    ];

    fn columns(table: &str) -> BTreeSet<String> {
        let path = repository_root()
            .join("hasura/metadata/databases/backend-db/tables")
            .join(format!("{table}.yaml"));
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        let column = Regex::new(r"(?m)^\s*- ([a-z_][a-z0-9_]*)\s*$").unwrap();
        column
            .captures_iter(&text)
            .map(|found| found[1].to_string())
            .collect()
    }

    fn table_of(kind: &str) -> &'static str {
        KINDS
            .iter()
            .find(|(known, _, _)| *known == kind)
            .unwrap_or_else(|| panic!("KeyError: {kind:?}"))
            .2
    }

    /// (table, column) pairs read by the GraphQL selections and `stored_rows` calls in `source`.
    fn reads(source: &str) -> Vec<(String, String)> {
        // `rows: sequent_backend_x(where: {...}) { a b c }` in a GraphQL string.
        let query =
            Regex::new(r"(sequent_backend_[a-z_]+)\s*\((?:[^()]|\([^()]*\))*\)\s*\{([^{}]*)\}")
                .unwrap();
        let stored_rows =
            Regex::new(r#"stored_rows\(\s*"([a-z_]+)"\s*,\s*"([^"]+)"\s*\)"#).unwrap();
        let mut found = Vec::new();
        for selection in query.captures_iter(source) {
            for field in selection[2].split_whitespace() {
                found.push((selection[1].to_string(), field.to_string()));
            }
        }
        for call in stored_rows.captures_iter(source) {
            for field in call[2].split_whitespace() {
                found.push((table_of(&call[1]).to_string(), field.to_string()));
            }
        }
        found
    }

    #[test]
    fn every_column_the_portal_libraries_read_is_in_the_hasura_metadata() {
        let mut missing = Vec::new();
        let mut count = 0;
        for name in LIBRARIES {
            for (table, column) in reads(&library_source(name)) {
                count += 1;
                if !columns(&table).contains(&column) {
                    missing.push(format!("{name}: {table}.{column}"));
                }
            }
        }
        assert!(count > 5, "{count}");
        assert_eq!(missing, Vec::<String>::new());
    }

    #[test]
    fn a_name_column_on_the_election_table_is_caught() {
        assert!(!columns("sequent_backend_election").contains("name"));
        let source = r#"self.election.stored_rows("election", "id name presentation")"#;
        let bad: Vec<_> = reads(source)
            .into_iter()
            .filter(|(table, column)| !columns(table).contains(column))
            .collect();
        assert_eq!(
            bad,
            [("sequent_backend_election".to_string(), "name".to_string())]
        );
    }

    #[test]
    fn the_cast_vote_query_is_read() {
        let source = r#""""rows: sequent_backend_cast_vote(where: {tenant_id: {_eq: $tenant}}) { election_id ballot_id }""""#;
        assert_eq!(
            reads(source),
            [
                ("sequent_backend_cast_vote", "election_id"),
                ("sequent_backend_cast_vote", "ballot_id")
            ]
            .map(|(table, column)| (table.to_string(), column.to_string()))
        );
    }
}

/// Ported from `test_shared_fixtures.py`: the shared events of the browser
/// suites pass the OVCS ballot-style checks before any stack.
///
/// Each `The <name> event` keyword runs offline on a fresh synthetic event, and
/// the document is published with the sequent-core example `battery_rules
/// publish`, which builds every election's ballot style through
/// `create_ballot_style` and so runs the slate checks import runs
/// (sequent-core election_config/slates/election.rs:251-267, ballot_style.rs:194-203).
/// Skipped, as in Python, when `battery_rules` is not built.
mod shared_fixtures {
    use std::collections::BTreeMap;
    use std::rc::Rc;

    use serde_json::Value as Json;

    use super::*;
    use crate::exec::{Ctx, RunOptions, Runner};
    use crate::libraries::battery_election::BatteryElection;
    use crate::libraries::election_rules;
    use crate::library::{no_state, Args, Failure, KeywordDef, KwResult, LibraryDef, Scope};
    use crate::output::Status;
    use crate::registry::Registry;
    use crate::value::Value;

    const EVENTS: [(&str, [&str; 3]); 2] = [
        (
            "ballot-behaviour.robot",
            ["blank-policies", "invalid-policies", "rank-policies"],
        ),
        (
            "ballot-layout.robot",
            ["contest-looks", "orders-and-languages", "slates"],
        ),
    ];

    fn portal() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/e2e/robot/battery/portal")
    }

    fn save_the_event_document_to(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
        let path = args.string("path")?;
        let document = ctx
            .with_library::<BatteryElection, _>("BatteryElection", |election, _| {
                election.document.clone()
            })?;
        std::fs::write(&path, document.to_string())
            .map_err(|error| Failure::fail(format!("{path}: {error}")))?;
        Ok(Value::None)
    }

    fn saver() -> LibraryDef {
        LibraryDef {
            name: "Saver".into(),
            scope: Scope::Global,
            create: no_state,
            keywords: vec![KeywordDef::native(
                "Save the event document to",
                &["path"],
                save_the_event_document_to,
            )],
        }
    }

    /// Runs every shared-event keyword offline; returns {event name: document path}.
    fn build_documents(directory: &Path) -> BTreeMap<String, PathBuf> {
        let portal = portal();
        let mut paths = BTreeMap::new();
        for (suite, events) in EVENTS {
            let text = std::fs::read_to_string(portal.join(suite)).unwrap();
            let stem = suite.split('.').next().unwrap();
            let keywords = &text[text.find("*** Keywords ***").unwrap()..];
            std::fs::write(
                directory.join(format!("{stem}.resource")),
                format!(
                    "*** Settings ***\nResource    {portal}/voter-review.resource\n\
                     Resource    {portal}/shared-events.resource\nLibrary    BallotLayout\n\
                     Library    BallotBehaviour\nLibrary    Saver\n\n{keywords}",
                    portal = portal.display()
                ),
            )
            .unwrap();
            let mut cases = String::new();
            for event in events {
                let path = directory.join(format!("{event}.json"));
                cases.push_str(&format!(
                    "{event}\n    A synthetic election event with 1 eligible voters\n    \
                     The event realm asks voters for a plain password\n    The {event} event\n    \
                     Save the event document to    {}\n",
                    path.display()
                ));
                paths.insert(event.to_string(), path);
            }
            let robot = directory.join(format!("{stem}.robot"));
            std::fs::write(
                &robot,
                format!(
                    "*** Settings ***\nResource    {stem}.resource\n\n*** Test Cases ***\n{cases}"
                ),
            )
            .unwrap();
            let mut native = crate::libraries::all();
            native.push(saver());
            let registry = Rc::new(Registry::standard(native));
            let mut errors = crate::suite::BuildErrors::default();
            let mut root = crate::suite::build(std::slice::from_ref(&robot), None, &mut errors)
                .expect("the suite builds");
            let mut runner = Runner::new(
                registry,
                RunOptions {
                    dry_run: false,
                    variables: Vec::new(),
                    metadata: Vec::new(),
                    output_dir: directory.to_path_buf(),
                    output_file: None,
                    require_ported: false,
                    verbose_console: false,
                },
            );
            let result = runner.run(&mut root);
            let failed: Vec<String> = result
                .tests
                .iter()
                .filter(|test| test.status != Status::Pass)
                .map(|test| format!("{}: {}", test.name, test.message))
                .collect();
            assert!(
                failed.is_empty(),
                "shared event(s) of {suite} could not be authored offline: {failed:?}"
            );
        }
        paths
    }

    fn publish(runner: &Path, path: &Path, directory: &Path) -> Json {
        let stem = path.file_stem().unwrap().to_string_lossy();
        let out = directory.join(format!("{stem}.out"));
        let _ = std::process::Command::new(runner)
            .arg("--out")
            .arg(&out)
            .arg("publish")
            .arg(path)
            .output()
            .expect("running battery_rules");
        let text = std::fs::read_to_string(&out)
            .unwrap_or_else(|error| panic!("{}: {error}", out.display()));
        let document: Json = serde_json::from_str(&text).unwrap();
        assert_eq!(
            document.get("ok"),
            Some(&Json::Bool(true)),
            "battery_rules publish failed for {stem}: {}",
            &text[..text.len().min(500)]
        );
        document["result"].clone()
    }

    fn runner() -> Option<PathBuf> {
        match election_rules::runner() {
            Ok(path) => Some(path),
            Err(missing) => {
                eprintln!("skipped: {}", missing.message);
                None
            }
        }
    }

    fn document(path: &Path) -> Json {
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    #[test]
    fn every_shared_event_publishes_a_ballot_style_per_election() {
        let Some(runner) = runner() else { return };
        let directory = tempfile::tempdir().unwrap();
        for (event, path) in build_documents(directory.path()) {
            let elections = document(&path)["elections"].as_array().unwrap().len();
            let result = publish(&runner, &path, directory.path());
            assert!(
                result.get("refused").is_none(),
                "{event}: {}",
                result["refused"]
            );
            assert_eq!(
                result["styles"].as_array().map(Vec::len),
                Some(elections),
                "{event}"
            );
        }
    }

    #[test]
    fn a_slate_without_a_name_in_the_default_language_is_refused() {
        let Some(runner) = runner() else { return };
        let directory = tempfile::tempdir().unwrap();
        let paths = build_documents(directory.path());
        let mut slates = document(&paths["slates"]);
        let named: Vec<&mut Json> = slates["elections"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .filter(|election| election["presentation"]["i18n"]["en"]["name"] == "Slate names")
            .collect();
        let [election] = <[&mut Json; 1]>::try_from(named).expect("one election named Slate names");
        election["presentation"]["language_conf"]["default_language_code"] = Json::from("en");
        let refused = directory.path().join("slates-default-en.json");
        std::fs::write(&refused, slates.to_string()).unwrap();
        let result = publish(&runner, &refused, directory.path());
        assert!(
            result
                .get("refused")
                .and_then(Json::as_str)
                .unwrap_or_default()
                .contains("slate 'green' has no name in the election's default language 'en'"),
            "{result}"
        );
    }
}
