// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Which elections are one Post.
//!
//! A Post (an `embassy`, an area's voting place) may hold more than one
//! election: COMELEC packages pair each official election with its TEST
//! election on the same areas. Post scoping is by permission label, so a set
//! of elections is one Post when their labels name one Post:
//!
//! - every non-blank label is the same, or
//! - the labels differ only by [`TEST_LABEL_SUFFIX`]: `<LABEL>` and
//!   `<LABEL>-TEST` are the same Post, whose label is `<LABEL>`.
//!
//! Elections without a label don't name a Post, so they never split one.
//! Elections with labels of two Posts (`ROME` and `PARIS`, or `ROME` and
//! `ROME-PE`) are never one Post: nothing crosses a Post boundary.

use std::collections::BTreeSet;

/// The suffix of the legacy TEST label: `<LABEL>-TEST` is the TEST election
/// of the Post labelled `<LABEL>`. Since meta#15602 a TEST election carries
/// the Post's own `<LABEL>` (the package check refuses anything else); the
/// suffix is still read so data imported before keeps its Post.
pub const TEST_LABEL_SUFFIX: &str = "-TEST";

/// The Post a permission label names: the label without
/// [`TEST_LABEL_SUFFIX`], `None` for a blank label.
pub fn post_key(label: Option<&str>) -> Option<&str> {
    let label = label.map(str::trim).filter(|label| !label.is_empty())?;
    Some(
        label
            .strip_suffix(TEST_LABEL_SUFFIX)
            .filter(|base| !base.trim().is_empty())
            .unwrap_or(label),
    )
}

/// Whether `label` is one permission label: no `|`, which separates an
/// administrator's labels in a package, no `"` or `\`, which the Hasura
/// claim's quoting of each label does not escape, and no control character.
/// A label that is not one could be read back as several, so as more
/// authority. sequent-core's twin labels follow the same rule.
pub fn is_atomic_label(label: &str) -> bool {
    !label
        .chars()
        .any(|c| matches!(c, '|' | '"' | '\\') || c.is_control())
}

/// The labels of elections that name more than one Post.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeveralPosts(pub BTreeSet<String>);

/// The label of the one Post `labels` (of a set of elections) name: `None`
/// when no election has a label. The Post's label is `<LABEL>`, the
/// official one, when an election carries it; else (only `<LABEL>-TEST`
/// elections are labelled) the smallest label present, so it is always a
/// label one of the elections has.
pub fn post_label<'a, I>(labels: I) -> Result<Option<String>, SeveralPosts>
where
    I: IntoIterator<Item = Option<&'a str>>,
{
    let labels: BTreeSet<&str> = labels
        .into_iter()
        .flatten()
        .filter(|label| !label.trim().is_empty())
        .collect();
    let keys: BTreeSet<&str> = labels
        .iter()
        .filter_map(|label| post_key(Some(label)))
        .collect();
    match keys.into_iter().collect::<Vec<_>>().as_slice() {
        [] => Ok(None),
        // The label as the election stores it, which Hasura compares.
        [key] => Ok(labels
            .iter()
            .find(|label| label.trim() == *key)
            .or_else(|| labels.iter().next())
            .map(|label| label.to_string())),
        _ => Err(SeveralPosts(
            labels.into_iter().map(str::to_string).collect(),
        )),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_label_is_atomic_only_without_separators_quotes_or_controls() {
        assert!(super::is_atomic_label("BANGKOK PCG"));
        assert!(super::is_atomic_label("ROME-TEST"));
        for label in ["A|B", "A\"B", "A\\B", "A\tB", "A\nB", "A\u{7}B"] {
            assert!(!super::is_atomic_label(label), "{label:?}");
        }
    }

    use super::*;

    #[test]
    fn a_shared_label_or_a_test_suffix_is_one_post() {
        assert_eq!(
            post_label([Some("ROME"), Some("ROME")]),
            Ok(Some("ROME".into()))
        );
        assert_eq!(
            post_label([Some("ROME-TEST"), Some("ROME")]),
            Ok(Some("ROME".into()))
        );
        assert_eq!(
            post_label([Some("ROME-TEST")]),
            Ok(Some("ROME-TEST".into()))
        );
        // Unlabelled elections don't split a Post.
        assert_eq!(
            post_label([None, Some(" "), Some("ROME")]),
            Ok(Some("ROME".into()))
        );
        assert_eq!(post_label([None, None]), Ok(None));
        assert_eq!(post_label(std::iter::empty()), Ok(None));
    }

    #[test]
    fn labels_of_two_posts_are_never_one() {
        for labels in [
            [Some("ROME"), Some("PARIS")],
            [Some("ROME"), Some("PARIS-TEST")],
            [Some("ROME"), Some("ROME-PE")],
            [Some("ROME"), Some("rome")],
        ] {
            assert!(post_label(labels).is_err(), "{labels:?}");
        }
    }

    #[test]
    fn a_bare_suffix_is_its_own_post() {
        assert_eq!(post_key(Some("-TEST")), Some("-TEST"));
        assert_eq!(post_key(Some(" ROME-TEST ")), Some("ROME"));
        assert_eq!(post_key(Some("  ")), None);
    }
}
