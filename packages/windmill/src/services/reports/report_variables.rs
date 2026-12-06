use crate::postgres::area::{get_area_by_id, get_areas_by_election_id};
// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use super::approved_templates::approved_templates_for;
use super::generation::annotate_template_data;
use crate::postgres::configuration_packages::manifest_of_event;
use crate::postgres::election::get_election_by_id;
use crate::postgres::reports::ReportType;
use crate::postgres::results_area_contest::get_results_area_contest;
use crate::postgres::results_election::{
    get_election_results, get_results_election_by_results_event_id,
};
use crate::postgres::tally_session::get_tally_sessions_by_election_event_id;
use crate::postgres::tally_session_execution::get_tally_session_executions;
use crate::postgres::template::get_template_by_alias;
use crate::services::consolidation::eml_generator::ValidateAnnotations;
use crate::services::election_dates::get_election_dates;
use crate::services::election_event_status::get_election_event_status;
use crate::services::users::{
    count_keycloak_enabled_users, count_keycloak_enabled_users_by_attrs, AttributesFilterBy,
    AttributesFilterOption,
};
use crate::types::miru_plugin::MiruSbeiUser;
use anyhow::{anyhow, Context, Result};
use deadpool_postgres::Transaction;
use sequent_core::ballot::StringifiedPeriodDates;
use sequent_core::election_config::manifest::{
    report_settings_for, report_stamp_for_election, sha256_hex, ConfigurationStamp,
};
use sequent_core::services::translations::{Alias, Name};
use sequent_core::types::hasura::core::{Area, Election, ElectionEvent};
use sequent_core::types::keycloak::AREA_ID_ATTR_NAME;
use sequent_core::types::scheduled_event::ScheduledEvent;
use sequent_core::util::temp_path::*;
use sequent_core::util::version::{ENV_VAR_APP_HASH, ENV_VAR_APP_VERSION};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::env;
use tracing::{instrument, warn};
use voting_crypto::hash::hash_b64;
// re-export for easy refactor:
pub use crate::services::users::{VALIDATE_ID_ATTR_NAME, VALIDATE_ID_REGISTERED_VOTER};
pub use sequent_core::util::date_time::get_date_and_time;

pub const DEFULT_CHAIRPERSON: &str = "Chairperson";
pub const DEFULT_POLL_CLERK: &str = "Poll Clerk";
pub const DEFULT_THIRD_MEMBER: &str = "Third Member";

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ExecutionAnnotations {
    pub date_printed: String,
    pub report_hash: String,
    pub app_version: String,
    pub software_version: String,
    pub app_hash: String,
    pub executer_username: Option<String>,
    pub results_hash: Option<String>,
}

/// Where a template's data keeps what a report says about its generation.
pub const EXECUTION_ANNOTATIONS: &str = "execution_annotations";
pub const CONFIGURATION_REVISION: &str = "configuration_revision";
pub const CONFIGURATION_MANIFEST_SHA256: &str = "configuration_manifest_sha256";
pub const CONFIGURATION_TEMPLATE_SHA256: &str = "configuration_template_sha256";

