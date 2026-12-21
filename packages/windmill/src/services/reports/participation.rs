// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use super::ov_who_voted::post_name;
use super::report_variables::{
    calc_voters_turnout, extract_election_data, get_app_hash, get_app_version, get_date_and_time,
    get_report_hash, ExecutionAnnotations,
};
use super::template_renderer::*;
use super::template_time::{election_presentation, event_presentation};
use super::transmission_report::{area_country, area_is_country};
use crate::postgres::area::get_areas_by_election_id;
use crate::postgres::election::{get_election_by_id, get_elections};
use crate::postgres::election_event::get_election_event_by_id;
use crate::postgres::reports::ReportType;
use crate::services::ballot_box_reads::get_event_ballot_box;
use crate::services::consolidation::eml_generator::ValidateAnnotations;
use crate::services::users::{
    count_keycloak_enabled_users, count_keycloak_enabled_voters_of_areas, count_keycloak_users,
    ListUsersFilter,
};
use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use deadpool_postgres::Transaction;
use sequent_core::services::keycloak::get_event_realm;
use sequent_core::services::translations::{Alias, Name};
use sequent_core::services::uuid_validation::parse_uuid_v4;
use sequent_core::time_zones::effective_time_zone;
use sequent_core::types::ceremonies::TallyType;
use sequent_core::types::hasura::core::Election;
use serde::{Deserialize, Serialize};
#[cfg(test)]
use serde_json::{Map, Value};
use tracing::instrument;
use uuid::Uuid;

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "snake_case")]
pub enum ParticipationReportScope {
    ElectionEvent,
    Election,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ParticipationReportStats {
    pub scope: ParticipationReportScope,
    pub tenant_id: String,
    pub election_event_id: String,
    pub election_id: Option<String>,
    pub election_event_name: String,
    pub election_name: Option<String>,
    pub generated_at: String,
    pub generated_timezone: String,
    pub total_voters: i64,
    pub voted_voters: i64,
    pub participation_percentage: f64,
    pub votes_count: i64,
    /// The Statistical Report: each Post's turnout and contest totals.
    #[serde(default)]
    pub posts: Vec<PostStatistics>,
    /// The country whose areas the report counts; every area when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub country: Option<String>,
}

/// A Statistical Report's top line: who could vote, who voted, their
/// turnout and the valid ballots.
#[derive(Debug, Clone, PartialEq)]
pub struct TopLine {
    pub total_voters: i64,
    pub voted_voters: i64,
    pub participation_percentage: f64,
    pub votes_count: i64,
}

impl TopLine {
    pub fn new(total_voters: i64, voted_voters: i64, votes_count: i64) -> Result<Self> {
        Ok(TopLine {
            total_voters,
            voted_voters,
            participation_percentage: calc_voters_turnout(voted_voters, total_voters)?
                .unwrap_or(0.0),
            votes_count,
        })
    }

    /// A country's top line (TOR 6.6.1): its Posts' figures in the
    /// country added together. A country none of the report's Posts has
    /// an area of is refused.
    pub fn of_country(country: &str, posts: &[PostFigures]) -> Result<Self> {
        if posts.is_empty() {
            return Err(anyhow!(
                "No area of country {country} in the report's Posts"
            ));
        }
        TopLine::new(
            posts
                .iter()
                .map(|post| post.statistics.registered_voters)
                .sum(),
            posts.iter().map(|post| post.statistics.voted_voters).sum(),
            posts.iter().map(|post| post.ballots).sum(),
        )
    }
}

/// A Post's statistics and the valid ballots cast in the areas it counts.
#[derive(Debug, Clone, PartialEq)]
pub struct PostFigures {
    pub statistics: PostStatistics,
    pub ballots: i64,
}

/// One Post's figures on the Statistical Report.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct PostStatistics {
    pub election_id: String,
    pub post: String,
    pub registered_voters: i64,
    pub voted_voters: i64,
    pub turnout_percentage: f64,
    /// The totals of the Post's newest results; empty before its tally.
    pub contests: Vec<ContestTotals>,
    /// The Post's figures per country, when the report asks for them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub countries: Vec<CountryStatistics>,
}

/// One country's figures within a Post on the Statistical Report.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct CountryStatistics {
    pub country: String,
    pub registered_voters: i64,
    pub voted_voters: i64,
    pub turnout_percentage: f64,
}

