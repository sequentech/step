// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Slate checks a ballot publication must pass, on top of the shared rules in
//! `sequent_core::slates`. Only error problems refuse a publication; warnings
//! are logged.

use super::ballot_publication::BallotPublicationValidationError;
use anyhow::{anyhow, Context, Result};
use sequent_core::ballot::BallotStyle;
use sequent_core::slates::problem::Problem;
use sequent_core::slates::{
    canonicalize, check_ballot_style, check_election, parse, SLATES_ANNOTATION,
};
use sequent_core::types::hasura::core::{Candidate, Contest, Election};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use tracing::{event, Level};

pub(crate) fn slates_path(election_id: &str) -> String {
    format!("election {election_id}: {SLATES_ANNOTATION}")
}

fn reason(problem: &Problem) -> String {
    format!("{}: {}", problem.path, problem.message)
}

/// The reasons of the error problems. Warnings are logged and dropped.
fn error_reasons(problems: Vec<Problem>) -> impl Iterator<Item = String> {
    problems.into_iter().filter_map(|problem| {
        if problem.is_error() {
            Some(reason(&problem))
        } else {
            event!(Level::WARN, "Slate configuration: {problem}");
            None
        }
    })
}

fn reject_if_any(reasons: BTreeSet<String>) -> Result<()> {
    if reasons.is_empty() {
        Ok(())
    } else {
        Err(BallotPublicationValidationError::new(reasons.into_iter().collect()).into())
    }
}

/// Check every published election's slates against its whole inventory.
///
/// Run before any area's ballot style is generated: an area only sees the
/// contests it votes on, so a reference to a contest outside the election can
/// only be told apart from an out-of-area contest here.
pub fn validate_elections_slates(
    election_ids: &[String],
    elections: &HashMap<String, Election>,
    contests: &[Contest],
    candidates: &[Candidate],
) -> Result<()> {
    let reasons = election_ids
        .iter()
        .filter_map(|election_id| elections.get(election_id))
        .flat_map(|election| {
            error_reasons(check_election(
                election,
                contests,
                candidates,
                &slates_path(&election.id),
            ))
        })
        .collect();
    reject_if_any(reasons)
}

fn read_ballot_style(ballot_style: &Value) -> Result<BallotStyle> {
    BallotStyle::deserialize(ballot_style).context("Can't read stored ballot style")
}

/// Record the slate configuration a ballot style publishes for its election,
/// in canonical form. Every style of an election carries the election's
/// annotations, so a style that disagrees with one already recorded is
/// returned as a rejection reason.
fn record_slates(
    published: &mut BTreeMap<String, Option<String>>,
    ballot_style: &BallotStyle,
) -> std::result::Result<(), String> {
    let path = slates_path(&ballot_style.election_id);
    let annotation = ballot_style
        .election_annotations
        .as_ref()
        .and_then(|annotations| annotations.get(SLATES_ANNOTATION))
        .map(|text| canonicalize(text, &path).unwrap_or_else(|_| text.clone()));
    match published.get(&ballot_style.election_id) {
        None => {
            published.insert(ballot_style.election_id.clone(), annotation);
            Ok(())
        }
        Some(recorded) if *recorded == annotation => Ok(()),
        Some(_) => Err(format!(
            "{path}: the stored ballot styles of this election have different slate configurations. Generate the publication again."
        )),
    }
}

/// Record the slate configuration a stored ballot style publishes for its
/// election, in canonical form. Fails if another style of the same election
/// published a different one.
pub fn record_published_slates(
    published: &mut BTreeMap<String, Option<String>>,
    ballot_style: &Value,
) -> Result<()> {
    record_slates(published, &read_ballot_style(ballot_style)?).map_err(|reason| anyhow!(reason))
}

/// Checks the slates stored in a generated publication before it goes live.
/// Feed it every stored ballot style with [`StoredSlatesCheck::add`], then
/// call [`StoredSlatesCheck::validate`].
///
/// A draft generated before slates were validated, or edited directly, never
/// went through [`validate_elections_slates`]. Each stored ballot style is
/// checked as a voter will receive it, and a contest it does not carry must
/// still be one of its election's contests.
pub struct StoredSlatesCheck<'a> {
    election_contest_ids: HashMap<&'a str, HashSet<&'a str>>,
    reasons: BTreeSet<String>,
    published: BTreeMap<String, Option<String>>,
}

