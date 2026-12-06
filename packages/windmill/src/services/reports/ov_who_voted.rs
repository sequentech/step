// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The List of Voters who Actually Voted (`OV_WHO_VOTED`): for every Post
//! (election) of the event, or the one Post its report names, the voters who
//! cast an accepted ballot there, by area, as a PDF and as a CSV of the same
//! rows.
//!
//! Restored from the release/9.0 implementation (CM-39) and adapted:
//!
//! - A voter is listed when the ballot box holds a valid ballot of theirs in
//!   the Post (voter-ID events), or when the event's participation flags say
//!   they voted there (pseudonymous events). A voter who revoted is listed
//!   once. Pending ballots (awaiting an external confirmation) and rejected
//!   ones are not accepted votes; the tally does not count them either.
//! - Each voter's date voted is when their first accepted ballot in the Post
//!   was accepted, in the Post's timezone: 2025's "Date voted" column, back
//!   by decision (meta#15796) over the earlier VOTE-PRIVACY removal. No
//!   ballot channel, content or ID is read. A pseudonymous event's voters
//!   have no date voted (`-`): see `NO_DATE`.
//! - Every Post's list leaves out the TEST elections (ERT test twins,
//!   `annotations.test_copy_of`): a rehearsal ballot is not a vote, and its
//!   time never dates a voter.
//! - The voters, their areas and the counts are read once per generation, so
//!   the PDF and the CSV list the same rows.
//! - A large list renders its PDF in batches, one PDF each, in a ZIP.

use super::generation::GeneratedFile;
use super::report_variables::{
    extract_election_data, get_app_hash, get_app_version, get_date_and_time, get_report_hash,
    ExecutionAnnotations,
};
use super::template_renderer::*;
use super::transmission_report::{country_area_ids, event_annotated_areas};
use super::utils::defuse_formula;
use crate::postgres::area::get_areas_by_election_id;
use crate::postgres::election::{get_election_by_id, get_elections};
use crate::postgres::reports::{ReportFormat, ReportType};
use crate::postgres::scheduled_event::find_scheduled_event_by_election_event_id;
use crate::services::ballot_box_reads::{
    ballot_box_time, first_accepted_ballots, get_event_ballot_box,
};
use crate::services::election_dates::get_election_dates;
use crate::services::election_event_status::is_test_copy;
use crate::services::reports::activity_log::csv_export_writer;
use crate::services::time_zones::election_time_zone;
use crate::services::users::count_keycloak_enabled_voters_of_areas;
use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use chrono::SecondsFormat;
use chrono_tz::Tz;
use deadpool_postgres::Transaction;
use electoral_log::adapters::privacy::BallotIdentity;
use sequent_core::ballot::StringifiedPeriodDates;
use sequent_core::election_config::manifest::ConfigurationStamp;
use sequent_core::services::keycloak::get_event_realm;
use sequent_core::services::translations::{Alias, Name};
use sequent_core::types::hasura::core::{Area, Election};
use sequent_core::types::keycloak::AREA_ID_ATTR_NAME;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use tokio::sync::OnceCell;
use tracing::instrument;
use uuid::Uuid;

/// Keycloak user attributes the list reads besides the account's own names.
const MIDDLE_NAME_ATTR_NAME: &str = "middleName";
const SUFFIX_ATTR_NAME: &str = "suffix";
/// Voters looked up in Keycloak per query.
const VOTER_LOOKUP_BATCH: usize = 1000;
/// The name of an area without one.
const NO_AREA: &str = "-";
/// The date voted of a voter in a pseudonymous event. Its ballots are stored
/// under pseudonyms, and the participation flags that name its voters carry
/// no time: putting a ballot's time next to a voter's name is the link the
/// pseudonymous mode exists to prevent, so the list never makes it.
pub const NO_DATE: &str = "-";

/// The columns of the CSV, in order. Recovered from the 2025 PDF's columns
/// (No., Name, ID, Date voted) and the Post and area each list was printed
/// for; the date voted is last, so that the earlier columns keep their
/// places. COMELEC's database schema for this file is an open decision
/// (VOTE-REPORTS D3): these are not that schema.
pub const CSV_COLUMNS: [&str; 14] = [
    "election_id",
    "election_external_id",
    "election",
    "post",
    "area_id",
    "area",
    "number",
    "last_name",
    "first_name",
    "middle_name",
    "suffix",
    "username",
    "record",
    "date_voted",
];

/// A voter who voted, as the Keycloak account names them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VoterRecord {
    pub voter_id: String,
    pub username: String,
    pub first_name: String,
    pub last_name: String,
    pub middle_name: String,
    pub suffix: String,
    /// Every `area-id` the account carries.
    pub area_ids: Vec<String>,
    pub enabled: bool,
    /// The account was found in the realm; a voter the ballot box names
    /// whose account is gone has an empty record.
    pub found: bool,
}

/// What the list knows about one Post before it is ordered.
#[derive(Debug, Clone, Default)]
pub struct PostInput {
    pub election_id: String,
    pub election_external_id: String,
    pub election_title: String,
    pub post: String,
    pub election_dates: Option<StringifiedPeriodDates>,
    /// The Post's areas, `(id, name)`.
    pub areas: Vec<(String, String)>,
    /// Enabled voters of each area: the registered voters the 2025 summary
    /// counted.
    pub registered: HashMap<String, i64>,
    /// The voters with an accepted ballot in the Post, each once.
    pub voter_ids: Vec<String>,
    /// Their accounts; a voter whose account is gone has none.
    pub records: HashMap<String, VoterRecord>,
    /// When each voter's first accepted ballot in the Post was accepted, as
    /// RFC 3339 in the Post's timezone. A pseudonymous event has none.
    pub dates_voted: HashMap<String, String>,
    /// The Post's IANA timezone.
    pub time_zone: String,
}

/// One listed voter.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct ListedVoter {
    /// Position in the area's list, from 1.
    pub number: usize,
    pub last_name: String,
    pub first_name: String,
    pub middle_name: String,
    pub suffix: String,
    /// The voter ID shown to administrators: the account's username.
    pub username: String,
    /// The ballot box names a voter whose account no longer exists.
    pub record_missing: bool,
    /// When the voter's first accepted ballot in the Post was accepted, as
    /// RFC 3339 in the Post's timezone; `NO_DATE` in a pseudonymous event.
    #[serde(default = "no_date")]
    pub date_voted: String,
}

fn no_date() -> String {
    NO_DATE.to_string()
}

/// An area's part of a Post's list. The field names are 2025's, so the
/// templates written for it still draw.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct UserDataArea {
    pub election_id: String,
    pub election_external_id: String,
    pub election_title: String,
    pub election_dates: Option<StringifiedPeriodDates>,
    pub post: String,
    pub area_id: String,
    pub area_name: String,
    pub voters: Vec<ListedVoter>,
    /// Voters of the area who voted: all of them, also on a batch that
    /// prints only some.
    pub voted: i64,
    /// Registered (enabled) voters of the area who did not vote.
    pub not_voted: i64,
    /// Registered (enabled) voters of the area, and those who voted with an
    /// account disabled since.
    pub total: i64,
    /// The template's "No. of EBs with Voting Privilege who voted": see
    /// `voted_by_privilege`.
    #[serde(default)]
    pub voting_privilege_voted: i64,
    /// The Post's IANA timezone, for printing its voters' dates in it:
    /// `{{datetime_zone date_voted ../time_zone style="plain"}}`.
    #[serde(default)]
    pub time_zone: String,
    /// The rows of the area this document prints, `first`..=`last` of `voted`.
    pub first: usize,
    pub last: usize,
}

