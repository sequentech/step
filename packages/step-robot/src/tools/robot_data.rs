// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The test data and results the tools read: the cases of a suite file or
//! directory with their tags (as Robot's `TestSuite.from_file_system` gives
//! them) and the parts of `output.xml` the checks count.

use std::path::Path;

use anyhow::{bail, Context, Result};

use crate::suite::{self, BuildErrors, SuiteNode};

/// A case of the test data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Case {
    /// Its suite file, from `scripts/e2e/robot/` on (see [`super::relative`]).
    pub source: String,
    /// The case name.
    pub name: String,
    /// Its tags after inheritance, sorted as Robot sorts them.
    pub tags: Vec<String>,
}

impl Case {
    /// Whether the case carries this exact tag.
    pub fn has(&self, tag: &str) -> bool {
        self.tags.iter().any(|own| own == tag)
    }
}

/// The suite tree under `target` (a suite file or a directory).
///
/// # Errors
/// When the target does not exist or holds no case.
pub fn suite(target: &Path) -> Result<SuiteNode> {
    let mut errors = BuildErrors::default();
    suite::build(&[target.to_path_buf()], None, &mut errors)
}

/// Every case under `target`, in Robot's order.
///
/// # Errors
/// When the target does not exist or holds no case.
pub fn cases(target: &Path) -> Result<Vec<Case>> {
    let root = suite(target)?;
    let mut found = Vec::new();
    collect(&root, &mut found);
    Ok(found)
}

/// Every case of a suite tree, in Robot's order.
pub fn collect(node: &SuiteNode, found: &mut Vec<Case>) {
    let source = node
        .source
        .as_deref()
        .map(super::relative)
        .unwrap_or_default();
    for test in &node.tests {
        found.push(Case {
            source: source.clone(),
            name: test.name.clone(),
            tags: test.tags.clone(),
        });
    }
    for child in &node.children {
        collect(child, found);
    }
}

/// The parsed root of an `output.xml`.
///
/// # Errors
/// When the file cannot be read or is not XML.
pub fn read_xml(path: &Path) -> Result<String> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    if roxmltree::Document::parse(&text).is_err() {
        bail!("{} is not XML", path.display());
    }
    Ok(text)
}
