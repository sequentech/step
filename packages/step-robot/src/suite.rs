// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Builds the suite tree from paths and applies test selection.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use anyhow::{bail, Context, Result};

use crate::model::{File, FileKind, Fixture, Step, TestDef};
use crate::names::{normalize, suite_name};
use crate::parser::parse_file;
use crate::select::{Glob, TagPattern};

/// A test ready to run: its definition and everything inherited from the suite.
#[derive(Clone, Debug)]
pub struct TestCase {
    /// The name.
    pub name: String,
    /// Source line.
    pub line: usize,
    /// Documentation.
    pub doc: Option<String>,
    /// Final tags, sorted and de-duplicated like Robot's.
    pub tags: Vec<String>,
    /// Setup after inheritance.
    pub setup: Fixture,
    /// Teardown after inheritance.
    pub teardown: Fixture,
    /// The template keyword, if the test is templated.
    pub template: Option<String>,
    /// Timeout after inheritance, as written.
    pub timeout: Option<String>,
    /// The body.
    pub body: Vec<Step>,
}

impl TestCase {
    /// A test from its definition in `file`.
    pub fn from_def(def: &TestDef, file: &File) -> Self {
        let settings = &file.settings;
        let own_tags = def
            .tags
            .clone()
            .unwrap_or_else(|| settings.default_tags.clone());
        let template = match def.template.as_deref() {
            Some(own) => (!own.eq_ignore_ascii_case("NONE")).then(|| own.to_string()),
            None => settings
                .test_template
                .clone()
                .filter(|t| !t.eq_ignore_ascii_case("NONE")),
        };
        Self {
            name: def.name.clone(),
            line: def.line,
            doc: def.documentation.clone(),
            tags: inherit_tags(&settings.test_tags, &own_tags),
            setup: def.setup.or(&settings.test_setup).clone(),
            teardown: def.teardown.or(&settings.test_teardown).clone(),
            template,
            timeout: def
                .timeout
                .clone()
                .or_else(|| settings.test_timeout.clone()),
            body: def.body.clone(),
        }
    }
}

/// `Test Tags` plus a test's own tags; an own tag `-pattern` removes the tags it
/// matches. A malformed pattern removes nothing; [`build`] reports it as an error.
pub fn inherit_tags(inherited: &[String], own: &[String]) -> Vec<String> {
    let removals: Vec<Glob> = own
        .iter()
        .filter_map(|tag| tag.strip_prefix('-'))
        .filter_map(|pattern| Glob::new(pattern).ok())
        .collect();
    let kept = inherited
        .iter()
        .chain(own.iter().filter(|tag| !tag.starts_with('-')))
        .filter(|tag| !removals.iter().any(|removal| removal.matches(tag)))
        .cloned();
    normalize_tags(kept)
}

/// Robot's tag handling: drop empty and `NONE`, de-duplicate ignoring case,
/// spaces and underscores, and sort the same way.
pub fn normalize_tags(tags: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out: Vec<String> = tags
        .into_iter()
        .filter(|tag| !tag.is_empty() && !tag.eq_ignore_ascii_case("NONE"))
        .filter(|tag| seen.insert(normalize(tag)))
        .collect();
    out.sort_by_key(|tag| normalize(tag));
    out
}

/// A suite: a file with tests, or a directory of suites.
#[derive(Clone, Debug)]
pub struct SuiteNode {
    /// The name.
    pub name: String,
    /// The file or directory.
    pub source: Option<PathBuf>,
    /// The parsed file, for file suites.
    pub file: Option<Rc<File>>,
    /// Child suites, for directory suites.
    pub children: Vec<SuiteNode>,
    /// Tests, for file suites.
    pub tests: Vec<TestCase>,
}

impl SuiteNode {
    /// The number of tests in this suite and below.
    pub fn test_count(&self) -> usize {
        self.tests.len()
            + self
                .children
                .iter()
                .map(SuiteNode::test_count)
                .sum::<usize>()
    }
}

/// Problems found while building that do not stop the run.
#[derive(Default, Debug)]
pub struct BuildErrors(pub Vec<String>);