/// A Post's totals, printed on the list's summary.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct PostSummary {
    pub election_id: String,
    pub election_title: String,
    pub post: String,
    pub voted: i64,
    pub areas: usize,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ListScope {
    AllPosts,
    Post,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct UserData {
    pub scope: ListScope,
    /// The country whose areas each Post lists; every area when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub country: Option<String>,
    pub posts: Vec<PostSummary>,
    pub areas: Vec<UserDataArea>,
    /// Voters listed, across every Post.
    pub voted_total: i64,
    /// This document's part when the PDF is printed in batches.
    pub batch: Option<BatchInfo>,
    pub execution_annotations: ExecutionAnnotations,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct BatchInfo {
    pub number: i64,
    pub total: i64,
    pub first_row: i64,
    pub last_row: i64,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
/// The system template's data. It loads no script: the list names voters,
/// so it is rendered with scripts disabled.
pub struct SystemData {
    pub rendered_user_template: String,
}

/// Every Post's list, ordered: Posts by title, areas by name, voters by
/// name. Voters without an area of the Post close it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VotedList {
    pub scope: Option<ListScope>,
    /// The country whose areas each Post lists; every area when unset.
    pub country: Option<String>,
    pub posts: Vec<PostSummary>,
    pub areas: Vec<UserDataArea>,
}

fn name_key(voter: &VoterRecord) -> [String; 4] {
    [
        voter.last_name.to_lowercase(),
        voter.first_name.to_lowercase(),
        voter.middle_name.to_lowercase(),
        voter.suffix.to_lowercase(),
    ]
}

/// The order voters are listed in: by name, ignoring case, then by the
/// exact names, the username and the voter's ID, so that equal names still
/// list the same way every time.
fn compare_voters(a: &VoterRecord, b: &VoterRecord) -> Ordering {
    name_key(a)
        .cmp(&name_key(b))
        .then_with(|| a.last_name.cmp(&b.last_name))
        .then_with(|| a.first_name.cmp(&b.first_name))
        .then_with(|| a.username.cmp(&b.username))
        .then_with(|| a.voter_id.cmp(&b.voter_id))
}

/// The Post's name: its `post` annotation, or its title when the election
/// has none (the annotation reads `-` then).
pub fn post_name(annotation: &str, title: &str) -> String {
    match annotation.trim() {
        "" | NO_AREA => title.to_string(),
        post => post.to_string(),
    }
}

/// An election's Post name (`post_name`).
pub async fn election_post_name(election: &Election) -> Result<String> {
    let language = election.get_default_language();
    let title = election
        .get_alias(&language)
        .unwrap_or_else(|| election.get_name(&language));
    Ok(post_name(
        &extract_election_data(election).await?.post,
        &title,
    ))
}

/// The Posts every Post's list covers: the event's elections without their
/// TEST elections (ERT test twins, by `is_test_copy`). A twin is its Post's
/// rehearsal: its ballots are not votes, and listing it would list the Post
/// twice.
pub fn listed_posts(elections: Vec<Election>) -> Vec<Election> {
    elections
        .into_iter()
        .filter(|election| !is_test_copy(election))
        .collect()
}

/// Each voter's date voted: when their first accepted ballot in the Post was
/// accepted (`first_accepted_ballots`), as RFC 3339 in the Post's timezone,
/// so a template that prints the date as given prints the Post's date.
pub fn dates_voted(first_accepted: &[(String, i64)], zone: Tz) -> Result<HashMap<String, String>> {
    first_accepted
        .iter()
        .map(|(voter_id, micros)| {
            let accepted_at = ballot_box_time(*micros)?.with_timezone(&zone);
            Ok((
                voter_id.clone(),
                accepted_at.to_rfc3339_opts(SecondsFormat::Secs, true),
            ))
        })
        .collect()
}

/// The template's "No. of EBs with Voting Privilege who voted" for a list of
/// the Post's voters: those who voted at the Post without being registered
/// there, whose account was found and carries none of the Post's areas.
///
/// A proposed reading, pending confirmation (meta#15796): no COMELEC document
/// defines the line. Electoral board members may vote where they serve
/// instead of where they are registered (BP 881 section 169; RA 9189 section
/// 26 as amended by RA 10590), and a vote outside the voter's own areas is
/// what that privilege allows. A voter whose account is gone is not counted:
/// nothing says where they were registered.
pub fn voted_by_privilege(post_areas: &[(String, String)], voters: &[VoterRecord]) -> i64 {
    voters
        .iter()
        .filter(|voter| {
            voter.found
                && !post_areas
                    .iter()
                    .any(|(area_id, _)| voter.area_ids.contains(area_id))
        })
        .count() as i64
}

/// One Post's areas with their voters. A voter is listed in the first of
/// the Post's areas (by name) their account carries; one in none of them in
/// a last, unnamed area.
pub fn post_areas(input: &PostInput) -> Vec<UserDataArea> {
    let mut areas: Vec<(String, String)> = input.areas.clone();
    areas.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));

    let mut voters_by_area: HashMap<String, Vec<VoterRecord>> = HashMap::new();
    let mut unplaced: Vec<VoterRecord> = Vec::new();
    for voter_id in &input.voter_ids {
        let record = input
            .records
            .get(voter_id)
            .cloned()
            .unwrap_or_else(|| VoterRecord {
                voter_id: voter_id.clone(),
                ..Default::default()
            });
        match areas
            .iter()
            .find(|(area_id, _)| record.area_ids.contains(area_id))
        {
            Some((area_id, _)) => voters_by_area
                .entry(area_id.clone())
                .or_default()
                .push(record),
            None => unplaced.push(record),
        }
    }

    let area = |area_id: &str, area_name: &str, mut voters: Vec<VoterRecord>| {
        voters.sort_by(compare_voters);
        let voted = voters.len() as i64;
        let disabled_voted = voters.iter().filter(|voter| !voter.enabled).count() as i64;
        let registered = input.registered.get(area_id).copied().unwrap_or(0);
        let enabled_voted = voted - disabled_voted;
        let voting_privilege_voted = voted_by_privilege(&areas, &voters);
        UserDataArea {
            election_id: input.election_id.clone(),
            election_external_id: input.election_external_id.clone(),
            election_title: input.election_title.clone(),
            election_dates: input.election_dates.clone(),
            post: input.post.clone(),
            area_id: area_id.to_string(),
            area_name: area_name.to_string(),
            voted,
            not_voted: (registered - enabled_voted).max(0),
            total: registered.max(enabled_voted) + disabled_voted,
            voting_privilege_voted,
            time_zone: input.time_zone.clone(),
            first: usize::from(!voters.is_empty()),
            last: voters.len(),
            voters: voters
                .into_iter()
                .enumerate()
                .map(|(index, voter)| ListedVoter {
                    number: index + 1,
                    record_missing: !voter.found,
                    date_voted: input
                        .dates_voted
                        .get(&voter.voter_id)
                        .cloned()
                        .unwrap_or_else(no_date),
                    last_name: voter.last_name,
                    first_name: voter.first_name,
                    middle_name: voter.middle_name,
                    suffix: voter.suffix,
                    username: voter.username,
                })
                .collect(),
        }
    };

    let mut listed: Vec<UserDataArea> = areas
        .iter()
        .map(|(area_id, area_name)| {
            area(
                area_id,
                area_name,
                voters_by_area.remove(area_id).unwrap_or_default(),
            )
        })
        .collect();
    if !unplaced.is_empty() {
        // Voters whose account is in no area of the Post: no area ID or name.
        listed.push(area("", "", unplaced));
    }
    listed
}

impl VotedList {
    /// Every Post's list, the Posts ordered by title then ID.
    pub fn build(scope: ListScope, mut posts: Vec<PostInput>) -> Self {
        posts.sort_by(|a, b| {
            a.election_title
                .cmp(&b.election_title)
                .then_with(|| a.election_id.cmp(&b.election_id))
        });
        let mut list = VotedList {
            scope: Some(scope),
            ..Default::default()
        };
        for post in &posts {
            let areas = post_areas(post);
            list.posts.push(PostSummary {
                election_id: post.election_id.clone(),
                election_title: post.election_title.clone(),
                post: post.post.clone(),
                voted: areas.iter().map(|area| area.voted).sum(),
                areas: areas.len(),
            });
            list.areas.extend(areas);
        }
        list
    }

    /// The list of a `country`'s areas (`kept`) in each Post: the Post's
    /// other areas and its voters in none of its areas are left out, and so
    /// are the Posts without an area of the country.
    pub fn of_country(mut self, country: &str, kept: &HashSet<String>) -> Result<Self> {
        self.areas.retain(|area| kept.contains(&area.area_id));
        let areas = &self.areas;
        self.posts.retain_mut(|post| {
            let post_areas: Vec<&UserDataArea> = areas
                .iter()
                .filter(|area| area.election_id == post.election_id)
                .collect();
            post.voted = post_areas.iter().map(|area| area.voted).sum();
            post.areas = post_areas.len();
            !post_areas.is_empty()
        });
        if self.posts.is_empty() {
            return Err(anyhow!(
                "No area of country {country} in the report's Posts"
            ));
        }
        self.country = Some(country.to_string());
        Ok(self)
    }