/// A Post's per-country figures from its areas' (country, registered,
/// voted): areas of one country are added together, and the countries are
/// ordered by name.
pub fn country_breakdown(areas: Vec<(String, i64, i64)>) -> Result<Vec<CountryStatistics>> {
    let mut totals: std::collections::BTreeMap<String, (i64, i64)> = Default::default();
    for (country, registered, voted) in areas {
        let entry = totals.entry(country).or_default();
        entry.0 += registered;
        entry.1 += voted;
    }
    totals
        .into_iter()
        .map(|(country, (registered_voters, voted_voters))| {
            Ok(CountryStatistics {
                country,
                registered_voters,
                voted_voters,
                turnout_percentage: calc_voters_turnout(voted_voters, registered_voters)?
                    .unwrap_or(0.0),
            })
        })
        .collect()
}

/// A contest's totals in a Post's newest tally results.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct ContestTotals {
    pub contest_id: String,
    pub name: String,
    pub total_votes: i64,
    pub valid_votes: i64,
    pub blank_votes: i64,
    pub invalid_votes: i64,
}

impl PostStatistics {
    pub fn new(
        election_id: String,
        post: String,
        registered_voters: i64,
        voted_voters: i64,
        mut contests: Vec<ContestTotals>,
    ) -> Result<Self> {
        contests.sort_by(|a, b| {
            a.name
                .cmp(&b.name)
                .then_with(|| a.contest_id.cmp(&b.contest_id))
        });
        Ok(PostStatistics {
            election_id,
            post,
            registered_voters,
            voted_voters,
            turnout_percentage: calc_voters_turnout(voted_voters, registered_voters)?
                .unwrap_or(0.0),
            contests,
            countries: vec![],
        })
    }
}

/// The newest Electoral Results tally that covered the Post.
const NEWEST_RESULTS: &str = "WITH newest AS (
         SELECT execution.results_event_id
         FROM sequent_backend.tally_session session
         JOIN sequent_backend.tally_session_execution execution
             ON execution.tenant_id = session.tenant_id
             AND execution.election_event_id = session.election_event_id
             AND execution.tally_session_id = session.id
         WHERE session.tenant_id = $1 AND session.election_event_id = $2
             AND COALESCE(session.tally_type, $4) = $4
             AND execution.results_event_id IS NOT NULL
             AND $3::uuid = ANY(session.election_ids)
         ORDER BY execution.created_at DESC NULLS LAST
         LIMIT 1
     )";