impl<'a> StoredSlatesCheck<'a> {
    pub fn new(contests: &'a [Contest]) -> Self {
        let mut election_contest_ids: HashMap<&str, HashSet<&str>> = HashMap::new();
        for contest in contests {
            election_contest_ids
                .entry(contest.election_id.as_str())
                .or_default()
                .insert(contest.id.as_str());
        }
        Self {
            election_contest_ids,
            reasons: BTreeSet::new(),
            published: BTreeMap::new(),
        }
    }

    pub fn add(&mut self, stored: &Value) -> Result<()> {
        let ballot_style = read_ballot_style(stored)?;
        if let Err(reason) = record_slates(&mut self.published, &ballot_style) {
            self.reasons.insert(reason);
        }
        let path = slates_path(&ballot_style.election_id);
        let errors: Vec<String> = error_reasons(check_ballot_style(&ballot_style, &path)).collect();
        let is_readable = errors.is_empty();
        self.reasons.extend(errors);
        if !is_readable {
            return Ok(());
        }
        let Some(config) = ballot_style
            .election_annotations
            .as_ref()
            .and_then(|annotations| annotations.get(SLATES_ANNOTATION))
            .and_then(|text| parse(text, &path).ok())
        else {
            return Ok(());
        };
        let known = self
            .election_contest_ids
            .get(ballot_style.election_id.as_str());
        for slate in &config.slates {
            for contest_id in slate.members.keys() {
                let in_style = ballot_style
                    .contests
                    .iter()
                    .any(|contest| &contest.id == contest_id);
                let in_election = known.is_some_and(|ids| ids.contains(contest_id.as_str()));
                if !in_style && !in_election {
                    self.reasons.insert(format!(
                        "{path}: slate '{}' lists contest {contest_id}, which is not in the election",
                        slate.id
                    ));
                }
            }
        }
        Ok(())
    }

    /// Reject the publication if any stored ballot style had an error
    /// problem. Otherwise return the slate configuration each election of the
    /// publication publishes.
    pub fn validate(self) -> Result<BTreeMap<String, Option<String>>> {
        reject_if_any(self.reasons)?;
        Ok(self.published)
    }
}

