// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The JSON Schema of the configuration types the Robot battery's coverage
//! gate checks the field index against (`scripts/e2e/robot/battery/coverage`).
//!
//! `roots` holds the schema of each presentation or status struct, under the
//! field-index scope it is stored at; `types` holds the enums whose field is
//! stored as text or in a struct without a schema, which the gate maps by
//! name. Descriptions and defaults are left out, so a doc comment does not
//! change the file. `step-robot coverage` reads the committed copy,
//! `scripts/e2e/robot/battery/coverage/rust-enums/<product>.json`; the core
//! lane checks that it matches this output.
//!
//! A new enum cannot be missed: every `JsonSchema` enum declared under
//! sequent-core's sources (`--sources`, this crate's `src` by default) must
//! be a definition reachable from a root, a type, or listed in
//! [`NOT_CONFIGURATION`] with the reason; otherwise the example names it and
//! fails, and the coverage gate then asks a field-index row to map it.
//!
//! cargo run --locked -p sequent-core --features default_features \
//!     --example battery_enum_schema -- --out FILE [--sources DIR]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use schemars::{schema::RootSchema, schema_for};
use sequent_core::ballot::LifecycleWindow;
use sequent_core::ballot::{
    AreaPresentation, CandidatePresentation, ContestPresentation,
    ElectionEventLanguageConf, ElectionEventPresentation, ElectionPresentation,
    ElectionStatus, MultiContestEncodingMode, ResultsWebsitePolicy,
    TieBreakingPolicy,
};
use sequent_core::election_config::slates::MobileCandidateLists;
use sequent_core::types::ceremonies::{
    AutomaticRecountPolicy, CountingAlgType, TallyOperation,
};
use sequent_core::types::keycloak::{
    CredentialFieldPosition, CredentialInputPolicy, LoginValidationPolicy,
};
use sequent_core::types::tally_sheets::{TallySheetStatus, VotingChannel};
use serde_json::{json, Map, Value};

/// The format of the output; the coverage gate refuses any other.
const VERSION: u64 = 1;
/// `JsonSchema` enums of sequent-core that are not election configuration,
/// each with what it is instead.
const NOT_CONFIGURATION: [(&str, &str); 10] = [
    ("ContestState", "a decoded contest's state while interpreting a plaintext"),
    ("InvalidPlaintextErrorType", "a decoding error of a ballot"),
    ("PreferencialOrderErrorType", "a decoding error of a ranked ballot"),
    ("BallotError", "an error the wasm bindings return"),
    ("TasksExecutionStatus", "the state of a background task"),
    ("TallyExecutionStatus", "the state of a tally session"),
    ("TallyRunReason", "why a tally session ran"),
    ("TallyType", "the kind of tally an administrator starts, a request parameter"),
    ("TieBreakingMethod", "how a recorded tie was resolved, a tally result"),
    (
        "VotingStatusChannel",
        "the channel an open or close request changes (services/authorization.rs)",
    ),
];

/// Keys that carry prose or defaults, not the shape of a value.
const PROSE: [&str; 3] = ["description", "default", "examples"];

fn without_prose(value: Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.into_iter()
                .filter(|(key, _)| !PROSE.contains(&key.as_str()))
                .map(|(key, value)| (key, without_prose(value)))
                .collect(),
        ),
        Value::Array(items) => {
            Value::Array(items.into_iter().map(without_prose).collect())
        }
        other => other,
    }
}

fn entry(
    name: &str,
    schema: RootSchema,
) -> serde_json::Result<(String, Value)> {
    Ok((
        name.to_string(),
        without_prose(serde_json::to_value(schema)?),
    ))
}

fn document() -> serde_json::Result<Value> {
    let roots: Map<String, Value> = [
        entry("event.presentation", schema_for!(ElectionEventPresentation))?,
        entry(
            "event.presentation.results_website",
            schema_for!(ResultsWebsitePolicy),
        )?,
        entry(
            "presentation.language_conf",
            schema_for!(ElectionEventLanguageConf),
        )?,
        entry("election.presentation", schema_for!(ElectionPresentation))?,
        entry("election.status", schema_for!(ElectionStatus))?,
        entry("contest.presentation", schema_for!(ContestPresentation))?,
        entry("candidate.presentation", schema_for!(CandidatePresentation))?,
        entry("area.presentation", schema_for!(AreaPresentation))?,
    ]
    .into_iter()
    .collect();
    let types: Map<String, Value> = [
        entry("CountingAlgType", schema_for!(CountingAlgType))?,
        entry("TallyOperation", schema_for!(TallyOperation))?,
        entry("TallySheetStatus", schema_for!(TallySheetStatus))?,
        entry("VotingChannel", schema_for!(VotingChannel))?,
        entry("TieBreakingPolicy", schema_for!(TieBreakingPolicy))?,
        entry(
            "MultiContestEncodingMode",
            schema_for!(MultiContestEncodingMode),
        )?,
        entry("MobileCandidateLists", schema_for!(MobileCandidateLists))?,
        // Read from the event presentation as text (ElectionEvent::
        // automatic_recount_policy, src/types/hasura/core.rs).
        entry(
            "AutomaticRecountPolicy",
            schema_for!(AutomaticRecountPolicy),
        )?,
        // Keycloak realm attributes (services/keycloak/realm_attributes.rs).
        entry("CredentialInputPolicy", schema_for!(CredentialInputPolicy))?,
        entry(
            "CredentialFieldPosition",
            schema_for!(CredentialFieldPosition),
        )?,
        entry("LoginValidationPolicy", schema_for!(LoginValidationPolicy))?,
        // Keys of ElectionStatus::lifecycle_windows, which a schema gives
        // no definition.
        entry("LifecycleWindow", schema_for!(LifecycleWindow))?,
    ]
    .into_iter()
    .collect();
    Ok(json!({"version": VERSION, "roots": roots, "types": types}))
}

