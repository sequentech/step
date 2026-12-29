// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::ballot::{
    self, AreaAnnotations, AreaPresentation, CandidatePresentation,
    ContestPresentation, EOverVotePolicy, ElectionEventPresentation,
    ElectionPresentation, I18nContent, StringifiedPeriodDates,
    TieBreakingPolicy, WeightedVotingPolicy,
};

use crate::election_config::slates;
use crate::serialization::deserialize_with_path::deserialize_value;
#[cfg(feature = "areas")]
use crate::services::area_tree::TreeNode;
use crate::services::translations::{Alias, Name};
use crate::types::ceremonies::CountingAlgType;
use crate::types::hasura::core::{self as hasura_types};
use anyhow::{anyhow, Context, Result};
use std::collections::HashMap;
#[cfg(feature = "areas")]
use std::collections::HashSet;
use std::env;
use std::str::FromStr;

pub fn parse_i18n_field(
    i18n_opt: &Option<I18nContent<I18nContent<Option<String>>>>,
    field: &str,
) -> Option<I18nContent> {
    let Some(i18n) = i18n_opt else {
        return None;
    };
    let mut content = I18nContent::new();

    for (lang, details) in i18n {
        if let Some(field_value) = details.get(field) {
            content.insert(lang.clone(), field_value.clone());
        };
    }

    Some(content)
}

/// The stand-in key for an election whose key ceremony has not run yet.
///
/// Read here rather than at the top of [`create_ballot_style`] so that an
/// election *with* a key does not need one: the read used to sit on the happy
/// path with a `?`, which meant a deployment that had never set
/// `DEMO_PUBLIC_KEY` could not generate any ballot style at all, real key or
/// not. It is also unreachable in a browser — `std::env::var` always fails on
/// `wasm32-unknown-unknown` — so anything calling this in WASM has to pass
/// `demo_public_key` in instead.
fn demo_public_key_from_env() -> Result<String> {
    env::var("DEMO_PUBLIC_KEY")
        .with_context(|| "DEMO_PUBLIC_KEY env var not found")
}

pub fn create_ballot_style(
    id: String,
    area: hasura_types::Area,                    // Area
    election_event: hasura_types::ElectionEvent, // Election Event
    election: hasura_types::Election,            // Election
    contests: Vec<hasura_types::Contest>,        // Contest
    // All contests in the election, for resolving the encoding mode.
    all_election_contests: &[hasura_types::Contest],
    candidates: Vec<hasura_types::Candidate>, // Candidate
    election_dates: StringifiedPeriodDates,   // Election Dates
    public_key: Option<String>,               // public key
    // What to show when `public_key` is `None`. `None` means "read
    // DEMO_PUBLIC_KEY from the environment", which is where windmill keeps it. A
    // caller in a browser has no environment, so it passes the key it wants
    // shown — see `election_config::preview::preview_publication`.
    demo_public_key: Option<String>,
) -> Result<ballot::BallotStyle> {
    let mut sorted_contests = contests
        .clone()
        .into_iter()
        .filter(|contest| contest.election_id == election.id)
        .collect::<Vec<hasura_types::Contest>>();
    sorted_contests.sort_by_key(|k| k.id.clone());
    let election_event_presentation: ElectionEventPresentation = election_event
        .presentation
        .clone()
        .map(|presentation| deserialize_value(presentation))
        .transpose()
        .map_err(|err| {
            anyhow!("Error parsing election Event presentation {:?}", err)
        })?
        .unwrap_or_default();

    let election_event_annotations: HashMap<String, String> = election_event
        .annotations
        .clone()
        .map(|annotations| deserialize_value(annotations))
        .transpose()
        .map_err(|err| {
            anyhow!("Error parsing election Event annotations {:?}", err)
        })?
        .unwrap_or_default();

    let election_presentation: ElectionPresentation = election
        .presentation
        .clone()
        .map(|presentation| deserialize_value(presentation))
        .transpose()
        .map_err(|err| {
            anyhow!("Error parsing election presentation {:?}", err)
        })?
        .unwrap_or_default();

    let election_annotations: HashMap<String, String> = election
        .annotations
        .clone()
        .map(|annotations| deserialize_value(annotations))
        .transpose()
        .map_err(|err| anyhow!("Error parsing election annotations {:?}", err))?
        .unwrap_or_default();

    let default_language = election.get_default_language();

    let contests: Vec<ballot::Contest> = sorted_contests
        .into_iter()
        .map(|contest| {
            let election_candidates = candidates
                .clone()
                .into_iter()
                .filter(|c| c.contest_id == Some(contest.id.clone()))
                .collect::<Vec<hasura_types::Candidate>>();

            create_contest(
                contest,
                election_candidates,
                default_language.clone(),
            )
        })
        .collect::<Result<Vec<ballot::Contest>>>()?;

    let multi_contest_encoding_mode = resolve_multi_contest_encoding_mode(
        &election.id,
        all_election_contests,
    )?;

    let area_annotations = area.clone().read_annotations()?;
    let area_presentation: AreaPresentation = area
        .presentation
        .clone()
        .map(|presentation| {
            deserialize_value(presentation).map_err(|err| {
                anyhow!("Error parsing area presentation: {}", err)
            })
        })
        .transpose()?
        .unwrap_or_default();

    let keys_ceremony_id = election.keys_ceremony_id.clone();
    let ballot_style = ballot::BallotStyle {
        id,
        tenant_id: election.tenant_id,
        election_event_id: election.election_event_id,
        election_id: election.id,
        num_allowed_revotes: election.num_allowed_revotes,
        description: election.description,
        public_key: Some(match public_key {
            Some(key) => ballot::PublicKeyConfig {
                public_key: key,
                is_demo: false,
                keys_ceremony_id,
                configuration_id: None,
            },
            None => ballot::PublicKeyConfig {
                public_key: match demo_public_key {
                    Some(key) => key,
                    None => demo_public_key_from_env()?,
                },
                is_demo: true,
                keys_ceremony_id: None,
                configuration_id: None,
            },
        }),
        area_id: area.id,
        area_presentation: Some(area_presentation),
        contests,
        election_event_presentation: Some(election_event_presentation.clone()),
        election_presentation: Some(election_presentation),
        election_dates: Some(election_dates),
        election_event_annotations: Some(election_event_annotations),
        election_annotations: Some(election_annotations),
        area_annotations,
        multi_contest_encoding_mode: Some(multi_contest_encoding_mode),
        ballot_box_key: None,
        voter_credential_issuer: None,
    };

    let problems = slates::check_ballot_style(
        &ballot_style,
        &format!(
            "election {}: {}",
            ballot_style.election_id,
            slates::SLATES_ANNOTATION
        ),
    );
    if !problems.is_empty() {
        return Err(slates::InvalidSlates { problems }.into());
    }

    Ok(ballot_style)
}

