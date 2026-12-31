// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The import document of a generated election, built from the fixture
//! template as the other battery elections are: one election, the generated
//! contests, candidates and areas, and every contest on every area's ballot.

use serde_json::{json, Value as Json};

use super::model::{Algorithm, CandidateKind, Election};
use crate::libraries::fixtures::{self, set_name};
use crate::libraries::py;

/// `election_event.presentation.weighted_voting_policy` when areas carry weights.
const AREAS_WEIGHTED: &str = "areas-weighted-voting";
/// `contest.voting_type` of a ranked contest.
const PREFERENTIAL: &str = "preferential";
/// `contest.voting_type` of a plurality contest.
const NON_PREFERENTIAL: &str = "non-preferential";
/// `election_event.presentation.contest_encryption_policy`.
const SINGLE_CONTEST: &str = "single-contest";

/// An import document and the ids it gave the election's parts.
#[derive(Clone, Debug)]
pub struct Document {
    /// The import document.
    pub json: Json,
    /// The tenant's id.
    pub tenant: String,
    /// The event's id.
    pub event: String,
    /// The election's id.
    pub election: String,
    /// Each contest's id.
    pub contests: Vec<String>,
    /// Each contest's candidates' ids.
    pub candidates: Vec<Vec<String>>,
    /// Each area's id.
    pub areas: Vec<String>,
}

fn template_item(document: &Json, key: &str) -> Result<Json, String> {
    document
        .get(key)
        .and_then(|items| items.get(0))
        .cloned()
        .ok_or_else(|| format!("the fixture has no {key}"))
}

fn text(document: &Json, pointer: &str) -> Result<String, String> {
    document
        .pointer(pointer)
        .and_then(Json::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("the fixture has no {pointer}"))
}

/// The import document of `election`, for a voting portal at `portal_url`;
/// `tag` names the event.
///
/// # Errors
/// When the fixture template cannot be read.
pub fn build(election: &Election, portal_url: &str, tag: &str) -> Result<Document, String> {
    let council = fixtures::council_event(portal_url, tag).map_err(|error| format!("{error:#}"))?;
    build_from(council, election)
}

/// `election` in place of the one-contest election of a council event document.
///
/// # Errors
/// When the document has no contest, candidate or area to copy.
pub fn build_from(mut json: Json, election: &Election) -> Result<Document, String> {
    let tenant = text(&json, "/election_event/tenant_id")?;
    let event = text(&json, "/election_event/id")?;
    let election_id = text(&json, "/elections/0/id")?;
    let contest_template = template_item(&json, "contests")?;
    let candidate_template = template_item(&json, "candidates")?;
    let area_template = template_item(&json, "areas")?;

    let weighted = election.areas.iter().any(|area| area.weight.is_some());
    let presentation = &mut json["election_event"]["presentation"];
    presentation["contest_encryption_policy"] = json!(SINGLE_CONTEST);
    if weighted {
        presentation["weighted_voting_policy"] = json!(AREAS_WEIGHTED);
    }

    let areas: Vec<String> = election.areas.iter().map(|_| py::uuid4()).collect();
    let mut area_items = Vec::new();
    for (index, area) in election.areas.iter().enumerate() {
        let mut item = area_template.clone();
        item["id"] = json!(areas.get(index));
        item["name"] = json!(area.name);
        item["description"] = json!(format!("{} ward", area.name));
        item["parent_id"] = json!(area.parent.and_then(|parent| areas.get(parent)));
        item["annotations"] = match area.weight {
            Some(weight) => json!({ "weight": weight }),
            None => Json::Null,
        };
        area_items.push(item);
    }

    let mut contests = Vec::new();
    let mut candidates = Vec::new();
    let mut contest_items = Vec::new();
    let mut candidate_items = Vec::new();
    let mut links = Vec::new();
    for contest in &election.contests {
        let id = py::uuid4();
        let mut item = contest_template.clone();
        item["id"] = json!(id);
        set_name(&mut item, &contest.name);
        let ranked = contest.algorithm == Algorithm::InstantRunoff;
        item["counting_algorithm"] = json!(contest.algorithm.as_str());
        item["voting_type"] = json!(if ranked {
            PREFERENTIAL
        } else {
            NON_PREFERENTIAL
        });
        item["min_votes"] = json!(contest.min_votes);
        item["max_votes"] = json!(contest.max_votes);
        item["winning_candidates_num"] = json!(contest.seats);
        item["description"] = json!("");
        item["tally_configuration"] =
            json!({ "tie_breaking_policy": contest.policies.tie_breaking.as_str() });
        let policies = &contest.policies;
        let presentation = &mut item["presentation"];
        presentation["invalid_vote_policy"] = json!(policies.invalid.as_str());
        presentation["over_vote_policy"] = json!(policies.over.as_str());
        presentation["under_vote_policy"] = json!(policies.under.as_str());
        presentation["blank_vote_policy"] = json!(policies.blank.as_str());
        presentation["duplicated_rank_policy"] = json!(policies.duplicates.as_str());
        presentation["preference_gaps_policy"] = json!(policies.gaps.as_str());
        if contest.writes_in() {
            presentation["allow_writeins"] = json!(true);
        }
        contest_items.push(item);
        let mut ids = Vec::new();
        for candidate in &contest.candidates {
            let candidate_id = py::uuid4();
            let mut entry = candidate_template.clone();
            entry["id"] = json!(candidate_id);
            entry["contest_id"] = json!(id);
            set_name(&mut entry, &candidate.name);
            entry["presentation"]["is_explicit_blank"] =
                json!(candidate.kind == CandidateKind::ExplicitBlank);
            entry["presentation"]["is_write_in"] = json!(candidate.kind == CandidateKind::WriteIn);
            candidate_items.push(entry);
            ids.push(candidate_id);
        }
        for area in &areas {
            links.push(json!({ "id": py::uuid4(), "area_id": area, "contest_id": id }));
        }
        contests.push(id);
        candidates.push(ids);
    }
    json["areas"] = Json::Array(area_items);
    json["contests"] = Json::Array(contest_items);
    json["candidates"] = Json::Array(candidate_items);
    json["area_contests"] = Json::Array(links);
    Ok(Document {
        json,
        tenant,
        event,
        election: election_id,
        contests,
        candidates,
        areas,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::libraries::fixtures::repository_root;
    use crate::libraries::random_election::generate::{generate, Plan};

    #[test]
    fn every_part_of_the_election_is_in_the_document() {
        let plan = Plan::load(&repository_root(), "ovcs").expect("plan");
        let election = generate(&plan, 11, "ovcs").expect("election");
        let document = build(&election, "http://127.0.0.1:3000", "t").expect("document");
        let json = &document.json;
        assert_eq!(
            json["contests"].as_array().map(Vec::len),
            Some(election.contests.len())
        );
        assert_eq!(
            json["areas"].as_array().map(Vec::len),
            Some(election.areas.len())
        );
        assert_eq!(
            json["area_contests"].as_array().map(Vec::len),
            Some(election.areas.len() * election.contests.len())
        );
        let candidates: usize = election.contests.iter().map(|c| c.candidates.len()).sum();
        assert_eq!(
            json["candidates"].as_array().map(Vec::len),
            Some(candidates)
        );
        let first = &election.contests[0];
        assert_eq!(json["contests"][0]["max_votes"], json!(first.max_votes));
        assert_eq!(
            json["contests"][0]["presentation"]["blank_vote_policy"],
            json!(first.policies.blank.as_str())
        );
        assert_eq!(
            fixtures::display_name(&json["contests"][0]),
            Some(first.name.as_str())
        );
    }
}