/// The names a document defines: its roots' and types' definitions and
/// titles, and the types' own names.
fn defined(document: &Value) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for section in ["roots", "types"] {
        for (name, schema) in
            document[section].as_object().into_iter().flatten()
        {
            if section == "types" {
                names.insert(name.clone());
            }
            if let Some(title) = schema["title"].as_str() {
                names.insert(title.to_string());
            }
            names.extend(
                schema["definitions"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .map(|(inner, _)| inner.clone()),
            );
        }
    }
    names
}

fn rust_files(dir: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, found);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.push(path);
        }
    }
}

/// The `JsonSchema` enums declared in `text`: a `pub enum` whose attributes
/// (the lines above it, back to the end of the previous item) derive
/// `JsonSchema`.
fn schema_enums(text: &str) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    let mut found = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let Some(rest) = line.trim_start().strip_prefix("pub enum ") else {
            continue;
        };
        let derives = lines[..index]
            .iter()
            .rev()
            .map(|above| above.trim())
            .take_while(|above| {
                !above.is_empty()
                    && !above.ends_with('}')
                    && !above.ends_with(';')
            })
            .any(|above| above.contains("JsonSchema"));
        if derives {
            found.push(
                rest.chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_')
                    .collect(),
            );
        }
    }
    found
}

/// The `JsonSchema` enums under `sources` that the document neither
/// defines nor sets aside, with the file of each.
fn unlisted(document: &Value, sources: &Path) -> Result<Vec<String>, String> {
    let mut files = Vec::new();
    rust_files(sources, &mut files);
    if files.is_empty() {
        return Err(format!(
            "no Rust source under {}; pass --sources <sequent-core>/src",
            sources.display()
        ));
    }
    files.sort();
    let known = defined(document);
    let mut missing = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file)
            .map_err(|error| format!("reading {}: {error}", file.display()))?;
        for name in schema_enums(&text) {
            let set_aside =
                NOT_CONFIGURATION.iter().any(|(other, _)| *other == name);
            if !known.contains(&name) && !set_aside {
                missing.push(format!("{name} ({})", file.display()));
            }
        }
    }
    Ok(missing)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let default_sources = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .display()
        .to_string();
    let (out, sources) = match args.as_slice() {
        [flag, path] if flag == "--out" => (path.clone(), default_sources),
        [flag, path, other, dir] if flag == "--out" && other == "--sources" => {
            (path.clone(), dir.clone())
        }
        _ => {
            eprintln!("usage: battery_enum_schema --out FILE [--sources DIR]");
            return ExitCode::from(2);
        }
    };
    let document = match document() {
        Ok(document) => document,
        Err(error) => {
            eprintln!("battery_enum_schema: {error}");
            return ExitCode::FAILURE;
        }
    };
    match unlisted(&document, Path::new(&sources)) {
        Ok(missing) if missing.is_empty() => {}
        Ok(missing) => {
            eprintln!(
                "battery_enum_schema: JsonSchema enums that are neither reachable from a root, \
                 a type, nor set aside as not configuration (add each to the types, or to \
                 NOT_CONFIGURATION with what it is):\n  {}",
                missing.join("\n  ")
            );
            return ExitCode::FAILURE;
        }
        Err(error) => {
            eprintln!("battery_enum_schema: {error}");
            return ExitCode::FAILURE;
        }
    }
    let text = match serde_json::to_string_pretty(&document) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("battery_enum_schema: {error}");
            return ExitCode::FAILURE;
        }
    };
    match std::fs::write(&out, format!("{text}\n")) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("battery_enum_schema: writing {out}: {error}");
            ExitCode::FAILURE
        }
    }
}