/// `EXPANDED_CAPACITY` if any contest in the election allows over-voting,
/// `LEGACY` otherwise. Election-wide so all areas agree.
fn resolve_multi_contest_encoding_mode(
    election_id: &str,
    all_election_contests: &[hasura_types::Contest],
) -> Result<ballot::MultiContestEncodingMode> {
    for contest in all_election_contests {
        if contest.election_id != election_id {
            continue;
        }
        let contest_presentation = contest
            .presentation
            .clone()
            .map(|presentation_value| deserialize_value(presentation_value))
            .unwrap_or(Ok(ContestPresentation::new()))?;

        if matches!(
            contest_presentation.over_vote_policy.unwrap_or_default(),
            EOverVotePolicy::ALLOWED
                | EOverVotePolicy::ALLOWED_WITH_MSG
                | EOverVotePolicy::ALLOWED_WITH_MSG_AND_ALERT
        ) {
            return Ok(ballot::MultiContestEncodingMode::EXPANDED_CAPACITY);
        }
    }
    Ok(ballot::MultiContestEncodingMode::LEGACY)
}

pub(crate) fn create_contest(
    contest: hasura_types::Contest,
    candidates: Vec<hasura_types::Candidate>,
    default_language: String,
) -> Result<ballot::Contest> {
    let mut sorted_candidates = candidates.clone();
    sorted_candidates.sort_by_key(|k| k.id.clone());

    let contest_presentation = contest
        .presentation
        .clone()
        .map(|presentation_value| deserialize_value(presentation_value))
        .unwrap_or(Ok(ContestPresentation::new()))?;
    let name_i18n = parse_i18n_field(&contest_presentation.i18n, "name");
    let description_i18n =
        parse_i18n_field(&contest_presentation.i18n, "description");
    let alias_i18n = parse_i18n_field(&contest_presentation.i18n, "alias");

    let candidates: Vec<ballot::Candidate> = sorted_candidates
        .iter()
        .enumerate()
        .map(|(_i, candidate)| {
            let candidate_presentation = candidate
                .presentation
                .clone()
                .map(|presentation_value| deserialize_value(presentation_value))
                .unwrap_or(Ok(CandidatePresentation::new()))?;

            let name_i18n =
                parse_i18n_field(&candidate_presentation.i18n, "name");
            let description_i18n =
                parse_i18n_field(&candidate_presentation.i18n, "description");
            let alias_i18n =
                parse_i18n_field(&candidate_presentation.i18n, "alias");

            let candidate_name = name_i18n
                .as_ref()
                .and_then(|i18n| i18n.get(&default_language))
                .and_then(|name| name.clone());
            let candidate_alias = alias_i18n
                .as_ref()
                .and_then(|i18n| i18n.get(&default_language))
                .and_then(|alias| alias.clone());

            Ok(ballot::Candidate {
                id: candidate.id.clone(),
                tenant_id: (candidate.tenant_id.clone()),
                election_event_id: (candidate.election_event_id.clone()),
                election_id: (contest.election_id.clone()),
                contest_id: (contest.id.clone()),
                name: candidate_name.clone(),
                name_i18n,
                description: candidate.description.clone(),
                description_i18n,
                alias: candidate_alias.clone(),
                alias_i18n: alias_i18n,
                candidate_type: candidate.r#type.clone(),
                presentation: Some(candidate_presentation),
                annotations: candidate
                    .annotations
                    .clone()
                    .map(|value| deserialize_value(value))
                    .transpose()?,
            })
        })
        .collect::<Result<Vec<ballot::Candidate>>>()?;

    let counting_algorithm = CountingAlgType::from_str(
        &contest.counting_algorithm.clone().unwrap_or_default(),
    )
    .map_err(|err| {
        anyhow!(
            "Error parsing CountingAlgorithm from: {:?}. Error: {err:?}",
            contest.counting_algorithm
        )
    })?;

    let contest_name = name_i18n
        .as_ref()
        .and_then(|i18n| i18n.get(&default_language))
        .and_then(|name| name.clone());
    let contest_alias = alias_i18n
        .as_ref()
        .and_then(|i18n| i18n.get(&default_language))
        .and_then(|alias| alias.clone());

    // Extract tie_breaking_policy from tally_configuration JSON
    let tie_breaking_policy = contest
        .tally_configuration
        .as_ref()
        .and_then(|config| config.get("tie_breaking_policy"))
        .and_then(|policy| {
            serde_json::from_value::<TieBreakingPolicy>(policy.clone()).ok()
        });

    Ok(ballot::Contest {
        id: contest.id.clone(),
        external_id: contest.external_id,
        tenant_id: (contest.tenant_id),
        election_event_id: (contest.election_event_id),
        election_id: (contest.election_id.clone()),
        name: contest_name,
        name_i18n,
        description: contest.description,
        description_i18n,
        alias: contest_alias.clone(),
        alias_i18n,
        max_votes: (contest.max_votes.unwrap_or(0)),
        min_votes: (contest.min_votes.unwrap_or(0)),
        winning_candidates_num: contest.winning_candidates_num.unwrap_or(1),
        voting_type: contest.voting_type,
        counting_algorithm: Some(counting_algorithm),
        is_encrypted: (contest.is_encrypted.unwrap_or(false)),
        is_acclaimed: contest.is_acclaimed,
        candidates,
        presentation: Some(contest_presentation),
        created_at: contest.created_at.map(|date| date.to_rfc3339()),
        annotations: contest
            .annotations
            .clone()
            .map(|value| deserialize_value(value))
            .transpose()?,
        tie_breaking_policy,
    })
}