    /// Voters listed across every Post: the rows of the CSV.
    pub fn rows(&self) -> i64 {
        self.areas.iter().map(|area| area.voted).sum()
    }

    /// The areas, cut to rows `offset`..`offset + limit` of the whole list.
    /// An area keeps its totals; `first` and `last` say which of its rows
    /// the part holds. Areas without voters are printed on the first part.
    pub fn page(&self, offset: i64, limit: i64) -> Vec<UserDataArea> {
        let start = offset.max(0) as usize;
        let end = start.saturating_add(limit.max(0) as usize);
        let mut seen = 0usize;
        let mut page = Vec::new();
        for area in &self.areas {
            let (from, to) = (seen, seen + area.voters.len());
            seen = to;
            if area.voters.is_empty() {
                if start == 0 {
                    page.push(area.clone());
                }
                continue;
            }
            let (cut_from, cut_to) = (from.max(start), to.min(end));
            if cut_from >= cut_to {
                continue;
            }
            let mut part = area.clone();
            part.voters = area.voters[cut_from - from..cut_to - from].to_vec();
            part.first = cut_from - from + 1;
            part.last = cut_to - from;
            page.push(part);
        }
        page
    }

    /// The CSV's rows: one per listed voter, in the PDF's order.
    pub fn csv_records(&self) -> impl Iterator<Item = [String; 14]> + '_ {
        self.areas.iter().flat_map(|area| {
            area.voters.iter().map(move |voter| {
                let mut row = [
                    area.election_id.clone(),
                    area.election_external_id.clone(),
                    area.election_title.clone(),
                    area.post.clone(),
                    area.area_id.clone(),
                    area.area_name.clone(),
                    voter.number.to_string(),
                    voter.last_name.clone(),
                    voter.first_name.clone(),
                    voter.middle_name.clone(),
                    voter.suffix.clone(),
                    voter.username.clone(),
                    if voter.record_missing {
                        "missing"
                    } else {
                        "found"
                    }
                    .to_string(),
                    String::new(),
                ]
                .map(|cell| defuse_formula(&cell));
                // The list's own RFC 3339 text or `NO_DATE`, never a voter's:
                // written as it is, so a dash stays a dash.
                row[13] = voter.date_voted.clone();
                row
            })
        })
    }

    /// Writes the CSV: the configuration's stamp line when there is one, the
    /// header, then a row per voter. RFC 4180 quoting; a cell a spreadsheet
    /// would run as a formula is written after a `'`.
    pub fn write_csv<W: std::io::Write>(
        &self,
        writer: W,
        stamp: Option<&ConfigurationStamp>,
    ) -> Result<W> {
        let mut csv = csv_export_writer(writer, stamp)?;
        csv.write_record(CSV_COLUMNS)
            .context("Error writing the CSV header")?;
        for record in self.csv_records() {
            csv.write_record(&record)
                .context("Error writing a CSV row")?;
        }
        csv.into_inner()
            .map_err(|error| anyhow!("Error finishing the CSV: {error}"))
    }
}

/// The voters a Post's list names must be exactly those with an accepted
/// ballot there. `accepted` counts the distinct identities with a valid
/// ballot in the ballot box; `flagged` the participation flags the names come
/// from (the same number in a voter-ID event); `listed` the voters named.
///
/// A flag is set by a valid or a pending ballot and never removed, and every
/// valid ballot sets one, so equal counts mean the same voters. More flags
/// mean a pending or rejected ballot, which the flags cannot tell from an
/// accepted one without resolving pseudonyms; fewer named voters mean the
/// identity mapping is incomplete. Either way no list is printed: a wrong
/// list would be an official statement about who voted.
pub fn check_population(post: &str, accepted: i64, flagged: i64, listed: usize) -> Result<()> {
    if flagged != accepted {
        return Err(anyhow!(
            "Post {post}: {flagged} voters are marked as having voted but {accepted} have an \
             accepted ballot. The difference is pending or rejected ballots, which cannot be \
             told apart without resolving pseudonyms, so the list is not generated"
        ));
    }
    if i64::try_from(listed)? != accepted {
        return Err(anyhow!(
            "Post {post}: {accepted} voters have an accepted ballot but {listed} can be named: \
             the voter identity mapping is incomplete, so the list is not generated"
        ));
    }
    Ok(())
}

/// Looks the voters up in the event's realm: names, username, whether the
/// account is enabled and its areas. No other attribute is read.
#[instrument(skip_all, err)]
pub async fn fetch_voter_records(
    keycloak_transaction: &Transaction<'_>,
    realm: &str,
    voter_ids: &[String],
) -> Result<HashMap<String, VoterRecord>> {
    let statement = keycloak_transaction
        .prepare(&format!(
            r#"
            SELECT
                u.id,
                u.username,
                COALESCE(u.first_name, '') AS first_name,
                COALESCE(u.last_name, '') AS last_name,
                COALESCE(u.enabled, false) AS enabled,
                COALESCE(
                    array_agg(ua.value ORDER BY ua.value)
                        FILTER (WHERE ua.name = '{AREA_ID_ATTR_NAME}' AND ua.value IS NOT NULL),
                    '{{}}'
                ) AS area_ids,
                COALESCE(min(ua.value) FILTER (WHERE ua.name = '{MIDDLE_NAME_ATTR_NAME}'), '')
                    AS middle_name,
                COALESCE(min(ua.value) FILTER (WHERE ua.name = '{SUFFIX_ATTR_NAME}'), '')
                    AS suffix
            FROM user_entity AS u
            JOIN realm AS ra ON ra.id = u.realm_id
            LEFT JOIN user_attribute AS ua
                ON ua.user_id = u.id
                AND ua.name IN ('{AREA_ID_ATTR_NAME}', '{MIDDLE_NAME_ATTR_NAME}', '{SUFFIX_ATTR_NAME}')
            WHERE ra.name = $1
                AND u.id = ANY($2)
                AND u.service_account_client_link IS NULL
            GROUP BY u.id, u.username, u.first_name, u.last_name, u.enabled
            "#
        ))
        .await
        .context("Error preparing the voters' lookup")?;
    let mut records = HashMap::with_capacity(voter_ids.len());
    for chunk in voter_ids.chunks(VOTER_LOOKUP_BATCH) {
        let rows = keycloak_transaction
            .query(&statement, &[&realm, &chunk])
            .await
            .context("Error looking the voters up")?;
        for row in rows {
            let record = VoterRecord {
                voter_id: row.try_get("id")?,
                username: row
                    .try_get::<_, Option<String>>("username")?
                    .unwrap_or_default(),
                first_name: row.try_get("first_name")?,
                last_name: row.try_get("last_name")?,
                middle_name: row.try_get("middle_name")?,
                suffix: row.try_get("suffix")?,
                area_ids: row.try_get("area_ids")?,
                enabled: row.try_get("enabled")?,
                found: true,
            };
            records.insert(record.voter_id.clone(), record);
        }
    }
    Ok(records)
}

#[derive(Debug)]
pub struct OVUsersWhoVotedTemplate {
    ids: ReportOrigins,
    list: OnceCell<VotedList>,
}

impl OVUsersWhoVotedTemplate {
    pub fn new(ids: ReportOrigins) -> Self {
        OVUsersWhoVotedTemplate {
            ids,
            list: OnceCell::new(),
        }
    }

    fn scope(&self) -> ListScope {
        if self.ids.election_id.is_some() {
            ListScope::Post
        } else {
            ListScope::AllPosts
        }
    }