/// Reject a publication that changes the slates of an election whose voting
/// has started. `previous` holds the published slates of started elections
/// only, as recorded by [`record_published_slates`].
pub fn validate_slates_unchanged(
    previous: &BTreeMap<String, Option<String>>,
    current: &BTreeMap<String, Option<String>>,
) -> Result<()> {
    let reasons = current
        .iter()
        .filter(|(election_id, slates)| {
            previous
                .get(*election_id)
                .is_some_and(|published| published != *slates)
        })
        .map(|(election_id, _)| {
            format!(
                "{}: the slate configuration changed after voting started for this election. Restore the published configuration before publishing again.",
                slates_path(election_id)
            )
        })
        .collect();
    reject_if_any(reasons)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ELECTION: &str = "election-officers";
    const PRESIDENT: &str = "contest-president";
    const TRUSTEES: &str = "contest-trustees";
    const OTHER_ELECTION: &str = "election-board";

    fn slates() -> Value {
        json!({
            "version": 1,
            "slates": [{
                "id": "forward-together",
                "name": {"en": "Forward Together"},
                "members": {PRESIDENT: ["president-a"], TRUSTEES: ["trustee-a"]},
            }],
        })
    }

    fn contests() -> Vec<Contest> {
        serde_json::from_value(json!([
            {
                "id": PRESIDENT, "tenant_id": "tenant", "election_event_id": "event",
                "election_id": ELECTION, "max_votes": 1,
                "counting_algorithm": "plurality-at-large"
            },
            {
                "id": TRUSTEES, "tenant_id": "tenant", "election_event_id": "event",
                "election_id": ELECTION, "max_votes": 3,
                "counting_algorithm": "plurality-at-large"
            },
        ]))
        .unwrap()
    }

    fn candidates() -> Vec<Candidate> {
        serde_json::from_value(json!([
            {
                "id": "president-a", "tenant_id": "tenant", "election_event_id": "event",
                "contest_id": PRESIDENT
            },
            {
                "id": "trustee-a", "tenant_id": "tenant", "election_event_id": "event",
                "contest_id": TRUSTEES
            },
        ]))
        .unwrap()
    }

    fn elections(annotations: Value) -> HashMap<String, Election> {
        let election: Election = serde_json::from_value(json!({
            "id": ELECTION, "tenant_id": "tenant", "election_event_id": "event",
            "annotations": annotations,
        }))
        .unwrap();
        HashMap::from([(election.id.clone(), election)])
    }

    /// One area's stored ballot style, carrying the trustees contest only.
    fn publication(slates: Option<&Value>) -> Value {
        let annotations = match slates {
            Some(slates) => json!({SLATES_ANNOTATION: slates.to_string()}),
            None => json!({}),
        };
        json!([{
            "id": "style", "tenant_id": "tenant", "election_event_id": "event",
            "election_id": ELECTION, "area_id": "area",
            "election_annotations": annotations,
            "contests": [{
                "id": TRUSTEES, "tenant_id": "tenant", "election_event_id": "event",
                "election_id": ELECTION, "max_votes": 3, "min_votes": 0,
                "winning_candidates_num": 3, "is_encrypted": true,
                "counting_algorithm": "plurality-at-large",
                "candidates": [{
                    "id": "trustee-a", "tenant_id": "tenant",
                    "election_event_id": "event", "election_id": ELECTION,
                    "contest_id": TRUSTEES
                }],
            }],
        }])
    }

    /// One area's stored ballot style of `election`, as in [`publication`].
    fn style(election: &str, area: &str, slates: Option<&Value>) -> Value {
        let mut style = publication(slates)[0].clone();
        style["id"] = json!(format!("style-{election}-{area}"));
        style["election_id"] = json!(election);
        style["area_id"] = json!(area);
        style
    }

    fn reasons(result: Result<()>) -> Vec<String> {
        result
            .unwrap_err()
            .downcast_ref::<BallotPublicationValidationError>()
            .expect("a publication validation error")
            .reasons
            .clone()
    }

    fn check_stored(publication: &Value, contests: &[Contest]) -> Result<()> {
        let mut check = StoredSlatesCheck::new(contests);
        for ballot_style in publication.as_array().unwrap() {
            check.add(ballot_style)?;
        }
        check.validate().map(|_| ())
    }

    fn published(publication: &Value) -> BTreeMap<String, Option<String>> {
        let mut published = BTreeMap::new();
        for ballot_style in publication.as_array().unwrap() {
            record_published_slates(&mut published, ballot_style).unwrap();
        }
        published
    }

    fn unchanged(previous: &Value, current: &Value) -> Result<()> {
        validate_slates_unchanged(&published(previous), &published(current))
    }

    #[test]
    fn elections_without_slates_are_published_as_before() {
        let ids = vec![ELECTION.to_string()];
        assert!(
            validate_elections_slates(&ids, &elections(json!({})), &contests(), &candidates())
                .is_ok()
        );
        assert!(check_stored(&publication(None), &contests()).is_ok());
        assert!(unchanged(&publication(None), &publication(None)).is_ok());
    }

    #[test]
    fn valid_slates_are_published() {
        let ids = vec![ELECTION.to_string()];
        let annotations = json!({SLATES_ANNOTATION: slates().to_string()});
        assert!(validate_elections_slates(
            &ids,
            &elections(annotations),
            &contests(),
            &candidates()
        )
        .is_ok());
        assert!(check_stored(&publication(Some(&slates())), &contests()).is_ok());
    }

    #[test]
    fn generation_rejects_a_missing_candidate() {
        let mut slates = slates();
        slates["slates"][0]["members"][TRUSTEES] = json!(["trustee-gone"]);
        let annotations = json!({SLATES_ANNOTATION: slates.to_string()});
        let reasons = reasons(validate_elections_slates(
            &[ELECTION.to_string()],
            &elections(annotations),
            &contests(),
            &candidates(),
        ));
        assert_eq!(reasons.len(), 1);
        assert!(reasons[0].starts_with("election election-officers: sequent.slates"));
    }

    #[test]
    fn publishing_rejects_a_stored_contest_outside_the_election() {
        let mut slates = slates();
        slates["slates"][0]["members"]["contest-elsewhere"] = json!(["elsewhere-a"]);
        let reasons = reasons(check_stored(&publication(Some(&slates)), &contests()));
        assert_eq!(reasons.len(), 1);
        assert!(reasons[0].contains("contest-elsewhere"));
    }

    #[test]
    fn publishing_rejects_a_stored_member_missing_from_its_contest() {
        let mut slates = slates();
        slates["slates"][0]["members"][TRUSTEES] = json!(["trustee-gone"]);
        assert!(!reasons(check_stored(&publication(Some(&slates)), &contests())).is_empty());
    }

    #[test]
    fn publishing_rejects_an_unreadable_stored_configuration() {
        let publication = publication(Some(&json!({"version": 2, "slates": []})));
        assert!(!reasons(check_stored(&publication, &contests())).is_empty());
    }

    #[test]
    fn slates_cannot_change_once_voting_has_started() {
        let previous = publication(Some(&slates()));
        let mut renamed = slates();
        renamed["slates"][0]["name"]["en"] = json!("Forward");

        assert!(unchanged(&previous, &publication(Some(&slates()))).is_ok());
        for changed in [publication(Some(&renamed)), publication(None)] {
            let reasons = reasons(unchanged(&previous, &changed));
            assert_eq!(reasons.len(), 1);
        }
        assert_eq!(
            reasons(unchanged(&publication(None), &publication(Some(&slates())))).len(),
            1
        );
    }

    #[test]
    fn formatting_is_not_a_change() {
        let previous = publication(Some(&slates()));
        let mut current = publication(None);
        current[0]["election_annotations"] = json!({
            SLATES_ANNOTATION: serde_json::to_string_pretty(&slates()).unwrap()
        });
        assert!(unchanged(&previous, &current).is_ok());
    }

    #[test]
    fn an_election_that_has_not_started_may_change_its_slates() {
        let mut renamed = slates();
        renamed["slates"][0]["name"]["en"] = json!("Forward");
        assert!(unchanged(&json!([]), &publication(Some(&renamed))).is_ok());
    }

    #[test]
    fn publishing_checks_every_stored_style_of_every_election() {
        let current = json!([
            style(ELECTION, "area-1", Some(&slates())),
            style(OTHER_ELECTION, "area-1", Some(&slates())),
            style(ELECTION, "area-2", Some(&slates())),
        ]);
        let reasons = reasons(check_stored(&current, &contests()));
        assert_eq!(reasons.len(), 1);
        assert!(reasons[0].starts_with(&slates_path(OTHER_ELECTION)));
        assert!(reasons[0].contains(PRESIDENT));
    }

    #[test]
    fn publishing_rejects_styles_of_one_election_with_different_slates() {
        let mut renamed = slates();
        renamed["slates"][0]["name"]["en"] = json!("Forward");
        let mut reformatted = style(ELECTION, "area-3", None);
        reformatted["election_annotations"] = json!({
            SLATES_ANNOTATION: serde_json::to_string_pretty(&slates()).unwrap()
        });
        let consistent = json!([style(ELECTION, "area-1", Some(&slates())), reformatted]);
        assert!(check_stored(&consistent, &contests()).is_ok());

        let current = json!([
            style(ELECTION, "area-1", Some(&slates())),
            style(ELECTION, "area-2", Some(&renamed)),
        ]);
        let reasons = reasons(check_stored(&current, &contests()));
        assert_eq!(reasons.len(), 1);
        assert!(reasons[0].starts_with(&slates_path(ELECTION)));
        assert!(reasons[0].contains("different slate configurations"));
    }

    #[test]
    fn published_slates_are_recorded_per_election() {
        let previous = json!([
            style(ELECTION, "area-1", Some(&slates())),
            style(OTHER_ELECTION, "area-1", None),
            style(ELECTION, "area-2", Some(&slates())),
        ]);
        let published = published(&previous);
        assert_eq!(published.len(), 2);
        assert!(published[ELECTION].is_some());
        assert_eq!(published[OTHER_ELECTION], None);
    }

    #[test]
    fn published_styles_of_one_election_must_agree_on_slates() {
        let mut published = BTreeMap::new();
        record_published_slates(&mut published, &style(ELECTION, "area-1", Some(&slates())))
            .unwrap();
        assert!(record_published_slates(&mut published, &style(ELECTION, "area-2", None)).is_err());
    }
}