/// Builds the suite tree from the given paths.
///
/// # Errors
/// When a path does not exist or holds no suites.
pub fn build(paths: &[PathBuf], name: Option<&str>, errors: &mut BuildErrors) -> Result<SuiteNode> {
    let mut suites = Vec::new();
    for path in paths {
        let path = std::fs::canonicalize(path).with_context(|| {
            format!(
                "Parsing '{}' failed: File or directory to execute does not exist.",
                path.display()
            )
        })?;
        if let Some(suite) = from_path(&path, errors)? {
            suites.push(suite);
        }
    }
    let mut root = match suites.len() {
        0 => bail!("Data sources contain no tests."),
        1 => suites.remove(0),
        _ => SuiteNode {
            name: suites
                .iter()
                .map(|suite| suite.name.as_str())
                .collect::<Vec<_>>()
                .join(" & "),
            source: None,
            file: None,
            children: suites,
            tests: Vec::new(),
        },
    };
    if let Some(name) = name {
        root.name = name.to_string();
    }
    Ok(root)
}

fn from_path(path: &Path, errors: &mut BuildErrors) -> Result<Option<SuiteNode>> {
    if path.is_dir() {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(path)
            .with_context(|| format!("reading {}", path.display()))?
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|entry| {
                let name = entry
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                !name.starts_with('.') && !name.starts_with('_')
            })
            .collect();
        entries.sort_by_key(|entry| {
            entry
                .file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
        });
        let mut children = Vec::new();
        for entry in entries {
            let is_suite_file = entry.extension().is_some_and(|ext| ext == "robot");
            if entry.is_dir() || is_suite_file {
                if let Some(child) = from_path(&entry, errors)? {
                    children.push(child);
                }
            }
        }
        if path.join("__init__.robot").exists() {
            errors.0.push(format!(
                "{}: __init__.robot files are not supported yet",
                path.display()
            ));
        }
        if children.is_empty() {
            return Ok(None);
        }
        let stem = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        return Ok(Some(SuiteNode {
            name: suite_name(&stem),
            source: Some(path.to_path_buf()),
            file: None,
            children,
            tests: Vec::new(),
        }));
    }
    let file = parse_file(path, FileKind::Suite)?;
    errors.0.extend(file.errors.iter().cloned());
    for def in &file.tests {
        for tag in def.tags.iter().flatten() {
            if let Some(Err(error)) = tag.strip_prefix('-').map(Glob::new) {
                errors.0.push(format!(
                    "{}:{}: test '{}' has an invalid tag removal: {error}",
                    path.display(),
                    def.line,
                    def.name
                ));
            }
        }
    }
    if file.tests.is_empty() {
        errors.0.push(format!(
            "Parsing '{}' failed: File has no tests or tasks.",
            path.display()
        ));
        return Ok(None);
    }
    let stem = path
        .file_stem()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let tests = file
        .tests
        .iter()
        .map(|def| TestCase::from_def(def, &file))
        .collect();
    Ok(Some(SuiteNode {
        name: file
            .settings
            .name
            .clone()
            .unwrap_or_else(|| suite_name(&stem)),
        source: Some(path.to_path_buf()),
        file: Some(Rc::new(file)),
        children: Vec::new(),
        tests,
    }))
}

/// The selection options.
#[derive(Default, Debug, Clone)]
pub struct Selection {
    /// `--include` patterns.
    pub include: Vec<String>,
    /// `--exclude` patterns.
    pub exclude: Vec<String>,
    /// `--test` patterns.
    pub tests: Vec<String>,
    /// `--suite` patterns.
    pub suites: Vec<String>,
}

impl Selection {
    /// Whether nothing is filtered.
    pub fn is_empty(&self) -> bool {
        self.include.is_empty()
            && self.exclude.is_empty()
            && self.tests.is_empty()
            && self.suites.is_empty()
    }
}

/// Applies the selection, removing suites left without tests. A malformed
/// pattern selects no test; [`try_filter`] reports it instead.
pub fn filter(root: &mut SuiteNode, selection: &Selection) {
    if try_filter(root, selection).is_err() {
        root.children.clear();
        root.tests.clear();
    }
}

/// Applies the selection, removing suites left without tests.
///
/// # Errors
/// When a pattern is malformed, and the tree is left as it was: the pattern
/// would otherwise select nothing, or exclude nothing.
pub fn try_filter(root: &mut SuiteNode, selection: &Selection) -> Result<()> {
    let tag_patterns = |option: &str, patterns: &[String]| -> Result<Vec<TagPattern>> {
        patterns
            .iter()
            .map(|p| TagPattern::new(p).map_err(|error| anyhow::anyhow!("--{option}: {error}")))
            .collect()
    };
    let globs = |option: &str, patterns: &[String]| -> Result<Vec<Glob>> {
        patterns
            .iter()
            .map(|p| Glob::new(p).map_err(|error| anyhow::anyhow!("--{option}: {error}")))
            .collect()
    };
    let include = tag_patterns("include", &selection.include)?;
    let exclude = tag_patterns("exclude", &selection.exclude)?;
    let tests = globs("test", &selection.tests)?;
    let suites = globs("suite", &selection.suites)?;
    filter_node(
        root,
        "",
        suites.is_empty(),
        &include,
        &exclude,
        &tests,
        &suites,
    );
    Ok(())
}

