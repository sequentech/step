// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The libraries the test data can import: native Rust libraries, plus the
//! catalogue of keyword signatures.
//!
//! `pending.json` is the frozen signature contract of the battery's keywords,
//! taken from the Python libraries step-robot replaced (they are gone). Every
//! native keyword must match a signature there. A keyword without a native
//! implementation resolves in a dry run and fails with a clear message when
//! run; `--require-ported` refuses it.

pub use robot_rust::registry::Registry;
use serde::Deserialize;

use crate::library::{no_state, ArgSpec, Implementation, KeywordDef, LibraryDef, Scope};
use crate::names::Embedded;

/// The frozen keyword signatures, taken from the replaced Python libraries.
const PENDING: &str = include_str!("../pending.json");

#[derive(Deserialize)]
struct PendingLibrary {
    name: String,
    scope: String,
    keywords: Vec<PendingKeyword>,
}

#[derive(Deserialize)]
struct PendingKeyword {
    name: String,
    args: Vec<String>,
    #[serde(default)]
    doc: String,
}

/// The standard libraries, the native STEP libraries and the pending catalogue.
///
/// # Panics
/// When `pending.json` is malformed: a build-time bug.
#[allow(clippy::panic)]
pub fn standard(native: Vec<LibraryDef>) -> Registry {
    let mut registry = Registry::standard(Vec::new());
    let pending: Vec<PendingLibrary> =
        serde_json::from_str(PENDING).unwrap_or_else(|error| panic!("pending.json: {error}"));
    for library in pending {
        let scope = match library.scope.as_str() {
            "SUITE" => Scope::Suite,
            "GLOBAL" => Scope::Global,
            _ => Scope::Test,
        };
        let keywords = library
            .keywords
            .into_iter()
            .map(|keyword| KeywordDef {
                embedded: Embedded::parse(&keyword.name).ok().flatten(),
                name: keyword.name,
                args: ArgSpec::parse(&keyword.args),
                doc: keyword.doc,
                implementation: Implementation::Pending,
            })
            .collect();
        registry.merge(LibraryDef {
            name: library.name,
            scope,
            create: no_state,
            keywords,
        });
    }

    for library in native {
        registry.merge(library);
    }
    registry
}

#[cfg(test)]
mod native_tests {
    use super::*;
    use crate::names::normalize;

    /// Every native keyword matches a catalogued signature of the same name and arguments,
    /// so a typo cannot leave a catalogued keyword pending and the native one unused.
    #[test]
    fn native_keywords_match_the_python_libraries() {
        let pending: Vec<PendingLibrary> = serde_json::from_str(PENDING).expect("pending.json");
        for library in crate::libraries::all() {
            let Some(python) = pending.iter().find(|p| p.name == library.name) else {
                continue;
            };
            for keyword in &library.keywords {
                let found = python
                    .keywords
                    .iter()
                    .find(|k| normalize(&k.name) == keyword.normalized());
                let found = found.unwrap_or_else(|| {
                    panic!("{}.{} is not a Python keyword", library.name, keyword.name)
                });
                assert_eq!(
                    ArgSpec::parse(&found.args).expected(),
                    keyword.args.expected(),
                    "{}.{} arguments",
                    library.name,
                    keyword.name
                );
            }
        }
    }
}