    /// The Posts the list covers: the report's, as it names it, or every Post
    /// of the event (`listed_posts`).
    async fn posts(&self, hasura_transaction: &Transaction<'_>) -> Result<Vec<Election>> {
        match &self.ids.election_id {
            Some(election_id) => Ok(vec![get_election_by_id(
                hasura_transaction,
                &self.ids.tenant_id,
                &self.ids.election_event_id,
                election_id,
            )
            .await
            .context("Error reading the report's election")?
            .ok_or_else(|| anyhow!("The report's election {election_id} does not exist"))?]),
            None => {
                let elections = listed_posts(
                    get_elections(
                        hasura_transaction,
                        &self.ids.tenant_id,
                        &self.ids.election_event_id,
                    )
                    .await
                    .context("Error reading the event's elections")?,
                );
                if elections.is_empty() {
                    return Err(anyhow!("The election event has no elections to list"));
                }
                Ok(elections)
            }
        }
    }

    /// The list, read once: the PDF, its batches and the CSV share it.
    async fn voted_list(
        &self,
        hasura_transaction: &Transaction<'_>,
        keycloak_transaction: &Transaction<'_>,
    ) -> Result<&VotedList> {
        self.list
            .get_or_try_init(|| self.read_list(hasura_transaction, keycloak_transaction))
            .await
    }

    #[instrument(skip_all, err)]
    async fn read_list(
        &self,
        hasura_transaction: &Transaction<'_>,
        keycloak_transaction: &Transaction<'_>,
    ) -> Result<VotedList> {
        let tenant_id = &self.ids.tenant_id;
        let event_id = &self.ids.election_event_id;
        let tenant_uuid = Uuid::parse_str(tenant_id).context("Invalid tenant ID")?;
        let event_uuid = Uuid::parse_str(event_id).context("Invalid election event ID")?;
        let realm = get_event_realm(tenant_id, event_id);
        let elections = self.posts(hasura_transaction).await?;
        let scheduled_events =
            find_scheduled_event_by_election_event_id(hasura_transaction, tenant_id, event_id)
                .await
                .context("Error reading the event's scheduled events")?;
        let store = get_event_ballot_box(hasura_transaction, tenant_id, event_id)
            .await?
            .store;
        let pseudonymous = store.ballot_identity(event_id).await? == BallotIdentity::Pseudonym;
        if pseudonymous && store.identity_mapping_purged(event_id).await? {
            return Err(anyhow!(
                "The event's voter identity mapping was purged: who voted can no longer be listed"
            ));
        }

        let mut posts = Vec::with_capacity(elections.len());
        for election in elections {
            let language = election.get_default_language();
            let election_title = election
                .get_alias(&language)
                .unwrap_or_else(|| election.get_name(&language));
            let post = post_name(
                &extract_election_data(&election).await?.post,
                &election_title,
            );
            let areas: Vec<Area> =
                get_areas_by_election_id(hasura_transaction, tenant_id, event_id, &election.id)
                    .await
                    .context("Error reading the Post's areas")?;
            // Keycloak names an election without an external ID by its ID.
            let authorization_alias = election
                .external_id
                .clone()
                .filter(|alias| !alias.is_empty())
                .unwrap_or_else(|| election.id.clone());
            let mut registered = HashMap::with_capacity(areas.len());
            for area in &areas {
                let count = count_keycloak_enabled_voters_of_areas(
                    keycloak_transaction,
                    &realm,
                    std::slice::from_ref(&area.id),
                    &[],
                    &authorization_alias,
                )
                .await?;
                registered.insert(area.id.clone(), i64::try_from(count)?);
            }
            // Who voted and when, never how or with which ballot.
            // Pseudonymous events name their voters only through the
            // participation flags, which carry no time (`NO_DATE`).
            let accepted = store
                .participation(event_id, Some(election.id.as_str()), None)
                .await?
                .voters;
            let zone = election_time_zone(
                hasura_transaction,
                tenant_uuid,
                event_uuid,
                Uuid::parse_str(&election.id).context("Invalid election ID")?,
            )
            .await?;
            let (mut voter_ids, flagged, dates_voted) = if pseudonymous {
                (
                    store
                        .participating_voters(event_id, Some(election.id.as_str()))
                        .await?,
                    store
                        .privacy_participation_count(event_id, Some(election.id.as_str()))
                        .await?,
                    HashMap::new(),
                )
            } else {
                let first_accepted =
                    first_accepted_ballots(&store.client().await?, event_id, &election.id).await?;
                (
                    first_accepted
                        .iter()
                        .map(|(voter_id, _)| voter_id.clone())
                        .collect(),
                    accepted,
                    dates_voted(&first_accepted, zone)?,
                )
            };
            voter_ids.sort();
            voter_ids.dedup();
            check_population(&election_title, accepted, flagged, voter_ids.len())?;
            let records = fetch_voter_records(keycloak_transaction, &realm, &voter_ids).await?;
            posts.push(PostInput {
                election_dates: get_election_dates(&election, scheduled_events.clone()).ok(),
                election_id: election.id.clone(),
                election_external_id: election.external_id.clone().unwrap_or_default(),
                election_title,
                post,
                areas: areas
                    .iter()
                    .map(|area| {
                        (
                            area.id.clone(),
                            area.name.clone().unwrap_or_else(|| NO_AREA.to_string()),
                        )
                    })
                    .collect(),
                registered,
                voter_ids,
                records,
                dates_voted,
                time_zone: zone.name().to_string(),
            });
        }
        let list = VotedList::build(self.scope(), posts);
        let country = self
            .user_tpl_and_extra_cfg_provider(hasura_transaction)
            .await?
            .1
            .report_options
            .country;
        let areas = match country.as_deref() {
            Some(_) => event_annotated_areas(hasura_transaction, tenant_id, event_id).await?,
            None => vec![],
        };
        let kept = country_area_ids(country.as_deref(), &areas)?;
        match (country, kept) {
            (Some(country), Some(kept)) => {
                list.of_country(country.trim(), &kept.into_iter().collect())
            }
            _ => Ok(list),
        }
    }

    async fn user_data(
        &self,
        list: &VotedList,
        areas: Vec<UserDataArea>,
        batch: Option<BatchInfo>,
    ) -> Result<UserData> {
        let app_version = get_app_version();
        Ok(UserData {
            scope: self.scope(),
            country: list.country.clone(),
            posts: list.posts.clone(),
            areas,
            voted_total: list.rows(),
            batch,
            execution_annotations: ExecutionAnnotations {
                date_printed: get_date_and_time(),
                report_hash: get_report_hash(&ReportType::OV_WHO_VOTED.to_string())
                    .await
                    .unwrap_or_else(|_| "-".to_string()),
                software_version: app_version.clone(),
                app_version,
                app_hash: get_app_hash(),
                executer_username: self.ids.executer_username.clone(),
                results_hash: None,
            },
        })
    }
}

#[async_trait]
impl TemplateRenderer for OVUsersWhoVotedTemplate {
    type UserData = UserData;
    type SystemData = SystemData;

    fn get_report_type(&self) -> ReportType {
        ReportType::OV_WHO_VOTED
    }

    fn get_tenant_id(&self) -> String {
        self.ids.tenant_id.clone()
    }

    fn get_election_event_id(&self) -> String {
        self.ids.election_event_id.clone()
    }

    fn get_initial_template_alias(&self) -> Option<String> {
        self.ids.template_alias.clone()
    }

    fn get_report_origin(&self) -> ReportOriginatedFrom {
        self.ids.report_origin
    }

    fn get_election_id(&self) -> Option<String> {
        self.ids.election_id.clone()
    }

    /// It lists voters by name.
    fn contains_sensitive_data(&self) -> bool {
        true
    }

    /// A list of named voters stays in the document store, behind its
    /// permissions: it is never mailed, also when it is scheduled.
    fn should_send_email(&self, _is_scheduled_task: bool) -> bool {
        false
    }

    fn requested_by(&self) -> Option<String> {
        self.ids.executer_username.clone()
    }

    fn base_name(&self) -> String {
        "ov_who_voted".to_string()
    }

    fn prefix(&self) -> String {
        match &self.ids.election_id {
            Some(election_id) => format!(
                "ov_who_voted_{}_{}",
                self.ids.election_event_id, election_id
            ),
            None => format!("ov_who_voted_{}_all_posts", self.ids.election_event_id),
        }
    }

    async fn count_items(
        &self,
        hasura_transaction: &Transaction<'_>,
        keycloak_transaction: &Transaction<'_>,
    ) -> Result<Option<i64>> {
        Ok(Some(
            self.voted_list(hasura_transaction, keycloak_transaction)
                .await?
                .rows(),
        ))
    }