fn filter_node(
    node: &mut SuiteNode,
    parent: &str,
    parent_selected: bool,
    include: &[TagPattern],
    exclude: &[TagPattern],
    tests: &[Glob],
    suites: &[Glob],
) {
    let long = if parent.is_empty() {
        node.name.clone()
    } else {
        format!("{parent}.{}", node.name)
    };
    let selected = parent_selected
        || suites
            .iter()
            .any(|glob| glob.matches(&node.name) || glob.matches(&long));
    for child in &mut node.children {
        filter_node(child, &long, selected, include, exclude, tests, suites);
    }
    node.children.retain(|child| child.test_count() > 0);
    node.tests.retain(|test| {
        selected
            && (include.is_empty() || include.iter().any(|pattern| pattern.matches(&test.tags)))
            && !exclude.iter().any(|pattern| pattern.matches(&test.tags))
            && (tests.is_empty()
                || tests.iter().any(|glob| {
                    glob.matches(&test.name) || glob.matches(&format!("{long}.{}", test.name))
                }))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_minus_tags_remove_inherited_ones() {
        let inherited = vec![
            "layer:tally-behaviour".to_string(),
            "lane-stack".to_string(),
        ];
        let own = vec![
            "-layer:tally*".to_string(),
            "layer:service-behaviour".to_string(),
        ];
        assert_eq!(
            inherit_tags(&inherited, &own),
            vec!["lane-stack", "layer:service-behaviour"]
        );
    }

    #[test]
    fn tags_are_sorted_and_unique_like_robot() {
        let tags = normalize_tags([
            "b".to_string(),
            "A".into(),
            "a".into(),
            "NONE".into(),
            "c d".into(),
        ]);
        assert_eq!(tags, vec!["A", "b", "c d"]);
    }

    #[test]
    fn builds_and_filters_a_directory() {
        let directory = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            directory.path().join("first_suite.robot"),
            "*** Settings ***\nTest Tags    lane-core\n*** Test Cases ***\nOne\n    [Tags]    pr\n    No Operation\nTwo\n    No Operation\n",
        )
        .expect("write");
        std::fs::write(
            directory.path().join("_ignored.robot"),
            "*** Test Cases ***\nX\n    No Operation\n",
        )
        .expect("write");
        std::fs::write(
            directory.path().join("shared.resource"),
            "*** Keywords ***\nK\n    No Operation\n",
        )
        .expect("write");
        let mut errors = BuildErrors::default();
        let mut root = build(&[directory.path().to_path_buf()], None, &mut errors).expect("builds");
        assert_eq!(root.test_count(), 2);
        assert_eq!(root.children[0].name, "First Suite");
        try_filter(
            &mut root,
            &Selection {
                include: vec!["lane-coreANDpr".into()],
                ..Selection::default()
            },
        )
        .expect("valid patterns");
        assert_eq!(root.test_count(), 1);
        assert_eq!(root.children[0].tests[0].name, "One");
        let malformed = try_filter(
            &mut root,
            &Selection {
                exclude: vec!["lane-[z-a]".into()],
                ..Selection::default()
            },
        )
        .expect_err("a malformed --exclude");
        assert_eq!(
            malformed.to_string(),
            "--exclude: Invalid pattern 'lane-[z-a]'."
        );
        assert_eq!(root.test_count(), 1);
        filter(
            &mut root,
            &Selection {
                include: vec!["lane-[z-a]".into()],
                ..Selection::default()
            },
        );
        assert_eq!(
            root.test_count(),
            0,
            "a malformed --include selects nothing"
        );
    }

    #[test]
    fn a_malformed_tag_removal_is_a_data_error() {
        let directory = tempfile::tempdir().expect("tempdir");
        let suite = directory.path().join("removal.robot");
        std::fs::write(
            &suite,
            "*** Settings ***\nTest Tags    lane-core\n*** Test Cases ***\nOne\n    [Tags]    -lane-[z-a]\n    No Operation\n",
        )
        .expect("write");
        let mut errors = BuildErrors::default();
        build(&[suite], None, &mut errors).expect("builds");
        assert_eq!(errors.0.len(), 1, "{:?}", errors.0);
        assert!(errors.0[0]
            .ends_with("test 'One' has an invalid tag removal: Invalid pattern 'lane-[z-a]'."));
    }
}
