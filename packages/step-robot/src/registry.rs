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

use std::collections::BTreeMap;
use std::rc::Rc;

use indexmap::IndexMap;
use serde::Deserialize;

use crate::library::{no_state, ArgSpec, Implementation, KeywordDef, LibraryDef, Scope};
use crate::names::{normalize, Embedded};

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

/// All importable libraries, keyed by normalized name.
#[derive(Clone, Default)]
pub struct Registry {
    libraries: IndexMap<String, Rc<LibraryDef>>,
}

impl Registry {
    /// The standard libraries, the native STEP libraries and the pending catalogue.
    ///
    /// # Panics
    /// When `pending.json` is malformed: a build-time bug.
    #[allow(clippy::panic)]
    pub fn standard(native: Vec<LibraryDef>) -> Self {
        let mut registry = Registry::default();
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
            registry.insert(LibraryDef {
                name: library.name,
                scope,
                create: no_state,
                keywords,
            });
        }
        registry.insert(crate::builtin::builtin());
        registry.insert(crate::builtin::string());
        for library in native {
            registry.merge(library);
        }
        registry
    }

    fn insert(&mut self, library: LibraryDef) {
        self.libraries
            .insert(normalize(&library.name), Rc::new(library));
    }

    /// Adds a native library; its keywords replace pending ones of the same name.
    pub fn merge(&mut self, native: LibraryDef) {
        let key = normalize(&native.name);
        let Some(existing) = self.libraries.get(&key) else {
            self.insert(native);
            return;
        };
        let replaced: std::collections::HashSet<String> =
            native.keywords.iter().map(KeywordDef::normalized).collect();
        let mut keywords = native.keywords;
        keywords.extend(
            existing
                .keywords
                .iter()
                .filter(|keyword| !replaced.contains(&keyword.normalized()))
                .cloned(),
        );
        self.insert(LibraryDef {
            name: native.name,
            scope: native.scope,
            create: native.create,
            keywords,
        });
    }

    /// Finds a library by the name or path used in a `Library` import.
    pub fn find(&self, import: &str) -> Option<Rc<LibraryDef>> {
        let stem = std::path::Path::new(import)
            .file_stem()
            .map(|stem| stem.to_string_lossy().to_string())
            .unwrap_or_else(|| import.to_string());
        let stem = stem.rsplit('.').next().unwrap_or(&stem).to_string();
        self.libraries.get(&normalize(&stem)).cloned()
    }

    /// Every library.
    pub fn libraries(&self) -> impl Iterator<Item = &Rc<LibraryDef>> {
        self.libraries.values()
    }

    /// Ported and pending keyword counts per library.
    pub fn progress(&self) -> BTreeMap<String, (usize, usize)> {
        self.libraries
            .values()
            .map(|library| {
                let pending = library
                    .keywords
                    .iter()
                    .filter(|keyword| matches!(keyword.implementation, Implementation::Pending))
                    .count();
                (
                    library.name.clone(),
                    (library.keywords.len() - pending, pending),
                )
            })
            .collect()
    }
}

#[cfg(test)]
mod native_tests {
    use super::*;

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