    /// One PDF while the list fits in a document; batches beyond that.
    fn renders_pdf_in_batches(&self, items_count: i64, per_report_limit: i64) -> bool {
        items_count > per_report_limit
    }

    #[instrument(err, skip_all)]
    async fn prepare_user_data_batch(
        &self,
        hasura_transaction: &Transaction<'_>,
        keycloak_transaction: &Transaction<'_>,
        offset: &mut i64,
        limit: i64,
    ) -> Result<Self::UserData> {
        let list = self
            .voted_list(hasura_transaction, keycloak_transaction)
            .await?;
        let rows = list.rows();
        let limit = limit.max(1);
        let batch = BatchInfo {
            number: *offset / limit + 1,
            total: ((rows + limit - 1) / limit).max(1),
            first_row: (*offset + 1).min(rows),
            last_row: (*offset + limit).min(rows),
        };
        self.user_data(list, list.page(*offset, limit), Some(batch))
            .await
    }

    #[instrument(err, skip_all)]
    async fn prepare_user_data(
        &self,
        hasura_transaction: &Transaction<'_>,
        keycloak_transaction: &Transaction<'_>,
    ) -> Result<Self::UserData> {
        let list = self
            .voted_list(hasura_transaction, keycloak_transaction)
            .await?;
        self.user_data(list, list.areas.clone(), None).await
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

    #[instrument(err, skip_all)]
    async fn write_format(
        &self,
        format: ReportFormat,
        hasura_transaction: &Transaction<'_>,
        keycloak_transaction: &Transaction<'_>,
        stamp: Option<&ConfigurationStamp>,
        directory: &Path,
    ) -> Result<Option<GeneratedFile>> {
        if format != ReportFormat::Csv {
            return Ok(None);
        }
        let list = self
            .voted_list(hasura_transaction, keycloak_transaction)
            .await?;
        let name = format!("{}.{}", self.prefix(), format.extension());
        let path = directory.join(&name);
        let file =
            std::fs::File::create(&path).with_context(|| format!("Error creating {name}"))?;
        let mut file = list.write_csv(std::io::BufWriter::new(file), stamp)?;
        std::io::Write::flush(&mut file).with_context(|| format!("Error writing {name}"))?;
        Ok(Some(GeneratedFile {
            name,
            path: path.to_string_lossy().to_string(),
            media_type: format.media_type().to_string(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn voter(id: &str, last: &str, first: &str, area: &str) -> VoterRecord {
        VoterRecord {
            voter_id: id.to_string(),
            username: format!("user-{id}"),
            first_name: first.to_string(),
            last_name: last.to_string(),
            area_ids: vec![area.to_string()],
            enabled: true,
            found: true,
            ..Default::default()
        }
    }

    fn post(id: &str, title: &str, areas: &[(&str, &str)], voters: Vec<VoterRecord>) -> PostInput {
        PostInput {
            election_id: id.to_string(),
            election_external_id: format!("ext-{id}"),
            election_title: title.to_string(),
            post: format!("{title} Post"),
            election_dates: None,
            areas: areas
                .iter()
                .map(|(id, name)| (id.to_string(), name.to_string()))
                .collect(),
            registered: areas.iter().map(|(id, _)| (id.to_string(), 5)).collect(),
            voter_ids: voters.iter().map(|voter| voter.voter_id.clone()).collect(),
            records: voters
                .into_iter()
                .map(|voter| (voter.voter_id.clone(), voter))
                .collect(),
            dates_voted: HashMap::new(),
            time_zone: "UTC".to_string(),
        }
    }

    fn render(template: &str, data: serde_json::Value) -> String {
        sequent_core::services::reports::render_template_text(
            template,
            data.as_object().unwrap().clone(),
        )
        .unwrap()
    }

    /// 16:30 UTC on 5 December 2026: already the 6th in Manila.
    const LATE_EVENING_UTC: i64 = 1_796_488_200_000_000;
    /// 00:00 UTC on 6 December 2026.
    const MIDNIGHT_UTC: i64 = 1_796_515_200_000_000;

    fn names(area: &UserDataArea) -> Vec<(usize, &str)> {
        area.voters
            .iter()
            .map(|voter| (voter.number, voter.last_name.as_str()))
            .collect()
    }

    #[test]
    fn every_post_is_listed_with_its_areas_and_voters_by_name() {
        let list = VotedList::build(
            ListScope::AllPosts,
            vec![
                post(
                    "p2",
                    "Zeta",
                    &[("a3", "Gamma")],
                    vec![voter("v4", "Ölçer", "Ayşe", "a3")],
                ),
                post(
                    "p1",
                    "Alpha",
                    &[("a2", "Beta"), ("a1", "Alpha")],
                    vec![
                        voter("v1", "dela Cruz", "Juan", "a1"),
                        voter("v2", "Abad", "María", "a1"),
                        voter("v3", "Santos", "José", "a2"),
                    ],
                ),
                post("p3", "Mu", &[("a4", "Delta")], vec![]),
            ],
        );
        assert_eq!(
            list.posts
                .iter()
                .map(|post| (post.election_title.as_str(), post.voted, post.areas))
                .collect::<Vec<_>>(),
            [("Alpha", 3, 2), ("Mu", 0, 1), ("Zeta", 1, 1)]
        );
        assert_eq!(
            list.areas
                .iter()
                .map(|area| area.area_name.as_str())
                .collect::<Vec<_>>(),
            ["Alpha", "Beta", "Delta", "Gamma"]
        );
        // Case is ignored: "dela Cruz" comes after "Abad".
        assert_eq!(names(&list.areas[0]), [(1, "Abad"), (2, "dela Cruz")]);
        assert_eq!(list.areas[0].voted, 2);
        assert_eq!(list.areas[0].not_voted, 3);
        assert_eq!(list.areas[0].total, 5);
        // A Post nobody voted in still prints, empty.
        assert!(list.areas[2].voters.is_empty());
        assert_eq!((list.areas[2].first, list.areas[2].last), (0, 0));
        assert_eq!(list.rows(), 4);
    }

    /// TOR 6.6.4: the list of one country's areas in each Post, and the
    /// Posts that have one.
    #[test]
    fn a_country_s_list_keeps_its_areas_in_each_post() {
        let list = VotedList::build(
            ListScope::AllPosts,
            vec![
                post(
                    "p1",
                    "Alpha",
                    &[("jp-1", "Tokyo"), ("kr-1", "Seoul")],
                    vec![
                        voter("v1", "Abad", "María", "jp-1"),
                        voter("v2", "Santos", "José", "kr-1"),
                        voter("v3", "Reyes", "Ana", "elsewhere"),
                    ],
                ),
                post(
                    "p2",
                    "Zeta",
                    &[("ae-1", "Dubai")],
                    vec![voter("v4", "Cruz", "Juan", "ae-1")],
                ),
            ],
        );
        let japan: HashSet<String> = ["jp-1".to_string()].into_iter().collect();
        let kept = list.clone().of_country("Japan", &japan).unwrap();
        assert_eq!(kept.country.as_deref(), Some("Japan"));
        assert_eq!(
            kept.posts
                .iter()
                .map(|post| (post.election_title.as_str(), post.voted, post.areas))
                .collect::<Vec<_>>(),
            [("Alpha", 1, 1)]
        );
        assert_eq!(
            kept.areas
                .iter()
                .map(|area| area.area_name.as_str())
                .collect::<Vec<_>>(),
            ["Tokyo"]
        );
        assert_eq!(names(&kept.areas[0]), [(1, "Abad")]);
        assert_eq!(kept.rows(), 1);

        let nowhere: HashSet<String> = ["fr-1".to_string()].into_iter().collect();
        assert!(list.clone().of_country("France", &nowhere).is_err());
        assert_eq!(list.country, None);
    }

    #[test]
    fn a_voter_outside_the_posts_areas_or_without_an_account_is_still_listed() {
        let mut input = post(
            "p1",
            "Alpha",
            &[("a1", "Alpha")],
            vec![voter("v1", "Abad", "María", "elsewhere")],
        );
        // The ballot box names a voter whose account is gone.
        input.voter_ids.push("v-gone".to_string());
        let list = VotedList::build(ListScope::Post, vec![input]);
        assert_eq!(list.rows(), 2);
        let unplaced = list.areas.last().unwrap();
        assert_eq!(unplaced.area_name, "");
        assert_eq!(unplaced.area_id, "");
        assert_eq!(unplaced.voted, 2);
        assert!(unplaced.voters.iter().any(|voter| voter.record_missing));
        // The voter's internal ID is never printed for a missing account.
        assert!(unplaced
            .voters
            .iter()
            .all(|voter| !voter.username.contains("v-gone")));
    }

    #[test]
    fn a_voter_with_several_areas_is_listed_once_in_the_first_by_name() {
        let mut both = voter("v1", "Abad", "María", "a2");
        both.area_ids.push("a1".to_string());
        let list = VotedList::build(
            ListScope::Post,
            vec![post(
                "p1",
                "Alpha",
                &[("a1", "North"), ("a2", "Middle")],
                vec![both],
            )],
        );
        assert_eq!(list.rows(), 1);
        assert_eq!(list.areas[0].area_name, "Middle");
        assert_eq!(list.areas[0].voted, 1);
        assert_eq!(list.areas[1].voted, 0);
    }

    #[test]
    fn a_disabled_voter_who_voted_counts_in_the_total_but_not_as_registered() {
        let mut disabled = voter("v1", "Abad", "María", "a1");
        disabled.enabled = false;
        let mut input = post("p1", "Alpha", &[("a1", "North")], vec![disabled]);
        input.registered.insert("a1".to_string(), 2);
        let list = VotedList::build(ListScope::Post, vec![input]);
        let area = &list.areas[0];
        assert_eq!((area.voted, area.not_voted, area.total), (1, 2, 3));
    }

    #[test]
    fn equal_names_list_in_the_same_order_every_time() {
        let twins = || {
            vec![
                voter("v2", "Reyes", "Ana", "a1"),
                voter("v1", "Reyes", "Ana", "a1"),
                voter("v3", "reyes", "ana", "a1"),
            ]
        };
        let first = VotedList::build(
            ListScope::Post,
            vec![post("p1", "Alpha", &[("a1", "North")], twins())],
        );
        let mut reversed = twins();
        reversed.reverse();
        let second = VotedList::build(
            ListScope::Post,
            vec![post("p1", "Alpha", &[("a1", "North")], reversed)],
        );
        assert_eq!(first, second);
        assert_eq!(
            first.areas[0]
                .voters
                .iter()
                .map(|voter| voter.username.as_str())
                .collect::<Vec<_>>(),
            ["user-v1", "user-v2", "user-v3"]
        );
    }

    fn three_areas() -> VotedList {
        VotedList::build(
            ListScope::AllPosts,
            vec![post(
                "p1",
                "Alpha",
                &[("a1", "A"), ("a2", "B"), ("a3", "C")],
                vec![
                    voter("v1", "A1", "x", "a1"),
                    voter("v2", "A2", "x", "a1"),
                    voter("v3", "A3", "x", "a1"),
                    voter("v4", "C1", "x", "a3"),
                    voter("v5", "C2", "x", "a3"),
                ],
            )],
        )
    }

    #[test]
    fn the_batches_cover_every_row_once_and_keep_each_areas_totals() {
        let list = three_areas();
        let first = list.page(0, 2);
        assert_eq!(first.len(), 2, "area A's first rows and empty area B");
        assert_eq!(names(&first[0]), [(1, "A1"), (2, "A2")]);
        assert_eq!((first[0].first, first[0].last, first[0].voted), (1, 2, 3));
        assert!(first[1].voters.is_empty());

        let second = list.page(2, 2);
        assert_eq!(second.len(), 2);
        assert_eq!(names(&second[0]), [(3, "A3")]);
        assert_eq!((second[0].first, second[0].last), (3, 3));
        assert_eq!(names(&second[1]), [(1, "C1")]);

        let third = list.page(4, 2);
        assert_eq!(names(&third[0]), [(2, "C2")]);
        assert!(list.page(6, 2).is_empty());

        let all: usize = (0..3)
            .map(|batch| {
                list.page(batch * 2, 2)
                    .iter()
                    .map(|area| area.voters.len())
                    .sum::<usize>()
            })
            .sum();
        assert_eq!(all as i64, list.rows());
    }

    fn csv(list: &VotedList) -> String {
        String::from_utf8(list.write_csv(Vec::new(), None).unwrap()).unwrap()
    }

    #[test]
    fn the_csv_lists_the_pdfs_rows_with_unicode_quoting_and_no_formulas() {
        let mut tricky = voter("v1", "=HYPERLINK(\"x\")", "Ñiño, \"Jr\"", "a1");
        tricky.middle_name = "李".to_string();
        tricky.suffix = "@sum".to_string();
        let list = VotedList::build(
            ListScope::Post,
            vec![post("p1", "Alpha", &[("a1", "Región Ñ")], vec![tricky])],
        );
        let text = csv(&list);
        let mut reader = csv::Reader::from_reader(text.as_bytes());
        assert_eq!(
            reader.headers().unwrap().iter().collect::<Vec<_>>(),
            CSV_COLUMNS
        );
        let rows: Vec<csv::StringRecord> = reader.records().map(Result::unwrap).collect();
        assert_eq!(rows.len() as i64, list.rows());
        let row: Vec<&str> = rows[0].iter().collect();
        assert_eq!(
            row,
            [
                "p1",
                "ext-p1",
                "Alpha",
                "Alpha Post",
                "a1",
                "Región Ñ",
                "1",
                "'=HYPERLINK(\"x\")",
                "Ñiño, \"Jr\"",
                "李",
                "'@sum",
                "user-v1",
                "found",
                "-"
            ]
        );
        // Quotes and commas are quoted the RFC 4180 way.
        assert!(text.contains("\"Ñiño, \"\"Jr\"\"\""));
    }

    #[test]
    fn a_missing_account_is_a_csv_row_of_its_own_with_no_dash_area() {
        let mut input = post("p1", "Alpha", &[("a1", "North")], vec![]);
        input.voter_ids = vec!["gone-1".to_string(), "gone-2".to_string()];
        let list = VotedList::build(ListScope::Post, vec![input]);
        let text = csv(&list);
        let mut reader = csv::Reader::from_reader(text.as_bytes());
        let rows: Vec<csv::StringRecord> = reader.records().map(Result::unwrap).collect();
        assert_eq!(rows.len(), 2);
        for (index, row) in rows.iter().enumerate() {
            assert_eq!(&row[4], "", "no area ID");
            assert_eq!(&row[5], "", "no area name, and no '-");
            assert_eq!(&row[6], (index + 1).to_string());
            assert_eq!(&row[11], "", "the internal ID is not printed");
            assert_eq!(&row[12], "missing");
        }
        assert!(!text.contains("gone-"));
    }

    #[test]
    fn an_account_without_a_username_is_found_not_missing() {
        let mut nameless = voter("v1", "Abad", "María", "a1");
        nameless.username = String::new();
        let list = VotedList::build(
            ListScope::Post,
            vec![post("p1", "Alpha", &[("a1", "North")], vec![nameless])],
        );
        assert!(!list.areas[0].voters[0].record_missing);
        assert!(csv(&list).trim_end().ends_with(",found,-"));
    }

    #[test]
    fn a_post_without_a_post_annotation_is_named_after_its_title() {
        assert_eq!(post_name("-", "Sample Post 1"), "Sample Post 1");
        assert_eq!(post_name("  ", "Sample Post 1"), "Sample Post 1");
        assert_eq!(post_name("MADRID PE", "Sample Post 1"), "MADRID PE");
    }

    #[test]
    fn the_template_names_the_scope_and_a_continued_part() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.devcontainer/minio/public-assets");
        let template = std::fs::read_to_string(root.join("ov_who_voted_user.hbs")).unwrap();
        let draw = |scope: ListScope, areas: Vec<UserDataArea>| {
            let data = serde_json::json!({"scope": scope, "posts": [], "areas": areas,
                "voted_total": 5, "execution_annotations": {}});
            sequent_core::services::reports::render_template_text(
                &template,
                data.as_object().unwrap().clone(),
            )
            .unwrap()
        };
        let list = three_areas();
        let whole = draw(ListScope::AllPosts, list.areas.clone());
        assert!(whole.contains("All Posts"));
        assert!(!whole.contains("Continued"));
        let one = draw(ListScope::Post, list.page(2, 2));
        assert!(one.contains("One Post"));
        assert!(one.contains("Continued: rows 3 to 3 of 3"));
        assert!(!one.contains("Country:"));

        let data = serde_json::json!({"scope": ListScope::AllPosts, "country": "Japan",
            "posts": [], "areas": [], "voted_total": 0, "execution_annotations": {}});
        let japan = sequent_core::services::reports::render_template_text(
            &template,
            data.as_object().unwrap().clone(),
        )
        .unwrap();
        assert!(japan.contains("Country: Japan"));
    }

    #[test]
    fn a_list_is_printed_only_when_its_voters_are_the_accepted_ones() {
        // A voter-ID Post, or a pseudonymous one whose flags are all accepted.
        assert!(check_population("A", 3, 3, 3).is_ok());
        assert!(check_population("Empty", 0, 0, 0).is_ok());
        // A pending or later-rejected ballot left a flag.
        let pending = check_population("A", 1, 3, 3).unwrap_err().to_string();
        assert!(pending.contains("3 voters are marked as having voted but 1 have an accepted"));
        // The mapping lost voters (a partial or complete purge).
        let purged = check_population("A", 2, 2, 0).unwrap_err().to_string();
        assert!(purged.contains("2 voters have an accepted ballot but 0 can be named"));
    }

    #[test]
    fn the_list_is_never_mailed() {
        let list = OVUsersWhoVotedTemplate::new(origins(None));
        assert!(!list.should_send_email(true));
        assert!(!list.should_send_email(false));
    }

    #[test]
    fn a_voter_is_dated_by_their_first_accepted_ballot_in_the_posts_timezone() {
        let first = [
            ("v1".to_string(), LATE_EVENING_UTC),
            ("v2".to_string(), MIDNIGHT_UTC),
        ];
        let manila = dates_voted(&first, chrono_tz::Asia::Manila).unwrap();
        assert_eq!(manila.len(), 2);
        assert_eq!(manila["v1"], "2026-12-06T00:30:00+08:00");
        assert_eq!(manila["v2"], "2026-12-06T08:00:00+08:00");
        let utc = dates_voted(&first, chrono_tz::UTC).unwrap();
        assert_eq!(utc["v1"], "2026-12-05T16:30:00Z");
        assert!(dates_voted(&[("v1".to_string(), i64::MAX)], chrono_tz::UTC).is_err());
    }

    #[test]
    fn each_listed_voter_carries_their_date_voted_and_one_without_it_a_dash() {
        let mut input = post(
            "p1",
            "Alpha",
            &[("a1", "North")],
            vec![
                voter("v1", "Abad", "x", "a1"),
                voter("v2", "Bello", "x", "a1"),
            ],
        );
        input.dates_voted =
            HashMap::from([("v1".to_string(), "2026-12-06T00:30:00+08:00".to_string())]);
        let list = VotedList::build(ListScope::Post, vec![input]);
        let dates: Vec<&str> = list.areas[0]
            .voters
            .iter()
            .map(|voter| voter.date_voted.as_str())
            .collect();
        assert_eq!(dates, ["2026-12-06T00:30:00+08:00", NO_DATE]);
        let text = csv(&list);
        let mut reader = csv::Reader::from_reader(text.as_bytes());
        let rows: Vec<csv::StringRecord> = reader.records().map(Result::unwrap).collect();
        assert_eq!(&rows[0][13], "2026-12-06T00:30:00+08:00");
        assert_eq!(&rows[1][13], "-", "the list's own dash is not quoted");
    }

    #[test]
    fn a_pseudonymous_events_voters_are_listed_with_a_dash_for_the_date() {
        // Its participation flags carry no time, so `read_list` gives no
        // dates: every voter is listed, none dated.
        let list = three_areas();
        assert!(list
            .areas
            .iter()
            .flat_map(|area| &area.voters)
            .all(|voter| voter.date_voted == NO_DATE));
        let rendered = render(
            r#"{{#each areas}}{{#each voters}}[{{datetime_zone date_voted ../time_zone output_format="%b %d, %Y" style="plain"}}]{{/each}}{{/each}}"#,
            serde_json::json!({"areas": list.areas}),
        );
        assert_eq!(rendered, "[-]".repeat(5));
    }

    #[test]
    fn a_template_prints_each_date_voted_in_its_posts_timezone() {
        let mut input = post(
            "p1",
            "Alpha",
            &[("a1", "North")],
            vec![
                voter("v1", "Abad", "x", "a1"),
                voter("v2", "Bello", "x", "elsewhere"),
                voter("v3", "Cruz", "x", "a1"),
            ],
        );
        input.time_zone = "Asia/Manila".to_string();
        input.dates_voted = dates_voted(
            &[
                ("v1".to_string(), LATE_EVENING_UTC),
                ("v2".to_string(), MIDNIGHT_UTC),
            ],
            chrono_tz::Asia::Manila,
        )
        .unwrap();
        let list = VotedList::build(ListScope::AllPosts, vec![input]);
        let template = r#"{{#each areas}}{{#if voters}}{{#each voters}}<td>{{last_name}}</td><td>{{datetime_zone date_voted ../time_zone output_format="%b %d, %Y" style="plain"}}</td><td>{{datetime from_rfc3339=date_voted output_format="%b %d, %Y"}}</td>{{/each}}{{/if}}<td>{{voting_privilege_voted}}</td>{{/each}}"#;
        let rendered = render(template, serde_json::json!({"areas": list.areas}));
        // In the Post's timezone the vote at 00:30 is on the 6th; the 2025
        // line, `datetime from_rfc3339`, prints the UTC date, the 5th.
        assert!(rendered.contains("<td>Abad</td><td>Dec 06, 2026</td><td>Dec 05, 2026</td>"));
        assert!(rendered.contains("<td>Bello</td><td>Dec 06, 2026</td><td>Dec 06, 2026</td>"));
        assert!(rendered.contains("<td>Cruz</td><td>-</td><td>-</td>"));
        // North counts none; Bello, found outside the Post's areas, is the
        // unnamed area's one.
        assert!(rendered.ends_with(
            "</td><td>0</td><td>Bello</td><td>Dec 06, 2026</td><td>Dec 06, 2026</td><td>1</td>"
        ));
    }

    #[test]
    fn a_template_can_print_each_date_voted_in_a_fixed_zone() {
        let line = r#"{{datetime from_rfc3339=date_voted output_format="%b %d, %Y" with_timezone="Asia/Manila"}}"#;
        // 14:30 in New York on 5 December is 03:30 on the 6th in Manila.
        let new_york = serde_json::json!({"date_voted": "2026-12-05T14:30:00-05:00"});
        assert_eq!(render(line, new_york), "Dec 06, 2026");
        assert_eq!(
            render(line, serde_json::json!({"date_voted": NO_DATE})),
            "-"
        );
    }

    #[test]
    fn voters_found_outside_the_posts_areas_are_its_voting_privilege_voters() {
        let areas = vec![("a1".to_string(), "North".to_string())];
        assert_eq!(
            voted_by_privilege(&areas, &[voter("v1", "A", "x", "a1")]),
            0
        );
        assert_eq!(
            voted_by_privilege(&areas, &[voter("v2", "B", "x", "a9")]),
            1
        );
        let gone = VoterRecord {
            voter_id: "gone".to_string(),
            ..Default::default()
        };
        assert_eq!(
            voted_by_privilege(&areas, &[gone]),
            0,
            "no account, no count"
        );

        let mut input = post(
            "p1",
            "Alpha",
            &[("a1", "North")],
            vec![
                voter("v1", "Abad", "x", "a1"),
                voter("v2", "Bello", "x", "a9"),
            ],
        );
        input.voter_ids.push("gone".to_string());
        let list = VotedList::build(ListScope::Post, vec![input]);
        let counts: Vec<(&str, i64, i64)> = list
            .areas
            .iter()
            .map(|area| {
                (
                    area.area_id.as_str(),
                    area.voted,
                    area.voting_privilege_voted,
                )
            })
            .collect();
        assert_eq!(counts, [("a1", 1, 0), ("", 2, 1)]);
    }

    #[test]
    fn every_posts_list_leaves_out_the_test_elections() {
        let election = |id: &str, annotations: serde_json::Value| -> Election {
            serde_json::from_value(serde_json::json!({
                "id": id,
                "tenant_id": "tenant",
                "election_event_id": "event",
                "annotations": annotations,
            }))
            .unwrap()
        };
        let listed = listed_posts(vec![
            election("official", serde_json::json!({"post": "Sample Post"})),
            election("twin", serde_json::json!({"test_copy_of": "official"})),
            election("blank-mark", serde_json::json!({"test_copy_of": " "})),
            election("plain", serde_json::Value::Null),
        ]);
        let ids: Vec<&str> = listed.iter().map(|election| election.id.as_str()).collect();
        assert_eq!(ids, ["official", "blank-mark", "plain"]);
    }

    #[test]
    fn both_formats_name_the_date_voted_but_no_ballot_or_choice() {
        let list = three_areas();
        let text = csv(&list).to_lowercase();
        let data = serde_json::to_string(&list.areas).unwrap().to_lowercase();
        assert!(text.contains("date_voted"));
        assert!(data.contains("date_voted"));
        for leaked in ["voted_at", "accepted_at", "ballot", "channel", "content"] {
            assert!(!text.contains(leaked), "CSV names {leaked}");
            assert!(!data.contains(leaked), "PDF data names {leaked}");
        }
    }

    #[test]
    fn an_empty_list_writes_only_its_header() {
        let list = VotedList::build(
            ListScope::AllPosts,
            vec![post("p1", "Alpha", &[("a1", "North")], vec![])],
        );
        assert_eq!(csv(&list).lines().count(), 1);
        assert_eq!(list.page(0, 10).len(), 1);
    }

    fn origins(election_id: Option<&str>) -> ReportOrigins {
        ReportOrigins {
            tenant_id: "tenant".to_string(),
            election_event_id: "event".to_string(),
            election_id: election_id.map(str::to_string),
            template_alias: None,
            voter_id: None,
            report_origin: ReportOriginatedFrom::ReportsTab,
            executer_username: Some("admin".to_string()),
            tally_session_id: None,
        }
    }

    #[test]
    fn the_report_is_named_for_all_posts_or_its_post_and_batches_when_large() {
        let all = OVUsersWhoVotedTemplate::new(origins(None));
        assert_eq!(all.get_report_type(), ReportType::OV_WHO_VOTED);
        assert_eq!(all.scope(), ListScope::AllPosts);
        assert_eq!(all.prefix(), "ov_who_voted_event_all_posts");
        assert!(all.contains_sensitive_data());
        assert!(!all.renders_pdf_in_batches(1000, 1000));
        assert!(all.renders_pdf_in_batches(1001, 1000));
        let one = OVUsersWhoVotedTemplate::new(origins(Some("post")));
        assert_eq!(one.scope(), ListScope::Post);
        assert_eq!(one.prefix(), "ov_who_voted_event_post");
        assert_eq!(
            one.output_formats(None).unwrap(),
            vec![ReportFormat::Pdf, ReportFormat::Csv],
            "a report that names no format writes its PDF and its CSV"
        );
    }

    #[tokio::test]
    #[ignore = "requires PostgreSQL configured through KEYCLOAK_DB__*"]
    async fn the_voters_are_looked_up_in_their_realm_with_their_names_and_areas() -> Result<()> {
        let pool = crate::services::database::generate_keycloak_pool().await?;
        let mut client = pool.get().await?;
        let transaction = client.transaction().await?;
        transaction
            .batch_execute(&format!(
                r#"
                CREATE TEMP TABLE realm (id TEXT PRIMARY KEY, name TEXT) ON COMMIT DROP;
                CREATE TEMP TABLE user_entity (
                    id TEXT PRIMARY KEY, realm_id TEXT, username TEXT, first_name TEXT,
                    last_name TEXT, enabled BOOLEAN, service_account_client_link TEXT
                ) ON COMMIT DROP;
                CREATE TEMP TABLE user_attribute (
                    id SERIAL PRIMARY KEY, user_id TEXT, name TEXT, value TEXT
                ) ON COMMIT DROP;
                INSERT INTO realm VALUES ('r1', 'event-a'), ('r2', 'event-b');
                INSERT INTO user_entity VALUES
                    ('v1', 'r1', 'voter-1', 'José', 'Ñúñez', true, NULL),
                    ('v2', 'r1', 'voter-2', NULL, NULL, false, NULL),
                    ('svc', 'r1', 'service', 'S', 'S', true, 'client'),
                    ('other', 'r2', 'other', 'O', 'O', true, NULL);
                INSERT INTO user_attribute (user_id, name, value) VALUES
                    ('v1', '{AREA_ID_ATTR_NAME}', 'a2'),
                    ('v1', '{AREA_ID_ATTR_NAME}', 'a1'),
                    ('v1', '{MIDDLE_NAME_ATTR_NAME}', '李'),
                    ('v1', '{SUFFIX_ATTR_NAME}', 'Jr.'),
                    ('v1', 'dateOfBirth', '2000-01-01'),
                    ('other', '{AREA_ID_ATTR_NAME}', 'a1');
                "#
            ))
            .await?;
        // More than one lookup batch, with IDs nobody holds.
        let mut ids: Vec<String> = (0..VOTER_LOOKUP_BATCH + 5)
            .map(|index| format!("missing-{index}"))
            .collect();
        ids.extend(["v1", "v2", "svc", "other"].map(String::from));
        let records = fetch_voter_records(&transaction, "event-a", &ids).await?;

        assert_eq!(
            records.len(),
            2,
            "service accounts and other realms are left out"
        );
        assert_eq!(
            records["v1"],
            VoterRecord {
                voter_id: "v1".to_string(),
                username: "voter-1".to_string(),
                first_name: "José".to_string(),
                last_name: "Ñúñez".to_string(),
                middle_name: "李".to_string(),
                suffix: "Jr.".to_string(),
                area_ids: vec!["a1".to_string(), "a2".to_string()],
                enabled: true,
                found: true,
            }
        );
        assert_eq!(
            records["v2"],
            VoterRecord {
                voter_id: "v2".to_string(),
                username: "voter-2".to_string(),
                enabled: false,
                found: true,
                ..Default::default()
            }
        );
        assert!(fetch_voter_records(&transaction, "event-a", &[])
            .await?
            .is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn the_default_template_draws_the_preview_with_each_date_voted() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.devcontainer/minio/public-assets");
        let template = std::fs::read_to_string(root.join("ov_who_voted_user.hbs")).unwrap();
        let preview: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(root.join("ov_who_voted.json")).unwrap())
                .unwrap();
        let data: UserData = serde_json::from_value(preview.clone()).unwrap();
        assert_eq!(data.scope, ListScope::AllPosts);
        let rendered = sequent_core::services::reports::render_template_text(
            &template,
            preview.as_object().unwrap().clone(),
        )
        .unwrap();
        assert!(rendered.contains("LIST OF VOTERS WHO ACTUALLY VOTED"));
        for area in &data.areas {
            assert!(rendered.contains(&area.area_name));
        }
        // The scope and the rows of each area, drawn from the data.
        assert!(rendered.contains("All Posts"));
        assert!(!rendered.contains("One Post"));
        assert!(!rendered.contains("Continued"));
        let lower = rendered.to_lowercase();
        // It names voters, so it renders without scripts: nothing in it may
        // depend on one (2025 drew its QR code with a script).
        assert!(!lower.contains("<script"));
        assert!(!lower.contains("qrcode"));
        assert!(rendered.contains("Report hash:"));
        assert!(rendered.contains("Generated by: sample.admin"));
        let system = std::fs::read_to_string(root.join("ov_who_voted_system.hbs")).unwrap();
        assert!(!system.to_lowercase().contains("<script"));
        assert!(rendered.contains("Date voted"));
        // Post B's voter voted at 07:30 in Tokyo, still the 20th there.
        assert!(rendered.contains("Apr 20, 2028"));
        assert!(rendered.contains("No. of EBs with Voting Privilege who voted:"));
        assert!(!lower.contains("voted_at"));
    }
}