/// Which contests an area votes on, per election.
///
/// Lifted out of `windmill::services::ballot_styles::ballot_style`, which is
/// still its only production caller — it sits here because generating a ballot
/// style is now two steps rather than one, and the second is
/// [`create_ballot_style`], already here. A preview that resolved areas its own
/// way would show a voter contests they will not get, or hide ones they will,
/// and the divergence would be invisible until election day.
///
/// Inheritance is the point: an `area_contest` row on an ancestor puts that
/// contest on every descendant's ballot, which is how districting works. So the
/// path from the root down to `area` is walked, not just the area itself.
///
/// `election_ids` bounds the answer to the elections being published. windmill
/// takes them from the `ballot_publication` row; a preview passes every election
/// in the plan.
#[cfg(feature = "areas")]
pub fn elections_contests_for_area(
    area: &hasura_types::Area,
    areas_tree: &TreeNode,
    election_ids: &[String],
    contests_map: &HashMap<String, hasura_types::Contest>,
    area_contests_map: &HashMap<String, hasura_types::AreaContest>,
) -> Result<HashMap<String, HashSet<String>>> {
    AreaContestIndex::new(areas_tree, contests_map, area_contests_map)
        .elections_contests(&area.id, election_ids)
}

/// An event's areas and area-contest links, indexed once so that resolving
/// an area's contests reads only the rows of that area and its ancestors.
/// Use it when resolving many areas of the same event.
#[cfg(feature = "areas")]
pub struct AreaContestIndex<'a> {
    contests: &'a HashMap<String, hasura_types::Contest>,
    contests_by_area: HashMap<&'a str, Vec<&'a str>>,
    /// Each area with its ancestors, from the root down.
    area_paths: HashMap<&'a str, Vec<&'a str>>,
}