/// The stamp of a `report_type` report drawn with `template`, for an event
/// imported from a signed configuration package: `None` for any other event,
/// and a refusal when neither the configuration package nor the newest
/// executed configuration approval covering the report approved that
/// template (meta#15657). `election_id` is the Post of a report of one Post,
/// `None` for a report of the whole event, which only an event-level
/// approval covers.
#[instrument(err, skip(hasura_transaction, template))]
pub async fn configuration_stamp(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    election_id: Option<&str>,
    report_type: &ReportType,
    template: &str,
) -> Result<Option<ConfigurationStamp>> {
    let Some((manifest, manifest_sha256)) =
        manifest_of_event(hasura_transaction, tenant_id, election_event_id).await?
    else {
        return Ok(None);
    };
    let report_type = report_type.to_string();
    // The configuration names a report's election by its external id: the
    // import gave the election the id the platform knows it by. An election
    // without one is checked as a report of the event, against every design
    // the configuration sets for the type when it sets none event-wide.
    let election_external_id = match election_id {
        Some(election_id) => get_election_by_id(
            hasura_transaction,
            tenant_id,
            election_event_id,
            election_id,
        )
        .await?
        .and_then(|election| election.external_id),
        None => None,
    };
    let settings = report_settings_for(&manifest, &report_type, election_external_id.as_deref());
    // The templates the configuration names for this report, as stored: a
    // design signed as a stored-template JSON cell is checked against that
    // cell, rebuilt from the stored template (meta#15656).
    let aliases: HashSet<&str> = settings
        .iter()
        .filter_map(|setting| setting.template.as_deref())
        .collect();
    let mut stored = Vec::new();
    for alias in &aliases {
        if let Some(row) = get_template_by_alias(hasura_transaction, tenant_id, alias).await? {
            stored.push(row.template);
        }
    }
    // The digests the newest executed approvals covering this report signed
    // for those templates: a template edited and approved since the package
    // passes without a new one.
    let approvals = approved_templates_for(
        hasura_transaction,
        tenant_id,
        election_event_id,
        election_id,
    )
    .await?;
    let also_approved: Vec<String> = aliases
        .iter()
        .filter_map(|alias| approvals.get(*alias))
        .flatten()
        .cloned()
        .collect();
    report_stamp_for_election(
        &manifest,
        &manifest_sha256,
        &report_type,
        election_external_id.as_deref(),
        template,
        &stored,
        &also_approved,
    )
    .map(Some)
    .map_err(|problem| anyhow!(problem.message))
}

