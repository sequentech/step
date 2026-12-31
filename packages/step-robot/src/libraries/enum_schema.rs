// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `EnumSchema`: checks that the committed Rust enum schema the coverage gate
//! reads (`scripts/e2e/robot/battery/coverage/rust-enums/<product>.json`) is
//! what sequent-core's `battery_enum_schema` example writes from the
//! checkout's own types. A new variant then reaches the gate's variant check.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value as Json;

use super::process::{self, NotFinished};
use super::py::{self, assertion};
use super::{fixtures, product, scratch};
use crate::exec::Ctx;
use crate::library::{Args, KeywordDef, KwResult, LibraryDef, Scope};
use crate::tools::coverage::{BATTERY, ENUM_SCHEMA_DIR};
use crate::value::Value;

/// The example's name.
pub const NAME: &str = "battery_enum_schema";
const TIMEOUT: Duration = Duration::from_secs(120);
const STDERR_TAIL: usize = 800;
/// Where each product line names the features its battery examples build with.
const FEATURES: &str = "scripts/e2e/robot/battery/common/core-tools.txt";
const DIFFERENCES_SHOWN: usize = 20;

/// The example's path.
///
/// # Errors
/// When it is not built.
fn binary() -> Result<PathBuf, crate::library::Failure> {
    process::executable(&[
        process::env_path("STEP_E2E_BATTERY_ENUM_SCHEMA"),
        process::in_bin_dir(NAME),
        Some(fixtures::repository_root().join(".cache/battery-target/debug/examples").join(NAME)),
    ])
    .ok_or_else(|| {
        assertion(format!(
            "The {NAME} example is not built: from packages/ run cargo build --locked -p sequent-core \
             --features <the line's features in {FEATURES}> --example {NAME}"
        ))
    })
}

/// The JSON paths at which two documents differ, at most `limit` of them.
pub fn differences(path: &str, left: &Json, right: &Json, limit: usize, found: &mut Vec<String>) {
    if found.len() >= limit || left == right {
        return;
    }
    match (left, right) {
        (Json::Object(a), Json::Object(b)) => {
            for key in a.keys().chain(b.keys().filter(|key| !a.contains_key(*key))) {
                let next = format!("{path}/{key}");
                match (a.get(key), b.get(key)) {
                    (Some(x), Some(y)) => differences(&next, x, y, limit, found),
                    (Some(_), None) => found.push(format!("{next}: only in the committed file")),
                    (None, _) => found.push(format!("{next}: only in sequent-core's output")),
                }
                if found.len() >= limit {
                    return;
                }
            }
        }
        (Json::Array(a), Json::Array(b)) => {
            let only = |x: &[Json], y: &[Json]| -> Vec<String> {
                x.iter()
                    .filter(|item| !y.contains(item))
                    .map(py::dumps)
                    .collect()
            };
            found.push(format!(
                "{path}: sequent-core adds [{}] and drops [{}]",
                only(b, a).join(", "),
                only(a, b).join(", ")
            ));
        }
        _ => found.push(format!(
            "{path}: committed {}, sequent-core {}",
            py::head(&py::dumps(left), 120),
            py::head(&py::dumps(right), 120)
        )),
    }
}

fn read_json(path: &Path) -> Result<Json, crate::library::Failure> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| assertion(format!("reading {}: {error}", path.display())))?;
    py::json_loads(&text)
}

fn kw_matches(ctx: &mut Ctx<'_>, _args: &Args) -> KwResult {
    let product = product::product()?;
    let relative = format!("{BATTERY}/{ENUM_SCHEMA_DIR}/{product}.json");
    let committed = read_json(&fixtures::repository_root().join(&relative))?;
    let root = scratch::run_root().map_err(|e| assertion(format!("{e:#}")))?;
    let directory = tempfile::Builder::new()
        .prefix("enum-schema-")
        .tempdir_in(root)
        .map_err(|e| assertion(format!("creating a directory for {NAME}: {e}")))?;
    let out = directory.path().join("schema.json");
    let program = binary()?;
    // The checkout's sequent-core sources: the example fails when one of
    // their JsonSchema enums is neither in the schema nor set aside.
    let sources = fixtures::repository_root().join("packages/sequent-core/src");
    let args = vec![
        "--out".to_string(),
        out.to_string_lossy().into_owned(),
        "--sources".to_string(),
        sources.to_string_lossy().into_owned(),
    ];
    let finished = match process::run(ctx, &program, &args, TIMEOUT, None, &[]) {
        Ok(finished) => finished,
        Err(NotFinished::TimedOut(_)) => {
            ctx.check_timeout()?;
            return Err(assertion(format!(
                "{NAME} did not finish in {}s",
                TIMEOUT.as_secs()
            )));
        }
        Err(NotFinished::Spawn(error)) => {
            return Err(assertion(format!("{NAME} could not start: {error}")))
        }
    };
    if finished.code != 0 {
        return Err(assertion(format!(
            "{NAME} exited {}: {}",
            finished.code,
            py::tail(&finished.stderr, STDERR_TAIL)
        )));
    }
    let generated = read_json(&out)?;
    let mut found = Vec::new();
    differences("", &committed, &generated, DIFFERENCES_SHOWN, &mut found);
    if !found.is_empty() {
        return Err(assertion(format!(
            "{relative} is not what sequent-core's types give; regenerate it from packages/ with \
             cargo run --locked -p sequent-core --features <the line's features in {FEATURES}> --example {NAME} -- --out ../{relative}\n{}",
            found.join("\n")
        )));
    }
    let count = |key: &str| {
        committed
            .get(key)
            .and_then(Json::as_object)
            .map_or(0, |m| m.len())
    };
    ctx.info(format!(
        "{relative} matches sequent-core: {} roots and {} types.",
        count("roots"),
        count("types")
    ));
    Ok(Value::None)
}

/// The library definition.
pub fn library() -> LibraryDef {
    LibraryDef {
        name: "EnumSchema".into(),
        scope: Scope::Global,
        create: crate::library::no_state,
        keywords: vec![KeywordDef::native(
            "the committed Rust enum schema matches sequent-core's types",
            &[],
            kw_matches,
        )],
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use serde_json::json;

    use super::*;

    #[test]
    fn differences_name_each_path_once() {
        let committed =
            json!({"roots": {"a": {"enum": ["x", "y"]}}, "types": {"T": 1}, "gone": true});
        let generated =
            json!({"roots": {"a": {"enum": ["x", "y", "z"]}}, "types": {"T": 1}, "new": 2});
        let mut found = Vec::new();
        differences("", &committed, &generated, 10, &mut found);
        assert_eq!(found.len(), 3, "{found:?}");
        assert_eq!(
            found[0],
            "/roots/a/enum: sequent-core adds [\"z\"] and drops []"
        );
        assert_eq!(found[1], "/gone: only in the committed file");
        assert_eq!(found[2], "/new: only in sequent-core's output");
        let mut none = Vec::new();
        differences("", &committed, &committed, 10, &mut none);
        assert!(none.is_empty());
    }
}