#[cfg(feature = "areas")]
impl<'a> AreaContestIndex<'a> {
    pub fn new(
        areas_tree: &'a TreeNode,
        contests_map: &'a HashMap<String, hasura_types::Contest>,
        area_contests_map: &'a HashMap<String, hasura_types::AreaContest>,
    ) -> Self {
        let mut contests_by_area: HashMap<&str, Vec<&str>> = HashMap::new();
        for area_contest in area_contests_map.values() {
            contests_by_area
                .entry(area_contest.area_id.as_str())
                .or_default()
                .push(area_contest.contest_id.as_str());
        }
        let mut area_paths = HashMap::new();
        let mut pending: Vec<(&TreeNode, Vec<&str>)> =
            vec![(areas_tree, Vec::new())];
        while let Some((node, mut path)) = pending.pop() {
            if let Some(area) = &node.area {
                path.push(area.id.as_str());
                area_paths.insert(area.id.as_str(), path.clone());
            }
            for child in &node.children {
                pending.push((child, path.clone()));
            }
        }
        AreaContestIndex {
            contests: contests_map,
            contests_by_area,
            area_paths,
        }
    }

    /// The contests of `election_ids` that apply to the area, including
    /// those of its ancestors, grouped by election.
    pub fn elections_contests(
        &self,
        area_id: &str,
        election_ids: &[String],
    ) -> Result<HashMap<String, HashSet<String>>> {
        if election_ids.is_empty() {
            return Err(anyhow!("No election ids"));
        }
        let path = self
            .area_paths
            .get(area_id)
            .ok_or(anyhow!("area not found in tree"))?;

        let mut election_contest_map: HashMap<String, HashSet<String>> =
            HashMap::new();

        for contest_id in path
            .iter()
            .filter_map(|area| self.contests_by_area.get(area))
            .flatten()
        {
            // A dangling area_contest is skipped rather than fatal. windmill
            // logs it and carries on, because one bad row should not stop a
            // whole publication; the shared validation reports it as a
            // problem where somebody can act on it.
            let Some(contest) = self.contests.get(*contest_id) else {
                continue;
            };
            if !election_ids.contains(&contest.election_id) {
                continue;
            }
            election_contest_map
                .entry(contest.election_id.clone())
                .or_default()
                .insert(contest.id.clone());
        }

        Ok(election_contest_map)
    }
}

#[cfg(all(test, feature = "areas"))]
mod area_contest_index_tests {
    use super::*;
    use serde_json::json;

    fn row<T: serde::de::DeserializeOwned>(fields: serde_json::Value) -> T {
        let mut row =
            json!({"tenant_id": "tenant", "election_event_id": "event"});
        row.as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        serde_json::from_value(row).unwrap()
    }

    /// Areas `root` > `child` > `leaf` and `other`, with contests of
    /// elections `e1`, `e2` and `e3`, and a link to a removed contest.
    struct Event {
        tree: TreeNode,
        contests: HashMap<String, hasura_types::Contest>,
        area_contests: HashMap<String, hasura_types::AreaContest>,
    }

    fn event() -> Event {
        let areas: Vec<hasura_types::Area> = [
            ("root", None),
            ("child", Some("root")),
            ("leaf", Some("child")),
            ("other", None),
        ]
        .into_iter()
        .map(|(id, parent)| row(json!({"id": id, "parent_id": parent})))
        .collect();
        let contests = [
            ("root-e1", "e1"),
            ("leaf-e1", "e1"),
            ("child-e2", "e2"),
            ("leaf-e3", "e3"),
        ]
        .into_iter()
        .map(|(id, election)| {
            (
                id.to_owned(),
                row(json!({"id": id, "election_id": election})),
            )
        })
        .collect();
        let area_contests = [
            ("root", "root-e1"),
            ("leaf", "leaf-e1"),
            ("child", "child-e2"),
            ("leaf", "leaf-e3"),
            ("leaf", "removed"),
        ]
        .into_iter()
        .map(|(area, contest)| {
            let id = format!("{area}-{contest}");
            let link = hasura_types::AreaContest {
                id: id.clone(),
                area_id: area.into(),
                contest_id: contest.into(),
            };
            (id, link)
        })
        .collect();
        Event {
            tree: TreeNode::from_areas(
                areas.iter().map(|area| area.into()).collect(),
            )
            .unwrap(),
            contests,
            area_contests,
        }
    }