/// The stamp of a report generated without a template, such as a CSV
/// export: it names the configuration, and its template digest is the
/// digest of no template at all.
#[instrument(err, skip(hasura_transaction))]
pub async fn configuration_stamp_without_template(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<Option<ConfigurationStamp>> {
    Ok(
        manifest_of_event(hasura_transaction, tenant_id, election_event_id)
            .await?
            .map(|(manifest, manifest_sha256)| ConfigurationStamp {
                external_id: manifest.configuration.external_id,
                revision: manifest.configuration.revision,
                manifest_sha256,
                template_sha256: sha256_hex(&[]),
            }),
    )
}

/// The stamp as the execution annotations of a report name it.
pub fn configuration_annotations(stamp: &ConfigurationStamp) -> [(&'static str, String); 3] {
    [
        (CONFIGURATION_REVISION, stamp.revision.to_string()),
        (CONFIGURATION_MANIFEST_SHA256, stamp.manifest_sha256.clone()),
        (CONFIGURATION_TEMPLATE_SHA256, stamp.template_sha256.clone()),
    ]
}

/// Adds the stamp to a template's data under `execution_annotations`, beside
/// what the report already says there.
pub fn stamp_template_data(data: &mut Map<String, Value>, stamp: &ConfigurationStamp) {
    annotate_template_data(data, configuration_annotations(stamp));
}

/// The installed release (e.g. `v11.0.0-rc.49`), where a deployment names
/// one beside `APP_VERSION`, the release line imports and exports check.
pub const ENV_VAR_APP_RELEASE: &str = "APP_RELEASE";
/// What a report prints for a value the platform does not provide.
pub const UNKNOWN_PLATFORM_VALUE: &str = "-";
pub const SOFTWARE_VERSION: &str = "software_version";
pub const APP_VERSION: &str = "app_version";
pub const APP_HASH: &str = "app_hash";

/// A value as a deployment gives it: none when unset, blank, or still a
/// placeholder no deploy substituted.
fn provided(value: Option<String>) -> Option<String> {
    let value = value?.trim().to_string();
    let placeholder = value.starts_with("__") && value.ends_with("__");
    (!value.is_empty() && !placeholder).then_some(value)
}

/// The software version reports print: the installed release, or else the
/// release line.
pub fn software_version_from(release: Option<String>, version: Option<String>) -> Option<String> {
    provided(release).or_else(|| provided(version))
}

/// The system hash reports print: the running image's hash.
pub fn system_hash_from(hash: Option<String>) -> Option<String> {
    provided(hash)
}

fn or_unknown(value: Option<String>, what: &str, variables: &str) -> String {
    value.unwrap_or_else(|| {
        warn!("The report prints {what} as {UNKNOWN_PLATFORM_VALUE}: the deployment sets none of {variables}");
        UNKNOWN_PLATFORM_VALUE.to_string()
    })
}

/// The running image's hash (`APP_HASH`), or "-", logged, when there is none.
pub fn get_app_hash() -> String {
    or_unknown(
        system_hash_from(env::var(ENV_VAR_APP_HASH).ok()),
        "the system hash",
        ENV_VAR_APP_HASH,
    )
}

/// The running release (`APP_RELEASE`, else `APP_VERSION`), or "-", logged,
/// when there is none.
pub fn get_app_version() -> String {
    or_unknown(
        software_version_from(
            env::var(ENV_VAR_APP_RELEASE).ok(),
            env::var(ENV_VAR_APP_VERSION).ok(),
        ),
        "the software version",
        "APP_RELEASE, APP_VERSION",
    )
}

/// What every report says about the platform that generated it, as its
/// execution annotations name it.
pub fn platform_annotations() -> [(&'static str, String); 3] {
    let version = get_app_version();
    [
        (SOFTWARE_VERSION, version.clone()),
        (APP_VERSION, version),
        (APP_HASH, get_app_hash()),
    ]
}

/// Adds the platform's version and hash to a template's data under
/// `execution_annotations`, beside what the report already says there.
pub fn platform_template_data(data: &mut Map<String, Value>) {
    annotate_template_data(data, platform_annotations());
}

#[derive(Debug)]
pub struct ElectionVotesData {
    pub registered_voters: Option<i64>,
    pub total_ballots: Option<i64>,
    pub voters_turnout: Option<f64>,
}

#[instrument(err, skip_all)]
pub async fn generate_election_votes_data(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    election_id: &str,
) -> Result<ElectionVotesData> {
    let areas = get_areas_by_election_id(
        hasura_transaction,
        tenant_id,
        election_event_id,
        election_id,
    )
    .await
    .with_context(|| "Can't find areas")?;

    let registered_voters: i64 = areas
        .iter()
        .map(|area| {
            area.get_annotations_or_empty_values()
                .map(|annotations| annotations.registered_voters)
        })
        .collect::<Result<Vec<i64>>>()?
        .iter()
        .sum();
    // Fetch last election results created from tally session
    let election_results = get_election_results(
        hasura_transaction,
        tenant_id,
        election_event_id,
        election_id,
    )
    .await
    .map_err(|e| anyhow!("Error fetching election results: {:?}", e))?;

    if let Some(result) = election_results.get(0) {
        let total_ballots = result.total_voters;
        let voters_turnout = if let Some(total_ballots) = total_ballots {
            calc_voters_turnout(total_ballots, registered_voters)?
        } else {
            None
        };

        Ok(ElectionVotesData {
            registered_voters: Some(registered_voters),
            total_ballots,
            voters_turnout,
        })
    } else {
        Ok(ElectionVotesData {
            registered_voters: None,
            total_ballots: None,
            voters_turnout: None,
        })
    }
}

#[instrument(err, skip_all)]
pub async fn generate_election_area_votes_data(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    election_id: &str,
    area_id: &str,
    contest_id: Option<&str>,
) -> Result<ElectionVotesData> {
    let area = get_area_by_id(hasura_transaction, tenant_id, area_id)
        .await?
        .ok_or(anyhow!("Can't find election"))?;
    let registered_voters = area
        .get_annotations_or_empty_values()
        .map(|annotations| annotations.registered_voters)
        .ok();
    // Fetch last election results created from tally session
    let area_results = get_results_area_contest(
        hasura_transaction,
        tenant_id,
        election_event_id,
        election_id,
        contest_id,
        area_id,
    )
    .await
    .map_err(|e| anyhow!("Error fetching election results: {:?}", e))?;

    if let Some(result) = area_results {
        let total_ballots = result.total_votes;
        let voters_turnout = if let (Some(registered_voters), Some(total_ballots)) =
            (registered_voters.clone(), total_ballots)
        {
            calc_voters_turnout(total_ballots, registered_voters)?
        } else {
            None
        };

        Ok(ElectionVotesData {
            registered_voters,
            total_ballots,
            voters_turnout,
        })
    } else {
        Ok(ElectionVotesData {
            registered_voters: None,
            total_ballots: None,
            voters_turnout: None,
        })
    }
}

#[instrument(err, skip_all)]
pub fn calc_voters_turnout(total_ballots: i64, registered_voters: i64) -> Result<Option<f64>> {
    if registered_voters == 0 {
        return Ok(Some(0.0));
    }

    let turnout = (total_ballots as f64 / registered_voters as f64) * 100.0;
    Ok(Some(turnout.clamp(0.0, 100.0)))
}

#[instrument(err, skip_all)]
pub async fn get_total_number_of_registered_voters_for_area_id(
    keycloak_transaction: &Transaction<'_>,
    realm: &str,
    area_id: &str,
) -> Result<i64> {
    let mut attributes: HashMap<String, AttributesFilterOption> = HashMap::new();
    attributes.insert(
        AREA_ID_ATTR_NAME.to_string(),
        AttributesFilterOption {
            value: area_id.to_string(),
            filter_by: AttributesFilterBy::IsEqual,
        },
    );

    attributes.insert(
        VALIDATE_ID_ATTR_NAME.to_string(),
        AttributesFilterOption {
            value: VALIDATE_ID_REGISTERED_VOTER.to_string(),
            filter_by: AttributesFilterBy::IsEqual,
        },
    );
    let num_of_registered_voters_by_area_id =
        count_keycloak_enabled_users_by_attrs(&keycloak_transaction, &realm, Some(attributes))
            .await
            .map_err(|err| {
                anyhow!("Error getting count of enabled users by area_id attribute: {err}")
            })?;
    Ok(num_of_registered_voters_by_area_id)
}

#[instrument(err, skip_all)]
pub async fn get_total_number_of_registered_voters(
    keycloak_transaction: &Transaction<'_>,
    realm: &str,
) -> Result<i64> {
    let num_of_registered_voters = count_keycloak_enabled_users(&keycloak_transaction, &realm)
        .await
        .map_err(|err| anyhow!("Error getting count of enabled users: {err}"))?;
    Ok(num_of_registered_voters)
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ElectionData {
    pub geographical_region: String,
    pub voting_center: String,
    pub precinct_code: String,
    pub pollcenter_code: String,
    pub post: String,
}

#[instrument(err, skip_all)]
pub async fn extract_election_data(election: &Election) -> Result<ElectionData> {
    let annotations: crate::services::consolidation::eml_generator::MiruElectionAnnotations =
        election.get_annotations_or_empty_values()?;

    Ok(ElectionData {
        geographical_region: annotations.geographical_area.clone(),
        voting_center: annotations.post.clone(),
        precinct_code: annotations.precinct_code.clone(),
        pollcenter_code: annotations.pollcenter_code.clone(),
        post: annotations.post.clone(),
    })
}

pub struct ElectionEventAnnotation {
    pub sbei_users: Vec<MiruSbeiUser>,
}

#[instrument(err, skip_all)]
pub async fn extract_election_event_annotations(
    election_event: &ElectionEvent,
) -> Result<ElectionEventAnnotation> {
    let annotations: crate::services::consolidation::eml_generator::MiruElectionEventAnnotations =
        election_event.get_annotations_or_empty_values()?;

    Ok(ElectionEventAnnotation {
        sbei_users: annotations.sbei_users.clone(),
    })
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct InspectorData {
    pub role: String,
    pub name: String,
}

/// The SBEI members of an area: the election event's SBEI users whose ids
/// the area's annotations name, each once, in the event's order. Empty when
/// the area names none.
pub fn area_sbei_members(
    area_sbei_ids: &[String],
    sbei_users: &[MiruSbeiUser],
) -> Vec<InspectorData> {
    let mut seen_ids = HashSet::new();
    sbei_users
        .iter()
        .filter(|user| {
            area_sbei_ids.contains(&user.miru_id) && seen_ids.insert(user.miru_id.as_str())
        })
        .map(|user| InspectorData {
            role: user.miru_role.clone(),
            name: user.miru_name.clone(),
        })
        .collect()
}

pub struct AreaData {
    pub inspectors: Vec<InspectorData>,
    pub registered_voters: i64,
}

#[instrument(err, skip_all)]
pub async fn extract_area_data(
    area: &Area,
    election_event_sbei_users: Vec<MiruSbeiUser>,
) -> Result<AreaData> {
    let annotations = area.get_annotations_or_empty_values()?;

    let area_sbei_ids = annotations.sbei_ids.clone();

    let inspectors: Vec<InspectorData> = match (
        area_sbei_ids.is_empty(),
        election_event_sbei_users.is_empty(),
    ) {
        (false, false) => area_sbei_members(&area_sbei_ids, &election_event_sbei_users),
        _ => vec![
            InspectorData {
                role: "".to_string(),
                name: DEFULT_CHAIRPERSON.to_string(),
            },
            InspectorData {
                role: "".to_string(),
                name: DEFULT_POLL_CLERK.to_string(),
            },
            InspectorData {
                role: "".to_string(),
                name: DEFULT_THIRD_MEMBER.to_string(),
            },
        ],
    };

    Ok(AreaData {
        inspectors,
        registered_voters: annotations.registered_voters,
    })
}

#[instrument(err, skip(hasura_transaction))]
pub async fn get_results_hash(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    election_id: &str,
) -> Result<String> {
    let tally_sessions = get_tally_sessions_by_election_event_id(
        &hasura_transaction,
        &tenant_id,
        &election_event_id,
        false,
    )
    .await
    .map_err(|err| anyhow!("Error getting the tally sessions: {err:?}"))?;

    // filter tally sessions that holds the current election_id
    let tally_sessions = tally_sessions
        .into_iter()
        .filter(|tally_session| {
            tally_session
                .election_ids
                .as_ref()
                .map(|ids| ids.contains(&election_id.to_string()))
                .unwrap_or(false)
                && tally_session.tally_type.clone().unwrap_or_default()
                    == String::from("ELECTORAL_RESULTS")
        })
        .collect::<Vec<_>>();

    // the first tally session is the latest one
    let tally_session_id = if !tally_sessions.is_empty() {
        &tally_sessions[0].id
    } else {
        return Err(anyhow!("No tally session yet"));
    };

    let tally_session_executions = get_tally_session_executions(
        hasura_transaction,
        tenant_id,
        election_event_id,
        tally_session_id,
    )
    .await
    .map_err(|err| anyhow!("Error getting the tally session executions"))?;

    // the first execution is the latest one
    let tally_session_execution = tally_session_executions
        .first()
        .ok_or_else(|| anyhow!("No tally session executions found"))?;

    let results_event_id = tally_session_execution
        .results_event_id
        .clone()
        .ok_or_else(|| anyhow!("Missing results_event_id in tally session execution"))?; // here im failing

    let result_election = get_results_election_by_results_event_id(
        hasura_transaction,
        tenant_id,
        election_id,
        &results_event_id,
    )
    .await
    .map_err(|err| anyhow!("Error getting the results election: {err:?}"))?;

    let results_hash = result_election
        .annotations
        .and_then(|annotations| annotations.get("results_hash").cloned());

    let results_hash = results_hash
        .map(|hash| hash.to_string().replace("\"", " ").trim().to_string())
        .unwrap_or_default();

    Ok(results_hash)
}

#[instrument(err, skip_all)]
pub async fn get_report_hash(report_type: &str) -> Result<String> {
    let date_and_time = get_date_and_time();
    let report_date_time = format!("{}{}", report_type, date_and_time);
    let report_hash = hash_b64(report_date_time.as_bytes())
        .map_err(|err| anyhow!("Error hashing report hash: {err:?}"))?;
    Ok(report_hash)
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct UserDataElection {
    pub election_dates: StringifiedPeriodDates,
    pub election_name: String,
    pub election_annotations: ElectionData,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct UserDataElections {
    pub regions: Vec<(String, Vec<String>)>,
    pub elections: Vec<UserDataElection>,
}

#[instrument(err, skip_all)]
pub async fn process_elections(
    elections: Vec<Election>,
    scheduled_events: Vec<ScheduledEvent>,
) -> Result<UserDataElections> {
    let mut region_posts_map: HashMap<String, HashSet<String>> = HashMap::new();

    let mut elections_data: Vec<UserDataElection> = vec![];

    for election in elections {
        let election_general_data = extract_election_data(&election)
            .await
            .map_err(|err| anyhow!("Error extract election annotations {err}"))?;

        region_posts_map
            .entry(election_general_data.geographical_region.clone())
            .or_insert_with(HashSet::new)
            .insert(election_general_data.post.clone());

        let election_dates = get_election_dates(&election, scheduled_events.clone())
            .map_err(|e| anyhow::anyhow!("Error getting election dates {e}"))?;

        let default_language = election.get_default_language();
        let election_name = election
            .get_alias(&default_language)
            .unwrap_or(election.get_name(&default_language));

        elections_data.push(UserDataElection {
            election_dates,
            election_name: election_name,
            election_annotations: election_general_data,
        });
    }

    // Convert HashMap into a Vec<(String, Vec<String>)>
    let regions: Vec<(String, Vec<String>)> = region_posts_map
        .into_iter()
        .map(|(region, posts)| (region, posts.into_iter().collect()))
        .collect();

    Ok(UserDataElections {
        regions,
        elections: elections_data,
    })
}

#[cfg(test)]
mod configuration_stamp_tests {
    use super::*;
    use serde_json::json;

    fn stamp() -> ConfigurationStamp {
        ConfigurationStamp {
            external_id: "ov-2028".to_string(),
            revision: 3,
            manifest_sha256: "ab".repeat(32),
            template_sha256: "cd".repeat(32),
        }
    }

    fn data(value: Value) -> Map<String, Value> {
        match value {
            Value::Object(map) => map,
            other => panic!("not an object: {other}"),
        }
    }

    #[test]
    fn a_report_without_execution_annotations_gets_them_for_the_stamp() {
        let mut map = data(json!({"rendered_user_template": "<p>report</p>"}));
        stamp_template_data(&mut map, &stamp());
        assert_eq!(
            Value::Object(map),
            json!({
                "rendered_user_template": "<p>report</p>",
                "execution_annotations": {
                    "configuration_revision": "3",
                    "configuration_manifest_sha256": "ab".repeat(32),
                    "configuration_template_sha256": "cd".repeat(32),
                },
            })
        );
    }

    #[test]
    fn the_stamp_is_added_beside_what_the_report_already_says() {
        let mut map = data(json!({
            "execution_annotations": {"report_hash": "hash", "configuration_revision": "1"},
        }));
        stamp_template_data(&mut map, &stamp());
        let annotations = &map[EXECUTION_ANNOTATIONS];
        assert_eq!(annotations["report_hash"], "hash");
        assert_eq!(annotations[CONFIGURATION_REVISION], "3");
        assert_eq!(annotations[CONFIGURATION_MANIFEST_SHA256], "ab".repeat(32));
        assert_eq!(annotations[CONFIGURATION_TEMPLATE_SHA256], "cd".repeat(32));
    }

    #[test]
    fn annotations_that_are_not_an_object_are_replaced() {
        let mut map = data(json!({"execution_annotations": null}));
        stamp_template_data(&mut map, &stamp());
        assert_eq!(map[EXECUTION_ANNOTATIONS][CONFIGURATION_REVISION], "3");
    }
}

#[cfg(test)]
mod area_data_tests {
    use super::*;
    use serde_json::json;

    fn area(sbei_ids: &[&str]) -> Area {
        Area {
            id: "area".to_string(),
            tenant_id: "tenant".to_string(),
            election_event_id: "event".to_string(),
            created_at: None,
            last_updated_at: None,
            labels: None,
            annotations: Some(json!({
                "miru:area-ccs-servers": "[]",
                "miru:area-station-id": "90010001",
                "miru:area-station-name": "SPAIN",
                "miru:area-threshold": "2",
                "miru:area-trustee-users": serde_json::to_string(sbei_ids).unwrap(),
                "miru:area-country": "Spain",
                "miru:registered-voters": "1250",
            })),
            name: Some("Spain".to_string()),
            description: None,
            r#type: None,
            parent_id: None,
            presentation: None,
        }
    }

    fn sbei(miru_id: &str, role: &str, name: &str) -> MiruSbeiUser {
        MiruSbeiUser {
            username: miru_id.to_lowercase(),
            miru_id: miru_id.to_string(),
            miru_role: role.to_string(),
            miru_name: name.to_string(),
            miru_election_id: "9001".to_string(),
            certificate_fingerprint: None,
        }
    }

    #[tokio::test]
    async fn an_areas_inspectors_are_its_sbei_members_with_their_roles_once_each() {
        let users = vec![
            sbei("SBEI-01", "Chairperson", "Maria L. Santos"),
            sbei("SBEI-01", "Chairperson", "Maria L. Santos"),
            sbei("SBEI-02", "Poll Clerk", "Jose R. Dela Cruz"),
            sbei("SBEI-09", "Third Member", "Of another area"),
        ];
        let data = extract_area_data(&area(&["SBEI-01", "SBEI-02"]), users)
            .await
            .unwrap();
        assert_eq!(
            data.inspectors,
            vec![
                InspectorData {
                    role: "Chairperson".to_string(),
                    name: "Maria L. Santos".to_string(),
                },
                InspectorData {
                    role: "Poll Clerk".to_string(),
                    name: "Jose R. Dela Cruz".to_string(),
                },
            ]
        );
        assert_eq!(data.registered_voters, 1250);
    }

    #[tokio::test]
    async fn an_area_without_sbei_members_lists_the_three_default_roles() {
        let data = extract_area_data(&area(&[]), vec![]).await.unwrap();
        let names: Vec<&str> = data.inspectors.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(
            names,
            [DEFULT_CHAIRPERSON, DEFULT_POLL_CLERK, DEFULT_THIRD_MEMBER]
        );
    }

    #[test]
    fn an_areas_sbei_members_are_only_the_users_it_names() {
        let users = vec![
            sbei("SBEI-02", "Poll Clerk", "Jose R. Dela Cruz"),
            sbei("SBEI-01", "Chairperson", "Maria L. Santos"),
            sbei("SBEI-01", "Chairperson", "Maria L. Santos"),
        ];
        let ids = vec!["SBEI-01".to_string(), "SBEI-02".to_string()];
        let names: Vec<String> = area_sbei_members(&ids, &users)
            .into_iter()
            .map(|member| format!("{} ({})", member.name, member.role))
            .collect();
        assert_eq!(
            names,
            [
                "Jose R. Dela Cruz (Poll Clerk)",
                "Maria L. Santos (Chairperson)"
            ]
        );
        assert!(area_sbei_members(&[], &users).is_empty());
        assert!(area_sbei_members(&["SBEI-07".to_string()], &users).is_empty());
    }
}

/// meta#15598: every report prints the running release and image hash.
#[cfg(test)]
mod platform_tests {
    use super::*;
    use serde_json::json;

    fn some(value: &str) -> Option<String> {
        Some(value.to_string())
    }

    #[test]
    fn the_software_version_is_the_installed_release_before_the_release_line() {
        assert_eq!(
            software_version_from(some("v11.0.0-rc.49"), some("v11.0.0")),
            some("v11.0.0-rc.49")
        );
        assert_eq!(
            software_version_from(None, some("v11.0.0")),
            some("v11.0.0")
        );
        assert_eq!(
            software_version_from(some("  "), some("v11.0.0")),
            some("v11.0.0")
        );
    }

    #[test]
    fn a_placeholder_no_deploy_substituted_is_no_value() {
        assert_eq!(
            software_version_from(some("__SITE_RELEASE_VERSION__"), some("v11.0.0")),
            some("v11.0.0")
        );
        assert_eq!(system_hash_from(some("__SITE_RELEASE_HASH__")), None);
    }

    #[test]
    fn a_missing_value_is_none_and_printed_as_unknown() {
        assert_eq!(software_version_from(None, Some(String::new())), None);
        assert_eq!(system_hash_from(None), None);
        assert_eq!(system_hash_from(some(" ")), None);
        assert_eq!(system_hash_from(some("abc123")), some("abc123"));
        assert_eq!(
            or_unknown(None, "the system hash", ENV_VAR_APP_HASH),
            UNKNOWN_PLATFORM_VALUE
        );
    }

    #[test]
    fn the_platform_joins_what_the_report_already_says() {
        let mut map = json!({"execution_annotations": {"report_hash": "hash"}})
            .as_object()
            .unwrap()
            .clone();
        platform_template_data(&mut map);
        let annotations = map[EXECUTION_ANNOTATIONS].as_object().unwrap();
        assert_eq!(annotations["report_hash"], "hash");
        for name in [SOFTWARE_VERSION, APP_VERSION, APP_HASH] {
            assert!(annotations[name].is_string(), "{name} is missing");
        }
        assert_eq!(annotations[SOFTWARE_VERSION], annotations[APP_VERSION]);
    }
}
