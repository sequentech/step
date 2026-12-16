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
//! cargo run --locked -p sequent-core --features default_features \
//!     --example battery_enum_schema -- --out FILE

use std::process::ExitCode;

use schemars::{schema::RootSchema, schema_for};
use sequent_core::ballot::{
    AreaPresentation, CandidatePresentation, ContestPresentation,
    ElectionEventLanguageConf, ElectionEventPresentation, ElectionPresentation,
    ElectionStatus, MultiContestEncodingMode, ResultsWebsitePolicy,
    TieBreakingPolicy,
};
use sequent_core::election_config::slates::MobileCandidateLists;
use sequent_core::types::ceremonies::{CountingAlgType, TallyOperation};
use sequent_core::types::tally_sheets::{TallySheetStatus, VotingChannel};
use serde_json::{json, Map, Value};

/// The format of the output; the coverage gate refuses any other.
const VERSION: u64 = 1;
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
    ]
    .into_iter()
    .collect();
    Ok(json!({"version": VERSION, "roots": roots, "types": types}))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let out = match args.as_slice() {
        [flag, path] if flag == "--out" => path.clone(),
        _ => {
            eprintln!("usage: battery_enum_schema --out FILE");
            return ExitCode::from(2);
        }
    };
    let text = match document()
        .and_then(|value| serde_json::to_string_pretty(&value))
    {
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