    fn sorted<'a>(ids: impl IntoIterator<Item = &'a String>) -> Vec<&'a str> {
        let mut ids: Vec<&str> = ids.into_iter().map(String::as_str).collect();
        ids.sort();
        ids
    }

    fn elections(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| id.to_string()).collect()
    }

    #[test]
    fn an_area_gets_its_own_and_its_ancestors_contests_of_the_elections() {
        let event = event();
        let index = AreaContestIndex::new(
            &event.tree,
            &event.contests,
            &event.area_contests,
        );
        let wanted = elections(&["e1", "e2"]);

        let contests = index.elections_contests("leaf", &wanted).unwrap();
        assert_eq!(sorted(contests.keys()), ["e1", "e2"]);
        assert_eq!(sorted(&contests["e1"]), ["leaf-e1", "root-e1"]);
        assert_eq!(sorted(&contests["e2"]), ["child-e2"]);

        let contests = index.elections_contests("child", &wanted).unwrap();
        assert_eq!(sorted(&contests["e1"]), ["root-e1"]);
        assert!(index
            .elections_contests("other", &wanted)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn an_area_outside_the_tree_or_no_elections_is_an_error() {
        let event = event();
        let index = AreaContestIndex::new(
            &event.tree,
            &event.contests,
            &event.area_contests,
        );
        let error = index
            .elections_contests("unknown", &elections(&["e1"]))
            .unwrap_err();
        assert_eq!(error.to_string(), "area not found in tree");
        let error = index.elections_contests("leaf", &[]).unwrap_err();
        assert_eq!(error.to_string(), "No election ids");
    }

    #[test]
    fn resolving_one_area_matches_the_index() {
        let event = event();
        let index = AreaContestIndex::new(
            &event.tree,
            &event.contests,
            &event.area_contests,
        );
        let wanted = elections(&["e1", "e2", "e3"]);
        let area: hasura_types::Area = row(json!({"id": "leaf"}));
        assert_eq!(
            elections_contests_for_area(
                &area,
                &event.tree,
                &wanted,
                &event.contests,
                &event.area_contests,
            )
            .unwrap(),
            index.elections_contests("leaf", &wanted).unwrap()
        );
    }
}

#[cfg(test)]
mod contest_external_id_tests {
    use super::*;

    #[test]
    fn contest_external_id_is_published_and_serialized_in_signed_bytes() {
        let legacy = serde_json::json!({
            "id": "contest-id", "tenant_id": "tenant-id",
            "election_event_id": "event-id", "election_id": "election-id",
            "counting_algorithm": "plurality-at-large"
        });
        let old_contest = create_contest(
            serde_json::from_value(legacy.clone()).unwrap(),
            vec![],
            "en".into(),
        )
        .unwrap();
        let old_json = serde_json::to_value(&old_contest).unwrap();
        assert!(old_json.get("external_id").is_none());
        let old_roundtrip: ballot::Contest =
            serde_json::from_value(old_json.clone()).unwrap();
        assert_eq!(serde_json::to_value(old_roundtrip).unwrap(), old_json);

        let mut imported = legacy;
        imported["external_id"] = serde_json::json!("1001");
        let published = create_contest(
            serde_json::from_value(imported).unwrap(),
            vec![],
            "en".into(),
        )
        .unwrap();
        let published_json = serde_json::to_value(&published).unwrap();
        assert_eq!(published_json["external_id"], "1001");
        let roundtrip: ballot::Contest =
            serde_json::from_value(published_json).unwrap();
        assert_eq!(
            serde_json::to_value(&roundtrip).unwrap()["external_id"],
            "1001"
        );
        let signed_bytes = borsh::to_vec(&roundtrip).unwrap();
        assert_ne!(signed_bytes, borsh::to_vec(&old_contest).unwrap());
        let restored: ballot::Contest =
            borsh::from_slice(&signed_bytes).unwrap();
        assert_eq!(restored.external_id.as_deref(), Some("1001"));
    }
}