/// The contest totals of the newest Electoral Results tally that covered
/// the Post: of all its areas, or added up over the given ones.
#[instrument(skip(hasura_transaction), err)]
async fn newest_contest_totals(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    election_id: &str,
    area_ids: Option<&[String]>,
) -> Result<Vec<ContestTotals>> {
    let tenant = parse_uuid_v4(tenant_id).context("Invalid tenant id")?;
    let event = parse_uuid_v4(election_event_id).context("Invalid election event id")?;
    let election = parse_uuid_v4(election_id).context("Invalid election id")?;
    let tally_type = TallyType::ELECTORAL_RESULTS.to_string();
    let rows = match area_ids {
        None => hasura_transaction
            .query(
                &format!(
                    "{NEWEST_RESULTS}
                     SELECT contest.contest_id::text, COALESCE(contest.name, ''),
                         COALESCE(contest.total_votes, 0)::bigint,
                         COALESCE(contest.total_valid_votes, 0)::bigint,
                         COALESCE(contest.total_blank_votes, 0)::bigint,
                         COALESCE(contest.total_invalid_votes, 0)::bigint
                     FROM sequent_backend.results_contest contest
                     JOIN newest ON contest.results_event_id = newest.results_event_id
                     WHERE contest.tenant_id = $1 AND contest.election_event_id = $2
                         AND contest.election_id = $3"
                ),
                &[&tenant, &event, &election, &tally_type],
            )
            .await
            .context("Error reading the Post's newest contest results")?,
        Some(area_ids) => {
            let areas = area_ids
                .iter()
                .map(|area_id| parse_uuid_v4(area_id).context("Invalid area id"))
                .collect::<Result<Vec<Uuid>>>()?;
            hasura_transaction
                .query(
                    &format!(
                        "{NEWEST_RESULTS}
                         SELECT area.contest_id::text, COALESCE(MAX(contest.name), ''),
                             COALESCE(SUM(area.total_votes), 0)::bigint,
                             COALESCE(SUM(area.total_valid_votes), 0)::bigint,
                             COALESCE(SUM(area.total_blank_votes), 0)::bigint,
                             COALESCE(SUM(area.total_invalid_votes), 0)::bigint
                         FROM sequent_backend.results_area_contest area
                         JOIN newest ON area.results_event_id = newest.results_event_id
                         LEFT JOIN sequent_backend.results_contest contest
                             ON contest.tenant_id = area.tenant_id
                             AND contest.election_event_id = area.election_event_id
                             AND contest.election_id = area.election_id
                             AND contest.contest_id = area.contest_id
                             AND contest.results_event_id = area.results_event_id
                         WHERE area.tenant_id = $1 AND area.election_event_id = $2
                             AND area.election_id = $3 AND area.area_id = ANY($5)
                         GROUP BY area.contest_id"
                    ),
                    &[&tenant, &event, &election, &tally_type, &areas],
                )
                .await
                .context("Error reading the newest contest results of the Post's areas")?
        }
    };
    rows.iter()
        .map(|row| {
            Ok(ContestTotals {
                contest_id: row.try_get(0)?,
                name: row.try_get(1)?,
                total_votes: row.try_get(2)?,
                valid_votes: row.try_get(3)?,
                blank_votes: row.try_get(4)?,
                invalid_votes: row.try_get(5)?,
            })
        })
        .collect()
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct UserData {
    pub execution_annotations: ExecutionAnnotations,
    pub participation: ParticipationReportStats,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct SystemData {
    pub rendered_user_template: String,
}

#[derive(Debug)]
pub struct ParticipationReportTemplate {
    ids: ReportOrigins,
}

#[derive(Debug)]
struct CastVoteParticipationStats {
    voted_voters: i64,
    votes_count: i64,
}

fn get_authorized_election_alias(election: &Election, language: &str) -> Option<String> {
    election
        .presentation
        .as_ref()
        .and_then(|presentation| presentation.get("i18n"))
        .and_then(|i18n| i18n.get(language))
        .and_then(|translation| translation.get("alias"))
        .and_then(|alias| alias.as_str())
        .map(str::trim)
        .filter(|alias| !alias.is_empty())
        .map(str::to_string)
}

impl ParticipationReportTemplate {
    pub fn new(ids: ReportOrigins) -> Self {
        ParticipationReportTemplate { ids }
    }

    #[instrument(skip(hasura_transaction), err)]
    async fn get_cast_vote_stats(
        &self,
        hasura_transaction: &Transaction<'_>,
    ) -> Result<CastVoteParticipationStats> {
        let election_uuid: Option<Uuid> = self
            .ids
            .election_id
            .as_deref()
            .map(parse_uuid_v4)
            .transpose()
            .with_context(|| "Error parsing election_id as UUID")?;
        let ballot_box = get_event_ballot_box(
            hasura_transaction,
            &self.ids.tenant_id,
            &self.ids.election_event_id,
        )
        .await?;
        let election_id = election_uuid.map(|id| id.to_string());
        let participation = ballot_box
            .store
            .participation(&self.ids.election_event_id, election_id.as_deref(), None)
            .await?;
        let voted_voters = if ballot_box
            .store
            .ballot_identity(&self.ids.election_event_id)
            .await?
            == electoral_log::adapters::privacy::BallotIdentity::Pseudonym
        {
            ballot_box
                .store
                .privacy_participation_count(&self.ids.election_event_id, election_id.as_deref())
                .await?
        } else {
            participation.voters
        };
        Ok(CastVoteParticipationStats {
            voted_voters,
            votes_count: participation.ballots,
        })
    }

    /// Each Post of the report (its own, or every Post of the event): who
    /// could vote, who voted and the totals of its newest results. With a
    /// `country`, the figures of the Post's areas of that country only, and
    /// the Posts without one are left out.
    #[instrument(skip(hasura_transaction, keycloak_transaction), err)]
    async fn get_post_statistics(
        &self,
        hasura_transaction: &Transaction<'_>,
        keycloak_transaction: &Transaction<'_>,
        realm: &str,
        election: Option<&Election>,
        by_country: bool,
        country: Option<&str>,
    ) -> Result<Vec<PostFigures>> {
        let tenant_id = &self.ids.tenant_id;
        let event_id = &self.ids.election_event_id;
        let elections = match election {
            Some(election) => vec![election.clone()],
            None => get_elections(hasura_transaction, tenant_id, event_id)
                .await
                .context("Error reading the event's elections")?,
        };
        let store = get_event_ballot_box(hasura_transaction, tenant_id, event_id)
            .await?
            .store;
        let pseudonymous = store.ballot_identity(event_id).await?
            == electoral_log::adapters::privacy::BallotIdentity::Pseudonym;
        let mut posts = Vec::with_capacity(elections.len());
        for election in elections {
            let language = election.get_default_language();
            let title = election
                .get_alias(&language)
                .unwrap_or_else(|| election.get_name(&language));
            let post = post_name(&extract_election_data(&election).await?.post, &title);
            let mut election_areas =
                get_areas_by_election_id(hasura_transaction, tenant_id, event_id, &election.id)
                    .await
                    .context("Error reading the Post's areas")?;
            if country.is_some() {
                let mut kept = Vec::with_capacity(election_areas.len());
                for area in election_areas {
                    let annotations = area.get_annotations_or_empty_values()?;
                    if area_is_country(country, &area.id, area.name.as_deref(), &annotations) {
                        kept.push(area);
                    }
                }
                if kept.is_empty() {
                    continue;
                }
                election_areas = kept;
            }
            let areas: Vec<String> = election_areas.iter().map(|area| area.id.clone()).collect();
            // Keycloak names an election without an external ID by its ID.
            let authorization_alias = election
                .external_id
                .clone()
                .filter(|alias| !alias.is_empty())
                .unwrap_or_else(|| election.id.clone());
            let registered = count_keycloak_enabled_voters_of_areas(
                keycloak_transaction,
                realm,
                &areas,
                &[],
                &authorization_alias,
            )
            .await?;
            let (voted, ballots, contests) = match country {
                None => {
                    let participation = store
                        .participation(event_id, Some(election.id.as_str()), None)
                        .await?;
                    let voted = if pseudonymous {
                        store
                            .privacy_participation_count(event_id, Some(election.id.as_str()))
                            .await?
                    } else {
                        participation.voters
                    };
                    let contests = newest_contest_totals(
                        hasura_transaction,
                        tenant_id,
                        event_id,
                        &election.id,
                        None,
                    )
                    .await?;
                    (voted, participation.ballots, contests)
                }
                // The voters and ballots of the country's areas, counted as
                // the per-country breakdown counts them.
                Some(_) => {
                    let (mut voted, mut ballots) = (0, 0);
                    for area_id in &areas {
                        let participation = store
                            .participation(
                                event_id,
                                Some(election.id.as_str()),
                                Some(area_id.as_str()),
                            )
                            .await?;
                        voted += participation.voters;
                        ballots += participation.ballots;
                    }
                    let contests = newest_contest_totals(
                        hasura_transaction,
                        tenant_id,
                        event_id,
                        &election.id,
                        Some(&areas),
                    )
                    .await?;
                    (voted, ballots, contests)
                }
            };
            let mut statistics = PostStatistics::new(
                election.id.clone(),
                post,
                i64::try_from(registered)?,
                voted,
                contests,
            )?;
            if by_country && country.is_none() {
                // Each area's registered voters and the voters whose ballot
                // in the area counts.
                let mut rows = Vec::with_capacity(election_areas.len());
                for area in &election_areas {
                    let annotations = area.get_annotations_or_empty_values()?;
                    let registered = count_keycloak_enabled_voters_of_areas(
                        keycloak_transaction,
                        realm,
                        std::slice::from_ref(&area.id),
                        &[],
                        &authorization_alias,
                    )
                    .await?;
                    let voted = store
                        .participation(event_id, Some(election.id.as_str()), Some(area.id.as_str()))
                        .await?
                        .voters;
                    rows.push((
                        area_country(&annotations, area.name.as_deref()),
                        i64::try_from(registered)?,
                        voted,
                    ));
                }
                statistics.countries = country_breakdown(rows)?;
            }
            posts.push(PostFigures {
                statistics,
                ballots,
            });
        }
        posts.sort_by(|a, b| {
            a.statistics
                .post
                .cmp(&b.statistics.post)
                .then_with(|| a.statistics.election_id.cmp(&b.statistics.election_id))
        });
        Ok(posts)
    }

    #[instrument(skip(hasura_transaction, keycloak_transaction), err)]
    async fn get_total_voters(
        &self,
        hasura_transaction: &Transaction<'_>,
        keycloak_transaction: &Transaction<'_>,
        realm: &str,
        election_alias: Option<String>,
    ) -> Result<i64> {
        match &self.ids.election_id {
            Some(election_id) => {
                let filter = ListUsersFilter {
                    tenant_id: self.ids.tenant_id.clone(),
                    election_event_id: Some(self.ids.election_event_id.clone()),
                    election_id: Some(election_id.clone()),
                    realm: realm.to_string(),
                    enabled: Some(true),
                    authorized_to_election_alias: election_alias,
                    ..ListUsersFilter::default()
                };

                Ok(
                    count_keycloak_users(hasura_transaction, keycloak_transaction, filter).await?
                        as i64,
                )
            }
            None => count_keycloak_enabled_users(keycloak_transaction, realm).await,
        }
    }
}

#[async_trait]
impl TemplateRenderer for ParticipationReportTemplate {
    type UserData = UserData;
    type SystemData = SystemData;

    fn get_report_type(&self) -> ReportType {
        ReportType::PARTICIPATION_REPORT
    }

    fn get_tenant_id(&self) -> String {
        self.ids.tenant_id.clone()
    }

    fn get_election_event_id(&self) -> String {
        self.ids.election_event_id.clone()
    }

    fn get_election_id(&self) -> Option<String> {
        self.ids.election_id.clone()
    }

    fn get_initial_template_alias(&self) -> Option<String> {
        self.ids.template_alias.clone()
    }

    fn get_report_origin(&self) -> ReportOriginatedFrom {
        self.ids.report_origin
    }

    fn base_name(&self) -> String {
        "participation_report".to_string()
    }

    fn prefix(&self) -> String {
        format!("participation_report_{}", rand::random::<u64>())
    }

    #[instrument(err, skip_all)]
    async fn prepare_user_data(
        &self,
        hasura_transaction: &Transaction<'_>,
        keycloak_transaction: &Transaction<'_>,
    ) -> Result<Self::UserData> {
        let election_event = get_election_event_by_id(
            hasura_transaction,
            &self.ids.tenant_id,
            &self.ids.election_event_id,
        )
        .await
        .with_context(|| "Error getting election event for participation report")?;
        let event_language = election_event.get_default_language();
        let election_event_name = election_event.get_name(&event_language);
        let realm = get_event_realm(&self.ids.tenant_id, &self.ids.election_event_id);

        let election = match &self.ids.election_id {
            Some(election_id) => Some(
                get_election_by_id(
                    hasura_transaction,
                    &self.ids.tenant_id,
                    &self.ids.election_event_id,
                    election_id,
                )
                .await
                .with_context(|| "Error getting election for participation report")?
                .ok_or_else(|| anyhow!("Election {election_id} not found"))?,
            ),
            None => None,
        };
        let election_language = election
            .as_ref()
            .map(|election| election.get_default_language())
            .unwrap_or_else(|| event_language.clone());
        let election_name = election
            .as_ref()
            .map(|election| election.get_name(&election_language));
        let election_alias = election
            .as_ref()
            .and_then(|election| get_authorized_election_alias(election, &election_language));

        let report_options = self
            .user_tpl_and_extra_cfg_provider(hasura_transaction)
            .await?
            .1
            .report_options;
        let by_country = report_options.by_country.unwrap_or(false);
        let country = report_options
            .country
            .as_deref()
            .map(str::trim)
            .filter(|country| !country.is_empty())
            .map(str::to_string);
        let posts = self
            .get_post_statistics(
                hasura_transaction,
                keycloak_transaction,
                &realm,
                election.as_ref(),
                by_country,
                country.as_deref(),
            )
            .await?;
        let top_line = match country.as_deref() {
            Some(country) => TopLine::of_country(country, &posts)?,
            None => {
                let cast_vote_stats = self.get_cast_vote_stats(hasura_transaction).await?;
                let total_voters = self
                    .get_total_voters(
                        hasura_transaction,
                        keycloak_transaction,
                        &realm,
                        election_alias,
                    )
                    .await?;
                TopLine::new(
                    total_voters,
                    cast_vote_stats.voted_voters,
                    cast_vote_stats.votes_count,
                )?
            }
        };
        let generated_at = get_date_and_time();
        // The zone the report prints its times in (the template's
        // `electionTimezone`), never the server's clock zone.
        let generated_timezone = effective_time_zone(
            Some(&event_presentation(election_event.presentation.as_ref())),
            election
                .as_ref()
                .map(|election| election_presentation(election.presentation.as_ref()))
                .as_ref(),
        );

        Ok(UserData {
            execution_annotations: ExecutionAnnotations {
                date_printed: generated_at.clone(),
                report_hash: get_report_hash(&ReportType::PARTICIPATION_REPORT.to_string()).await?,
                app_version: get_app_version(),
                software_version: get_app_version(),
                app_hash: get_app_hash(),
                executer_username: self.ids.executer_username.clone(),
                results_hash: None,
            },
            participation: ParticipationReportStats {
                scope: if self.ids.election_id.is_some() {
                    ParticipationReportScope::Election
                } else {
                    ParticipationReportScope::ElectionEvent
                },
                tenant_id: self.ids.tenant_id.clone(),
                election_event_id: self.ids.election_event_id.clone(),
                election_id: self.ids.election_id.clone(),
                election_event_name,
                election_name,
                generated_at,
                generated_timezone,
                total_voters: top_line.total_voters,
                voted_voters: top_line.voted_voters,
                participation_percentage: top_line.participation_percentage,
                votes_count: top_line.votes_count,
                posts: posts.into_iter().map(|post| post.statistics).collect(),
                country,
            },
        })
    }

    #[instrument(err, skip_all)]
    async fn prepare_system_data(
        &self,
        rendered_user_template: String,
    ) -> Result<Self::SystemData> {
        Ok(SystemData {
            rendered_user_template,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contest(name: &str, total: i64) -> ContestTotals {
        ContestTotals {
            contest_id: format!("{name}-id"),
            name: name.to_string(),
            total_votes: total,
            valid_votes: total - 1,
            blank_votes: 1,
            invalid_votes: 1,
        }
    }

    #[test]
    fn a_posts_turnout_and_contests_are_computed_and_ordered() {
        let post = PostStatistics::new(
            "election".into(),
            "Bangkok PCG".into(),
            14,
            7,
            vec![contest("SENATOR", 7), contest("PRESIDENT", 7)],
        )
        .unwrap();
        assert_eq!(post.turnout_percentage, 50.0);
        let names: Vec<_> = post.contests.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["PRESIDENT", "SENATOR"]);
        let empty = PostStatistics::new("e".into(), "Empty".into(), 0, 0, vec![]).unwrap();
        assert_eq!(empty.turnout_percentage, 0.0);
    }

    /// D.5 5.1: the Statistical Report prints each Post's turnout and its
    /// contest totals, and says when a Post has no results yet.
    #[test]
    fn the_statistical_report_prints_turnout_and_contest_totals_per_post() {
        let template = include_str!(
            "../../../../../.devcontainer/minio/public-assets/participation_report_user.hbs"
        );
        let mut data: Map<String, Value> = serde_json::from_str(include_str!(
            "../../../../../.devcontainer/minio/public-assets/participation_report.json"
        ))
        .unwrap();
        // The preview sample is valid report data.
        let _: UserData = serde_json::from_value(Value::Object(data.clone())).unwrap();
        data["participation"]["posts"] = serde_json::to_value(vec![
            PostStatistics::new(
                "a".into(),
                "Bangkok PCG".into(),
                14,
                7,
                vec![contest("PRESIDENT", 7)],
            )
            .unwrap(),
            PostStatistics::new("b".into(), "Hong Kong PCG".into(), 10, 0, vec![]).unwrap(),
        ])
        .unwrap();
        let rendered =
            sequent_core::services::reports::render_template_text(template, data).unwrap();
        assert!(rendered.contains("Statistical Report"));
        assert!(rendered.contains("Turnout per Post"));
        assert!(rendered.contains("Bangkok PCG"));
        assert!(
            rendered.contains("50.00%") || rendered.contains("50%"),
            "{rendered}"
        );
        assert!(rendered.contains("PRESIDENT"));
        assert!(rendered.contains("Hong Kong PCG"));
        assert!(rendered.contains("No tally results yet."));
    }

    #[test]
    fn a_posts_countries_add_their_areas_and_are_ordered_by_name() {
        let countries = country_breakdown(vec![
            ("Spain".into(), 10, 5),
            ("Andorra".into(), 4, 1),
            ("Spain".into(), 10, 0),
            ("Empty".into(), 0, 0),
        ])
        .unwrap();
        let rows: Vec<_> = countries
            .iter()
            .map(|c| {
                (
                    c.country.as_str(),
                    c.registered_voters,
                    c.voted_voters,
                    c.turnout_percentage,
                )
            })
            .collect();
        assert_eq!(
            rows,
            [
                ("Andorra", 4, 1, 25.0),
                ("Empty", 0, 0, 0.0),
                ("Spain", 20, 5, 25.0)
            ]
        );
    }

    fn rendered(posts: Vec<PostStatistics>) -> String {
        rendered_in(posts, None)
    }

    fn rendered_in(posts: Vec<PostStatistics>, country: Option<&str>) -> String {
        let template = include_str!(
            "../../../../../.devcontainer/minio/public-assets/participation_report_user.hbs"
        );
        let mut data: Map<String, Value> = serde_json::from_str(include_str!(
            "../../../../../.devcontainer/minio/public-assets/participation_report.json"
        ))
        .unwrap();
        data["participation"]["posts"] = serde_json::to_value(posts).unwrap();
        if let Some(country) = country {
            data["participation"]["country"] = country.into();
        }
        sequent_core::services::reports::render_template_text(template, data).unwrap()
    }

    #[test]
    fn the_statistical_report_prints_a_posts_countries_only_when_asked() {
        let post = PostStatistics::new(
            "a".into(),
            "Madrid PE".into(),
            20,
            6,
            vec![contest("PRESIDENT", 6)],
        )
        .unwrap();
        // Without the breakdown, the data and the report are as before.
        let json = serde_json::to_value(&post).unwrap();
        assert!(json.get("countries").is_none());
        let plain = rendered(vec![post.clone()]);
        assert!(!plain.contains("Turnout per country"), "{plain}");

        let mut by_country = post;
        by_country.countries =
            country_breakdown(vec![("Spain".into(), 16, 5), ("Andorra".into(), 4, 1)]).unwrap();
        let rendered = rendered(vec![by_country]);
        assert!(
            rendered.contains("Turnout per country: Madrid PE"),
            "{rendered}"
        );
        assert!(rendered.contains("Andorra"));
        assert!(rendered.contains("Spain"));
        assert!(rendered.contains("31.25"), "{rendered}");
    }

    /// TOR 6.6.1: a country's report adds up its Posts' figures in the
    /// country, and refuses a country none of its Posts has an area of.
    #[test]
    fn a_country_s_top_line_adds_its_posts_figures_there() {
        let post = |name: &str, registered, voted, ballots| PostFigures {
            statistics: PostStatistics::new(
                format!("{name}-id"),
                name.into(),
                registered,
                voted,
                vec![],
            )
            .unwrap(),
            ballots,
        };
        let top_line = TopLine::of_country(
            "Japan",
            &[post("Tokyo PE", 10, 4, 5), post("Osaka PCG", 6, 2, 2)],
        )
        .unwrap();
        assert_eq!(
            top_line,
            TopLine {
                total_voters: 16,
                voted_voters: 6,
                participation_percentage: 37.5,
                votes_count: 7,
            }
        );
        assert_eq!(
            TopLine::of_country("Peru", &[]).unwrap_err().to_string(),
            "No area of country Peru in the report's Posts"
        );
    }

    /// TOR 6.6.1: a country's report names its country; the report of
    /// every area does not, and its data keeps its shape.
    #[test]
    fn the_statistical_report_names_its_country() {
        let sample: UserData = serde_json::from_str(include_str!(
            "../../../../../.devcontainer/minio/public-assets/participation_report.json"
        ))
        .unwrap();
        let json = serde_json::to_value(&sample.participation).unwrap();
        assert!(json.get("country").is_none());

        let post = PostStatistics::new("a".into(), "Tokyo PE".into(), 10, 4, vec![]).unwrap();
        let plain = rendered(vec![post.clone()]);
        assert!(!plain.contains("Country:"), "{plain}");
        let japan = rendered_in(vec![post], Some("Japan"));
        assert!(japan.contains("Country: Japan"), "{japan}");
        assert!(japan.contains("Turnout per Post in Japan"), "{japan}");
        assert!(
            japan.contains("Contest totals per Post in Japan"),
            "{japan}"
        );
    }
}
