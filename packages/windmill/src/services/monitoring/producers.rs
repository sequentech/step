// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What each data source counts, from what one pass of the snapshot job
//! read: the payload of every scope, for every set of elections viewers may
//! see.
//!
//! Every figure is counted at its own scope from the rows in it, never added
//! up from narrower scopes, so a voter who can vote in two Posts of a region
//! is one voter of the region. A voter belongs to a scope when any of their
//! rows does, and what they count there is read from those rows only: they
//! voted in a Post when they voted in that election.
//!
//! Scopes are the ones [`ScopeKey`] names: the whole event, each region,
//! Post and country, and each country within a region or a Post. Only
//! scopes with something in them get a payload; a scope with none shows as
//! zero, which the reader builds with [`empty_payload`].
//!
//! Every payload has the same shape whatever is in it: every measure of its
//! source, every group its source can be grouped by (empty when nobody is
//! in it) and, for a source with voter dimensions, the cube. A query never
//! finds a figure missing only because nobody is in it.

use super::voting_activity::{applies_in_scope, unavailable_filters, VoteActivity};
use chrono::{DateTime, Duration, Offset, Timelike, Utc};
use chrono_tz::Tz;
use sequent_core::ballot::{LifecycleWindowState, LockedDown};
use sequent_core::monitoring::config::Settings;
use sequent_core::monitoring::payload::{
    Bucket, Counts, Cube, CubeCell, GroupRow, Notice, PostRow, ScopePayload, UNKNOWN_KEY,
};
use sequent_core::monitoring::scope::ScopeKey;
use sequent_core::monitoring::sources::{
    BuiltinDimension, DataSourceId, DetectionCategory, HelpdeskIssueStatus, Measure,
    PendingProducer, PostState, Producer, QueryTemplate, VoterDimensions,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use strum::IntoEnumIterator;
use uuid::Uuid;

/// A voter's latest application.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Enrollment {
    Pending,
    Accepted,
    Rejected,
}

/// One `monitoring_voter` row: a voter in one election.
#[derive(Debug, Clone, PartialEq)]
pub struct VoterRow {
    pub voter_id: String,
    pub election_id: Uuid,
    pub region: Option<String>,
    pub country: Option<String>,
    pub dims: BTreeMap<String, String>,
    pub pre_enrolled_at: Option<DateTime<Utc>>,
    pub first_voted_at: Option<DateTime<Utc>>,
    /// Timestamp-free private participation state.
    pub has_voted: bool,
    pub enrollment: Option<Enrollment>,
    pub enrollment_reason: Option<String>,
    pub enrollment_decided_at: Option<DateTime<Utc>>,
    /// When the voter's credentials were issued, as the source's producer
    /// reads it: see
    /// [`sequent_core::monitoring::sources::InterimRule::CredentialsAtPasswordSet`].
    pub credentials_at: Option<DateTime<Utc>>,
}

/// An application stored under no voter: a pending one, or a rejection
/// that named no voter already enrolled. It counts once, for enrollment
/// decisions only, in the elections of the area it applied in.
#[derive(Debug, Clone, PartialEq)]
pub struct UnlinkedApplication {
    pub id: String,
    pub area_id: Uuid,
    pub enrollment: Enrollment,
    pub reason: Option<String>,
    pub decided_at: Option<DateTime<Utc>>,
}

/// An election of the event: a Post.
#[derive(Debug, Clone, PartialEq)]
pub struct Post {
    pub id: Uuid,
    pub name: String,
    /// Every region the Post is in: its own annotation, its areas' or its
    /// voters', as the settings read regions. None: Unknown.
    pub regions: BTreeSet<String>,
    /// Where it stands in the poll.
    pub poll: PostState,
    /// Where it stands in final testing and lockdown.
    pub final_testing: PostState,
    /// Where it stands in counting and transmission.
    pub counting: PostState,
    /// For an ERT test twin, the Post whose test votes its ballots are: the
    /// official election its `test_copy_of` names, or the twin itself when
    /// that election is not in the event. `None` for an official election.
    pub test_copy_of: Option<Uuid>,
}

/// Sign-in attempts of one kind in one 15-minute bucket.
#[derive(Debug, Clone, PartialEq)]
pub struct LoginRow {
    pub bucket_start: DateTime<Utc>,
    pub event_type: String,
    /// Whether the username named a voter.
    pub registered: bool,
    pub area_id: Option<Uuid>,
    pub attempts: u64,
}

/// A helpdesk issue recorded in Step: see
/// [`sequent_core::monitoring::sources::InterimRule::IssuesRecordedInStep`].
#[derive(Debug, Clone, PartialEq)]
pub struct IssueRow {
    /// The Post it concerns; `None` when it concerns no one Post.
    pub post_id: Option<Uuid>,
    /// The region as reported; `None` takes the Post's.
    pub region: Option<String>,
    pub category: String,
    pub status: HelpdeskIssueStatus,
    pub reported_at: DateTime<Utc>,
}

/// A set of elections a viewer may see, and its key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElectionSet {
    pub key: String,
    pub elections: BTreeSet<Uuid>,
}

/// What a pass read of an event. Owned, so a pass counts it off the async
/// runtime.
#[derive(Debug, Clone)]
pub struct EventFacts {
    pub settings: Settings,
    pub zone: Tz,
    pub posts: Vec<Post>,
    /// Sorted by voter.
    pub voters: Vec<VoterRow>,
    /// Applications stored under no voter, by id.
    pub unlinked_applications: Vec<UnlinkedApplication>,
    /// The elections each area votes in.
    pub area_elections: HashMap<Uuid, Vec<Uuid>>,
    /// Each area's region, when the settings read regions from an area
    /// annotation; empty otherwise.
    pub area_regions: HashMap<Uuid, String>,
    pub logins: Vec<LoginRow>,
    pub issues: Vec<IssueRow>,
    /// Present only in a pseudonymous event. Already scoped and deduplicated by
    /// the ballot box, never a timeline of named or pseudonymous individuals.
    pub(super) private_vote_activity: Option<VoteActivity>,
}

/// Whether a source was counted, and why not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceStatus {
    Connected,
    NotConnected(PendingProducer),
}

/// A source's figures for one set of elections.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceFigures {
    pub source: DataSourceId,
    pub election_set_key: String,
    pub status: SourceStatus,
    /// By [`ScopeKey::canonical`].
    pub scopes: BTreeMap<String, ScopePayload>,
}

/// The builtin dimensions a source's payloads hold groups of: those its
/// by_group template reads from the payload's groups. Posts by state are
/// worked out from the Posts, not stored.
pub fn group_dimensions(source: DataSourceId) -> Vec<BuiltinDimension> {
    let spec = source.spec();
    if !spec.has_template(QueryTemplate::ByGroup) {
        return Vec::new();
    }
    spec.builtin_dimensions
        .iter()
        .copied()
        .filter(|dimension| *dimension != BuiltinDimension::State)
        .collect()
}

/// The voter dimensions a source's cube has, in the settings' order; `None`
/// when the source has no cube or the settings name no dimension.
pub fn cube_dimensions(source: DataSourceId, settings: &Settings) -> Option<Vec<String>> {
    (source.spec().voter_dimensions == VoterDimensions::Configured
        && !settings.dimensions.is_empty())
    .then(|| settings.dimensions.keys().cloned().collect())
}

/// A counted scope with nothing in it: every measure of the source at zero,
/// every group empty, and the cube with no cells. Built by the reader for a
/// scope a run holds no payload of, which for sign-ins is never the whole
/// event (always written), so it says unregistered attempts are excluded.
pub fn empty_payload(source: DataSourceId, settings: &Settings) -> ScopePayload {
    ScopePayload {
        totals: zeros(source),
        groups: group_dimensions(source)
            .into_iter()
            .map(|dimension| (dimension.to_string(), Vec::new()))
            .collect(),
        cube: cube_dimensions(source, settings).map(|dimensions| Cube {
            dimensions,
            cells: Vec::new(),
        }),
        notices: if source == DataSourceId::AccessSecurity {
            vec![Notice::UnregisteredAttemptsExcluded]
        } else {
            interim_notices(source)
        },
        ..ScopePayload::default()
    }
}

/// The notice of the stand-in rule a source is counted by, if any.
fn interim_notices(source: DataSourceId) -> Vec<Notice> {
    match source.spec().producer {
        Producer::Interim(rule) => vec![rule.notice()],
        Producer::Available | Producer::Pending(_) => Vec::new(),
    }
}

/// Every measure of `source` at zero.
fn zeros(source: DataSourceId) -> Counts {
    source
        .spec()
        .measures
        .iter()
        .map(|measure| (*measure, 0))
        .collect()
}

/// `counts` with every measure of `source`, those it lacks at zero.
fn complete(source: DataSourceId, counts: Counts) -> Counts {
    let mut all = zeros(source);
    add(&mut all, &counts);
    all
}

/// Every source's figures for every set.
pub fn produce(facts: &EventFacts, sets: &[ElectionSet]) -> Vec<SourceFigures> {
    let mut figures = Vec::new();
    for set in sets {
        let mut voters = voter_sources(facts, set);
        let posts = post_sources(facts, set);
        let logins = access_security(facts, set);
        let detections = attack_detections(facts, set);
        let issues = helpdesk(facts, set);
        for source in DataSourceId::iter() {
            let (status, scopes) = match source.spec().producer {
                Producer::Pending(pending) => {
                    (SourceStatus::NotConnected(pending), BTreeMap::new())
                }
                Producer::Available | Producer::Interim(_) => (
                    SourceStatus::Connected,
                    match source {
                        DataSourceId::PollStatus => posts.poll.clone(),
                        DataSourceId::FinalTestingLockdown => posts.final_testing.clone(),
                        DataSourceId::CountingTransmission => posts.counting.clone(),
                        DataSourceId::AccessSecurity => logins.clone(),
                        DataSourceId::AttackDetections => detections.clone(),
                        DataSourceId::Helpdesk => issues.clone(),
                        _ => voters.remove(&source).unwrap_or_default(),
                    },
                ),
            };
            figures.push(SourceFigures {
                source,
                election_set_key: set.key.clone(),
                status,
                scopes,
            });
        }
    }
    figures
}

fn canonical(region: Option<&str>, post: Option<Uuid>, country: Option<&str>) -> String {
    ScopeKey {
        region: region.map(str::to_string),
        post: post.map(|post| post.to_string()),
        country: country.map(str::to_string),
    }
    .canonical()
}

/// Whether a row's ballots are votes or test votes: those cast in an ERT
/// test twin are test votes, never votes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ballots {
    Votes,
    TestVotes,
}

/// A voter's row at the Post it counts for: its own election's, or for a
/// row of a test twin, the Post the twin copies.
#[derive(Debug, Clone, Copy)]
struct Placed<'r> {
    row: &'r VoterRow,
    post: Uuid,
    ballots: Ballots,
}

/// The scopes a row lies in.
fn row_scopes(placed: &Placed<'_>) -> Vec<String> {
    let row = placed.row;
    vote_scopes(placed.post, row.region.as_deref(), row.country.as_deref())
}

pub(super) fn vote_scopes(post: Uuid, region: Option<&str>, country: Option<&str>) -> Vec<String> {
    let post = Some(post);
    let mut scopes = vec![canonical(None, None, None), canonical(None, post, None)];
    if region.is_some() {
        scopes.push(canonical(region, None, None));
    }
    if country.is_some() {
        scopes.push(canonical(None, None, country));
        scopes.push(canonical(None, post, country));
        if region.is_some() {
            scopes.push(canonical(region, None, country));
        }
    }
    scopes
}

/// What one voter counts as over some of their rows.
struct Facts<'r> {
    has_voted: bool,
    pre_enrolled_at: Option<DateTime<Utc>>,
    first_voted_at: Option<DateTime<Utc>>,
    has_test_voted: bool,
    /// The voter's first ballot in a test twin.
    test_voted_at: Option<DateTime<Utc>>,
    dims: &'r BTreeMap<String, String>,
    enrollment: Option<Enrollment>,
    reason: Option<&'r str>,
    decided_at: Option<DateTime<Utc>>,
    credentials_at: Option<DateTime<Utc>>,
}

fn has_voted(row: &VoterRow) -> bool {
    row.has_voted || row.first_voted_at.is_some()
}

fn facts_of<'r>(rows: &[Placed<'r>]) -> Facts<'r> {
    let first = rows[0].row;
    let cast = |ballots: Ballots| {
        rows.iter()
            .filter(move |placed| placed.ballots == ballots)
            .map(|placed| placed.row)
    };
    Facts {
        has_voted: cast(Ballots::Votes).any(has_voted),
        pre_enrolled_at: rows
            .iter()
            .filter_map(|placed| placed.row.pre_enrolled_at)
            .min(),
        first_voted_at: cast(Ballots::Votes)
            .filter_map(|row| row.first_voted_at)
            .min(),
        has_test_voted: cast(Ballots::TestVotes).any(has_voted),
        test_voted_at: cast(Ballots::TestVotes)
            .filter_map(|row| row.first_voted_at)
            .min(),
        dims: &first.dims,
        enrollment: first.enrollment,
        reason: first.enrollment_reason.as_deref(),
        decided_at: first.enrollment_decided_at,
        credentials_at: rows
            .iter()
            .filter_map(|placed| placed.row.credentials_at)
            .min(),
    }
}

/// The sources counted from a voter's votes: their rows in official
/// elections only, so a test ballot is never a vote.
const VOTER_SOURCES: [DataSourceId; 4] = [
    DataSourceId::VoterTurnout,
    DataSourceId::EnrollmentDecisions,
    DataSourceId::VotingCredentials,
    DataSourceId::VotingEnrollmentActivity,
];

/// The sources counted from a voter's test votes: every row, each test
/// twin's at the Post it copies.
const TEST_SOURCES: [DataSourceId; 1] = [DataSourceId::TestVoting];

/// A source's counts of one voter, and when each happened, for the series.
fn voter_counts(
    source: DataSourceId,
    facts: &Facts<'_>,
) -> (Counts, Vec<(Measure, DateTime<Utc>)>) {
    let one = |yes: bool| u64::from(yes);
    let accepted = facts.enrollment == Some(Enrollment::Accepted);
    let rejected = facts.enrollment == Some(Enrollment::Rejected);
    let mut events = Vec::new();
    let counts: Counts = match source {
        DataSourceId::VoterTurnout => {
            events.extend(facts.first_voted_at.map(|at| (Measure::Voted, at)));
            [
                (Measure::Registered, 1),
                (Measure::PreEnrolled, one(facts.pre_enrolled_at.is_some())),
                (Measure::Voted, one(facts.has_voted)),
                (
                    Measure::VotedPreEnrolled,
                    one(facts.pre_enrolled_at.is_some() && facts.has_voted),
                ),
            ]
            .into()
        }
        DataSourceId::EnrollmentDecisions => {
            if let Some(at) = facts.decided_at {
                if accepted {
                    events.push((Measure::Approved, at));
                } else if rejected {
                    events.push((Measure::Disapproved, at));
                }
            }
            [
                (Measure::Applications, one(facts.enrollment.is_some())),
                (
                    Measure::Pending,
                    one(facts.enrollment == Some(Enrollment::Pending)),
                ),
                (Measure::Approved, one(accepted)),
                (Measure::Disapproved, one(rejected)),
            ]
            .into()
        }
        DataSourceId::VotingCredentials => {
            // Approved: accepted, or imported without an application.
            let approved = facts.enrollment.is_none() || accepted;
            let issued = facts.credentials_at.filter(|_| approved);
            events.extend(issued.map(|at| (Measure::CredentialsIssued, at)));
            [
                (Measure::Approved, one(approved)),
                (Measure::CredentialsIssued, one(issued.is_some())),
            ]
            .into()
        }
        DataSourceId::VotingEnrollmentActivity => {
            if accepted {
                events.extend(facts.decided_at.map(|at| (Measure::Approved, at)));
            }
            events.extend(facts.first_voted_at.map(|at| (Measure::Voted, at)));
            [
                (Measure::Approved, one(accepted)),
                (Measure::Voted, one(facts.has_voted)),
            ]
            .into()
        }
        DataSourceId::TestVoting => {
            let pre_enrolled = facts.pre_enrolled_at.is_some();
            let test_voted = pre_enrolled && facts.has_test_voted;
            if test_voted {
                events.extend(facts.test_voted_at.map(|at| (Measure::TestVoted, at)));
            }
            [
                (Measure::PreEnrolled, one(pre_enrolled)),
                (Measure::TestVoted, one(test_voted)),
            ]
            .into()
        }
        _ => Counts::new(),
    };
    (counts, events)
}

fn add(into: &mut Counts, counts: &Counts) {
    for (measure, count) in counts {
        *into.entry(*measure).or_default() += count;
    }
}

/// A scope's payload while it is counted.
#[derive(Default)]
struct Tally {
    totals: Counts,
    cube: BTreeMap<Vec<String>, Counts>,
    groups: BTreeMap<String, BTreeMap<String, Counts>>,
    series: BTreeMap<DateTime<Utc>, Counts>,
    notices: BTreeSet<Notice>,
}

impl Tally {
    fn group(&mut self, dimension: BuiltinDimension, key: &str, counts: &Counts) {
        add(
            self.groups
                .entry(dimension.to_string())
                .or_default()
                .entry(key.to_string())
                .or_default(),
            counts,
        );
    }

    fn event(&mut self, zone: Tz, measure: Measure, at: DateTime<Utc>, count: u64) {
        *self
            .series
            .entry(hour_start(zone, at))
            .or_default()
            .entry(measure)
            .or_default() += count;
    }

    /// The payload of `source`, in the shape of [`empty_payload`].
    fn payload(
        mut self,
        source: DataSourceId,
        settings: &Settings,
        zone: Tz,
        labels: &HashMap<String, String>,
    ) -> ScopePayload {
        for dimension in group_dimensions(source) {
            self.groups.entry(dimension.to_string()).or_default();
        }
        let groups = self
            .groups
            .into_iter()
            .map(|(dimension, rows)| {
                let rows = rows
                    .into_iter()
                    .map(|(key, counts)| GroupRow {
                        label: group_label(source, &dimension, &key, labels),
                        key,
                        counts: complete(source, counts),
                    })
                    .collect();
                (dimension, rows)
            })
            .collect();
        let cells = self.cube;
        ScopePayload {
            totals: complete(source, self.totals),
            groups,
            cube: cube_dimensions(source, settings).map(|dimensions| Cube {
                dimensions,
                cells: cells
                    .into_iter()
                    .map(|(values, counts)| CubeCell {
                        values,
                        counts: complete(source, counts),
                    })
                    .collect(),
            }),
            posts: Vec::new(),
            series: series(zone, &self.series, series_measures(source)),
            private_voting_time_zone: None,
            notices: self
                .notices
                .into_iter()
                .chain(interim_notices(source))
                .collect(),
        }
    }
}

/// How a group row is shown when that differs from its key: a Post's name,
/// a detection category's words.
fn group_label(
    source: DataSourceId,
    dimension: &str,
    key: &str,
    labels: &HashMap<String, String>,
) -> Option<String> {
    if dimension == BuiltinDimension::Post.to_string() {
        labels.get(key).cloned()
    } else if source == DataSourceId::AttackDetections
        && dimension == BuiltinDimension::Category.to_string()
    {
        key.parse::<DetectionCategory>()
            .ok()
            .map(|category| category.label().to_string())
    } else {
        None
    }
}

/// The UTC instant a local hour of `zone` starts, for the hour `at` is in.
pub fn hour_start(zone: Tz, at: DateTime<Utc>) -> DateTime<Utc> {
    let local = at.with_timezone(&zone);
    at - Duration::seconds(i64::from(local.minute() * 60 + local.second()))
        - Duration::nanoseconds(i64::from(local.nanosecond()))
}

/// Hourly buckets from the first to the last with any count, none missing
/// between, each carrying every measure the source puts in series.
pub(super) fn series(
    zone: Tz,
    hours: &BTreeMap<DateTime<Utc>, Counts>,
    measures: &[Measure],
) -> Vec<Bucket> {
    let (Some(first), Some(last)) = (hours.keys().next(), hours.keys().next_back()) else {
        return Vec::new();
    };
    let mut buckets = Vec::new();
    let mut hour = *first;
    while hour <= *last {
        let local = hour.with_timezone(&zone);
        let offset = local.offset().fix().local_minus_utc();
        let mut counts: Counts = measures.iter().map(|measure| (*measure, 0)).collect();
        if let Some(found) = hours.get(&hour) {
            add(&mut counts, found);
        }
        buckets.push(Bucket {
            start: local.format("%Y-%m-%dT%H:%M:%S").to_string(),
            day: local.format("%Y-%m-%d").to_string(),
            utc_offset: format!(
                "{}{:02}:{:02}",
                if offset < 0 { '-' } else { '+' },
                offset.abs() / 3600,
                offset.abs() % 3600 / 60
            ),
            counts,
        });
        let mut next = hour_start(zone, hour + Duration::hours(1));
        if next <= hour {
            next = hour_start(zone, hour + Duration::hours(2));
        }
        hour = next;
    }
    buckets
}

fn series_measures(source: DataSourceId) -> &'static [Measure] {
    source.spec().series_measures
}

fn post_labels(facts: &EventFacts) -> HashMap<String, String> {
    facts
        .posts
        .iter()
        .map(|post| (post.id.to_string(), post.name.clone()))
        .collect()
}

/// Turnout, test voting, enrollment decisions, credentials and voting and
/// enrollment activity. A test twin's rows count only for test voting, at
/// the Post the twin copies.
fn voter_sources(
    facts: &EventFacts,
    set: &ElectionSet,
) -> BTreeMap<DataSourceId, BTreeMap<String, ScopePayload>> {
    let dimensions: Vec<String> = facts.settings.dimensions.keys().cloned().collect();
    let mut tallies: BTreeMap<DataSourceId, BTreeMap<String, Tally>> = BTreeMap::new();
    let twins: HashMap<Uuid, Uuid> = facts
        .posts
        .iter()
        .filter_map(|post| Some((post.id, post.test_copy_of?)))
        .collect();
    let rows: Vec<&VoterRow> = facts
        .voters
        .iter()
        .filter(|row| set.elections.contains(&row.election_id))
        .collect();
    for voter in rows.chunk_by(|a, b| a.voter_id == b.voter_id) {
        let placed: Vec<Placed> = voter
            .iter()
            .map(|row| match twins.get(&row.election_id) {
                Some(post) => Placed {
                    row,
                    post: *post,
                    ballots: Ballots::TestVotes,
                },
                None => Placed {
                    row,
                    post: row.election_id,
                    ballots: Ballots::Votes,
                },
            })
            .collect();
        let votes: Vec<Placed> = placed
            .iter()
            .copied()
            .filter(|placed| placed.ballots == Ballots::Votes)
            .collect();
        count_voter(facts, &dimensions, &mut tallies, &votes, &VOTER_SOURCES);
        count_voter(facts, &dimensions, &mut tallies, &placed, &TEST_SOURCES);
    }
    for application in &facts.unlinked_applications {
        let rows = unlinked_rows(facts, set, &twins, application);
        let placed: Vec<Placed> = rows
            .iter()
            .map(|row| Placed {
                row,
                post: row.election_id,
                ballots: Ballots::Votes,
            })
            .collect();
        if !placed.is_empty() {
            count_voter(
                facts,
                &dimensions,
                &mut tallies,
                &placed,
                &[DataSourceId::EnrollmentDecisions],
            );
        }
    }
    if let Some(activity) = &facts.private_vote_activity {
        let scopes = tallies
            .entry(DataSourceId::VotingEnrollmentActivity)
            .or_default();
        if let Some(counts) = activity.get(&set.key) {
            for (key, votes) in counts {
                let timeline = scopes.entry(key.clone()).or_default();
                for (hour, voters) in votes {
                    timeline
                        .series
                        .entry(*hour)
                        .or_default()
                        .insert(Measure::Voted, *voters);
                }
            }
        }
        let unavailable = unavailable_filters(&facts.settings.scope);
        for (key, timeline) in scopes {
            if let Some(scope) = ScopeKey::from_canonical(key) {
                timeline.notices.extend(
                    unavailable
                        .iter()
                        .copied()
                        .filter(|notice| applies_in_scope(&scope, *notice)),
                );
            }
        }
    }
    let labels = post_labels(facts);
    tallies
        .into_iter()
        .map(|(source, scopes)| {
            let scopes = scopes
                .into_iter()
                .map(|(scope, tally)| {
                    let mut payload = tally.payload(source, &facts.settings, facts.zone, &labels);
                    if source == DataSourceId::VotingEnrollmentActivity
                        && facts.private_vote_activity.is_some()
                    {
                        payload.private_voting_time_zone = Some(facts.zone.name().to_string());
                    }
                    (scope, payload)
                })
                .collect();
            (source, scopes)
        })
        .collect()
}

/// An application stored under no voter as rows of an applicant who is no
/// voter (`application:<id>`, which no voter id is): one in each official
/// election of the set its area votes in, in the area's region.
fn unlinked_rows(
    facts: &EventFacts,
    set: &ElectionSet,
    twins: &HashMap<Uuid, Uuid>,
    application: &UnlinkedApplication,
) -> Vec<VoterRow> {
    let Some(elections) = facts.area_elections.get(&application.area_id) else {
        return Vec::new();
    };
    let elections: BTreeSet<Uuid> = elections
        .iter()
        .copied()
        .filter(|election| set.elections.contains(election) && !twins.contains_key(election))
        .collect();
    elections
        .into_iter()
        .map(|election_id| VoterRow {
            voter_id: format!("application:{}", application.id),
            election_id,
            region: facts.area_regions.get(&application.area_id).cloned(),
            country: None,
            dims: BTreeMap::new(),
            pre_enrolled_at: None,
            first_voted_at: None,
            has_voted: false,
            enrollment: Some(application.enrollment),
            enrollment_reason: application.reason.clone(),
            enrollment_decided_at: application.decided_at,
            credentials_at: None,
        })
        .collect()
}

/// Counts one voter's `rows` towards `sources`, at every scope a row lies
/// in.
fn count_voter(
    facts: &EventFacts,
    dimensions: &[String],
    tallies: &mut BTreeMap<DataSourceId, BTreeMap<String, Tally>>,
    rows: &[Placed<'_>],
    sources: &[DataSourceId],
) {
    let mut scopes: BTreeMap<String, Vec<Placed>> = BTreeMap::new();
    for row in rows {
        for scope in row_scopes(row) {
            scopes.entry(scope).or_default().push(*row);
        }
    }
    for (scope, rows) in scopes {
        let whole = facts_of(&rows);
        let groups: [(BuiltinDimension, Vec<(String, Vec<Placed>)>); 3] = [
            (
                BuiltinDimension::Region,
                partition(&rows, |placed| placed.row.region.clone()),
            ),
            (
                BuiltinDimension::Post,
                partition(&rows, |placed| Some(placed.post.to_string())),
            ),
            (
                BuiltinDimension::Country,
                partition(&rows, |placed| placed.row.country.clone()),
            ),
        ];
        for source in sources.iter().copied() {
            let tally = tallies
                .entry(source)
                .or_default()
                .entry(scope.clone())
                .or_default();
            let (counts, events) = voter_counts(source, &whole);
            add(&mut tally.totals, &counts);
            for (measure, at) in events {
                // Only the chart's timed Voted measure changes. Never take an
                // individual timestamp from the voter projection in this mode.
                if source != DataSourceId::VotingEnrollmentActivity
                    || measure != Measure::Voted
                    || facts.private_vote_activity.is_none()
                {
                    tally.event(facts.zone, measure, at, 1);
                }
            }
            if source.spec().voter_dimensions == VoterDimensions::Configured
                && !dimensions.is_empty()
            {
                let values = dimensions
                    .iter()
                    .map(|name| {
                        whole
                            .dims
                            .get(name)
                            .cloned()
                            .unwrap_or_else(|| UNKNOWN_KEY.to_string())
                    })
                    .collect();
                add(tally.cube.entry(values).or_default(), &counts);
            }
            if source == DataSourceId::EnrollmentDecisions
                && whole.enrollment == Some(Enrollment::Rejected)
            {
                // The voters disapproved for the reason: each one
                // application, disapproved.
                tally.group(
                    BuiltinDimension::Reason,
                    whole.reason.unwrap_or(UNKNOWN_KEY),
                    &counts,
                );
            }
            if source == DataSourceId::VotingEnrollmentActivity {
                continue;
            }
            for (dimension, parts) in &groups {
                for (key, part) in parts {
                    let (counts, _) = voter_counts(source, &facts_of(part));
                    tally.group(*dimension, key, &counts);
                }
            }
        }
    }
}

/// Rows by the value `key` reads, a missing one under [`UNKNOWN_KEY`].
fn partition<'r>(
    rows: &[Placed<'r>],
    key: impl Fn(&Placed<'r>) -> Option<String>,
) -> Vec<(String, Vec<Placed<'r>>)> {
    let mut parts: BTreeMap<String, Vec<Placed<'r>>> = BTreeMap::new();
    for row in rows {
        parts
            .entry(key(row).unwrap_or_else(|| UNKNOWN_KEY.to_string()))
            .or_default()
            .push(*row);
    }
    parts.into_iter().collect()
}

struct PostSources {
    poll: BTreeMap<String, ScopePayload>,
    final_testing: BTreeMap<String, ScopePayload>,
    counting: BTreeMap<String, ScopePayload>,
}

/// A Post's regions as one row shows them: the region of a region scope,
/// else all of them.
fn shown_region(post: &Post, region_scope: Option<&str>) -> Option<String> {
    match region_scope {
        Some(region) => Some(region.to_string()),
        None if post.regions.is_empty() => None,
        None => Some(post.regions.iter().cloned().collect::<Vec<_>>().join(", ")),
    }
}

/// Poll status, final testing and lockdown, and counting and transmission.
/// A Post is counted in every
/// region it is in, so at a scope with Posts of several regions the region
/// groups may add up to more than the Posts: each group is counted on its
/// own, as every group is.
fn post_sources(facts: &EventFacts, set: &ElectionSet) -> PostSources {
    let mut posts: Vec<&Post> = facts
        .posts
        .iter()
        .filter(|post| set.elections.contains(&post.id))
        .collect();
    posts.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    let labels = post_labels(facts);
    let for_source = |source: DataSourceId, state: fn(&Post) -> PostState| {
        let spec = source.spec();
        // Each scope's Posts, and the region it is of, if it is a region's.
        let mut scopes: BTreeMap<String, (Option<&str>, Vec<&Post>)> = BTreeMap::new();
        for post in &posts {
            scopes
                .entry(canonical(None, None, None))
                .or_default()
                .1
                .push(post);
            scopes
                .entry(canonical(None, Some(post.id), None))
                .or_default()
                .1
                .push(post);
            for region in &post.regions {
                let entry = scopes
                    .entry(canonical(Some(region), None, None))
                    .or_insert_with(|| (Some(region.as_str()), Vec::new()));
                entry.1.push(post);
            }
        }
        scopes
            .into_iter()
            .map(|(scope, (region_scope, in_scope))| {
                let mut tally = Tally::default();
                let mut rows = Vec::new();
                for post in in_scope {
                    let state = state(post);
                    let counts: Counts = spec
                        .measures
                        .iter()
                        .map(|measure| (*measure, u64::from(state.has_reached(*measure))))
                        .collect();
                    add(&mut tally.totals, &counts);
                    tally.group(BuiltinDimension::Post, &post.id.to_string(), &counts);
                    match region_scope {
                        Some(region) => tally.group(BuiltinDimension::Region, region, &counts),
                        None if post.regions.is_empty() => {
                            tally.group(BuiltinDimension::Region, UNKNOWN_KEY, &counts)
                        }
                        None => {
                            for region in &post.regions {
                                tally.group(BuiltinDimension::Region, region, &counts);
                            }
                        }
                    }
                    rows.push(PostRow {
                        post_id: post.id.to_string(),
                        post: post.name.clone(),
                        region: shown_region(post, region_scope),
                        state: Some(state),
                        counts,
                    });
                }
                let mut payload = tally.payload(source, &facts.settings, facts.zone, &labels);
                // Groups keyed by Post keep the Posts' order.
                if let Some(by_post) = payload.groups.get_mut(&BuiltinDimension::Post.to_string()) {
                    let order: HashMap<&str, usize> = rows
                        .iter()
                        .enumerate()
                        .map(|(at, row)| (row.post_id.as_str(), at))
                        .collect();
                    by_post.sort_by_key(|row| order.get(row.key.as_str()).copied());
                }
                payload.posts = rows;
                (scope, payload)
            })
            .collect()
    };
    PostSources {
        poll: for_source(DataSourceId::PollStatus, |post| post.poll),
        final_testing: for_source(DataSourceId::FinalTestingLockdown, |post| {
            post.final_testing
        }),
        counting: for_source(DataSourceId::CountingTransmission, |post| post.counting),
    }
}

/// The measures a Keycloak event type counts towards: a failure counts as
/// one of every failure and one of its kind, by whether the username named
/// an account.
pub fn login_measures(event_type: &str, registered: bool) -> &'static [Measure] {
    match (event_type, registered) {
        ("LOGIN", _) => &[Measure::Logins],
        ("LOGIN_ERROR", true) => &[Measure::LoginFailures, Measure::LoginFailuresValidUser],
        ("LOGIN_ERROR", false) => &[Measure::LoginFailures, Measure::LoginFailuresUnregistered],
        ("RESET_PASSWORD" | "UPDATE_PASSWORD", _) => &[Measure::PasswordResets],
        ("SEND_RESET_PASSWORD", _) => &[Measure::PasswordResetRequests],
        _ => &[],
    }
}

/// Sign-in attempts. An attempt by a voter belongs to the Posts their area
/// votes in, and to the region of the area when the settings read regions
/// from areas, else to the regions of those Posts. One by an unknown
/// username belongs to no Post and is counted for the whole event only. One
/// by a voter with no area, or whose area votes in no Post, is too, but only
/// for the set of every election: a set restricted to some Posts cannot
/// tell whether the voter is one of theirs.
fn access_security(facts: &EventFacts, set: &ElectionSet) -> BTreeMap<String, ScopePayload> {
    let source = DataSourceId::AccessSecurity;
    let regions_of: HashMap<Uuid, &BTreeSet<String>> = facts
        .posts
        .iter()
        .map(|post| (post.id, &post.regions))
        .collect();
    let full = facts
        .posts
        .iter()
        .all(|post| set.elections.contains(&post.id));
    let by_area = facts.settings.scope.region.area_annotation.is_some();
    let mut tallies: BTreeMap<String, Tally> = BTreeMap::new();
    let event_scope = canonical(None, None, None);
    tallies.entry(event_scope.clone()).or_default();
    for login in &facts.logins {
        let measures = login_measures(&login.event_type, login.registered);
        if measures.is_empty() {
            continue;
        }
        let counts: Counts = measures
            .iter()
            .map(|measure| (*measure, login.attempts))
            .collect();
        let area = login.area_id.filter(|_| login.registered);
        let elections = area.and_then(|area| facts.area_elections.get(&area));
        let posts: Vec<Uuid> = elections
            .into_iter()
            .flatten()
            .copied()
            .filter(|election| set.elections.contains(election))
            .collect();
        let placed = elections.is_some_and(|elections| !elections.is_empty());
        let at_event_only = !login.registered || !placed;
        if at_event_only {
            if login.registered && !full {
                // A voter this set may not see.
                continue;
            }
        } else if posts.is_empty() {
            // A voter of Posts this set does not see.
            continue;
        }
        let regions: BTreeSet<&str> = if at_event_only {
            BTreeSet::new()
        } else if by_area {
            area.and_then(|area| facts.area_regions.get(&area))
                .map(String::as_str)
                .into_iter()
                .collect()
        } else {
            posts
                .iter()
                .filter_map(|post| regions_of.get(post))
                .flat_map(|regions| regions.iter().map(String::as_str))
                .collect()
        };
        let mut scopes: Vec<(String, Option<&str>, Vec<Uuid>)> =
            vec![(event_scope.clone(), None, posts.clone())];
        for post in &posts {
            scopes.push((canonical(None, Some(*post), None), None, vec![*post]));
        }
        for region in &regions {
            scopes.push((
                canonical(Some(region), None, None),
                Some(*region),
                posts.clone(),
            ));
        }
        for (scope, region_scope, posts) in scopes {
            let tally = tallies.entry(scope).or_default();
            add(&mut tally.totals, &counts);
            for measure in measures {
                tally.event(facts.zone, *measure, login.bucket_start, login.attempts);
            }
            if at_event_only {
                continue;
            }
            for post in &posts {
                tally.group(BuiltinDimension::Post, &post.to_string(), &counts);
            }
            match region_scope {
                Some(region) => tally.group(BuiltinDimension::Region, region, &counts),
                None if regions.is_empty() => {
                    tally.group(BuiltinDimension::Region, UNKNOWN_KEY, &counts)
                }
                None => {
                    for region in &regions {
                        tally.group(BuiltinDimension::Region, region, &counts);
                    }
                }
            }
        }
    }
    let labels = post_labels(facts);
    tallies
        .into_iter()
        .map(|(scope, mut tally)| {
            tally.notices.insert(if scope == event_scope {
                Notice::UnregisteredAttemptsAtEventScopeOnly
            } else {
                Notice::UnregisteredAttemptsExcluded
            });
            let payload = tally.payload(source, &facts.settings, facts.zone, &labels);
            (scope, payload)
        })
        .collect()
}

/// The Keycloak event types of an account lockout by its brute-force
/// protection.
const LOCKOUT_EVENTS: [&str; 2] = [
    "USER_DISABLED_BY_TEMPORARY_LOCKOUT",
    "USER_DISABLED_BY_PERMANENT_LOCKOUT",
];

/// Whether a set's viewers see a sign-in attempt, as Access and security
/// counts it: one naming no account, one by a voter whose area votes in a
/// Post of the set, and one by a voter placed in no Post only when the set
/// has every election.
fn sees_attempt(facts: &EventFacts, set: &ElectionSet, full: bool, login: &LoginRow) -> bool {
    if !login.registered {
        return true;
    }
    match login
        .area_id
        .and_then(|area| facts.area_elections.get(&area))
        .filter(|elections| !elections.is_empty())
    {
        Some(elections) => elections
            .iter()
            .any(|election| set.elections.contains(election)),
        None => full,
    }
}

/// The detections in the attempts a set sees, each with the quarter hour
/// it happened in and how many it is: every account lockout is a brute
/// force detection, and a quarter hour whose failures for unknown usernames
/// or password reset requests reach the settings' threshold is one
/// credential stuffing or OTP abuse detection.
pub fn detections(
    facts: &EventFacts,
    set: &ElectionSet,
) -> Vec<(DetectionCategory, DateTime<Utc>, u64)> {
    let thresholds = facts.settings.detections();
    let full = facts
        .posts
        .iter()
        .all(|post| set.elections.contains(&post.id));
    let mut found = Vec::new();
    let mut unknown_failures: BTreeMap<DateTime<Utc>, u64> = BTreeMap::new();
    let mut reset_requests: BTreeMap<DateTime<Utc>, u64> = BTreeMap::new();
    for login in facts
        .logins
        .iter()
        .filter(|login| sees_attempt(facts, set, full, login))
    {
        let event_type = login.event_type.as_str();
        if LOCKOUT_EVENTS.contains(&event_type) {
            found.push((
                DetectionCategory::BruteForce,
                login.bucket_start,
                login.attempts,
            ));
        } else if event_type == "LOGIN_ERROR" && !login.registered {
            *unknown_failures.entry(login.bucket_start).or_default() += login.attempts;
        } else if event_type == "SEND_RESET_PASSWORD" {
            *reset_requests.entry(login.bucket_start).or_default() += login.attempts;
        }
    }
    for (category, quarters, threshold) in [
        (
            DetectionCategory::CredentialStuffing,
            unknown_failures,
            thresholds.credential_stuffing_failures,
        ),
        (
            DetectionCategory::OtpAbuse,
            reset_requests,
            thresholds.otp_abuse_requests,
        ),
    ] {
        found.extend(
            quarters
                .into_iter()
                .filter(|(_, count)| *count >= threshold)
                .map(|(quarter, _)| (category, quarter, 1)),
        );
    }
    found
}

/// Attack detections, for the whole event only: the source has no region,
/// Post or country. Every category has its row, zero included.
fn attack_detections(facts: &EventFacts, set: &ElectionSet) -> BTreeMap<String, ScopePayload> {
    let source = DataSourceId::AttackDetections;
    let mut tally = Tally::default();
    for category in DetectionCategory::iter() {
        tally.group(
            BuiltinDimension::Category,
            &category.to_string(),
            &zeros(source),
        );
    }
    for (category, quarter, count) in detections(facts, set) {
        let counts: Counts = [(Measure::Detections, count)].into();
        add(&mut tally.totals, &counts);
        tally.group(BuiltinDimension::Category, &category.to_string(), &counts);
        tally.event(facts.zone, Measure::Detections, quarter, count);
    }
    let payload = tally.payload(source, &facts.settings, facts.zone, &HashMap::new());
    [(canonical(None, None, None), payload)].into()
}

/// Helpdesk issues. An issue counts at the event, its Post, and its region,
/// or else the regions of its Post. One that concerns no Post, or a Post no
/// longer in the event, counts for the whole event only, and only for the
/// set of every election: a set restricted to some Posts cannot tell
/// whether it is one of theirs.
fn helpdesk(facts: &EventFacts, set: &ElectionSet) -> BTreeMap<String, ScopePayload> {
    let source = DataSourceId::Helpdesk;
    let regions_of: HashMap<Uuid, &BTreeSet<String>> = facts
        .posts
        .iter()
        .map(|post| (post.id, &post.regions))
        .collect();
    let full = facts
        .posts
        .iter()
        .all(|post| set.elections.contains(&post.id));
    let event_scope = canonical(None, None, None);
    let mut tallies: BTreeMap<String, Tally> = BTreeMap::new();
    tallies.entry(event_scope.clone()).or_default();
    for issue in &facts.issues {
        let post = issue.post_id.filter(|post| regions_of.contains_key(post));
        match post {
            Some(post) if !set.elections.contains(&post) => continue,
            None if !full => continue,
            _ => {}
        }
        let counts: Counts = [
            (Measure::Issues, 1),
            (Measure::PendingIssues, u64::from(issue.status.is_pending())),
        ]
        .into();
        let regions: BTreeSet<&str> = match (issue.region.as_deref(), post) {
            (Some(region), _) => [region].into(),
            (None, Some(post)) => regions_of
                .get(&post)
                .map(|regions| regions.iter().map(String::as_str).collect())
                .unwrap_or_default(),
            (None, None) => BTreeSet::new(),
        };
        let post_key = post.map_or_else(|| UNKNOWN_KEY.to_string(), |post| post.to_string());
        let mut scopes: Vec<(String, Option<&str>)> = vec![(event_scope.clone(), None)];
        if let Some(post) = post {
            scopes.push((canonical(None, Some(post), None), None));
        }
        for region in &regions {
            scopes.push((canonical(Some(region), None, None), Some(*region)));
        }
        for (scope, region_scope) in scopes {
            let tally = tallies.entry(scope).or_default();
            add(&mut tally.totals, &counts);
            tally.event(facts.zone, Measure::Issues, issue.reported_at, 1);
            tally.group(BuiltinDimension::Category, &issue.category, &counts);
            tally.group(BuiltinDimension::Post, &post_key, &counts);
            match region_scope {
                Some(region) => tally.group(BuiltinDimension::Region, region, &counts),
                None if regions.is_empty() => {
                    tally.group(BuiltinDimension::Region, UNKNOWN_KEY, &counts)
                }
                None => {
                    for region in &regions {
                        tally.group(BuiltinDimension::Region, region, &counts);
                    }
                }
            }
        }
    }
    let labels = post_labels(facts);
    tallies
        .into_iter()
        .map(|(scope, tally)| {
            let payload = tally.payload(source, &facts.settings, facts.zone, &labels);
            (scope, payload)
        })
        .collect()
}

/// The channels a Post can be voted in, as its status names them.
const VOTING_CHANNELS: [&str; 4] = [
    "voting_status",
    "kiosk_voting_status",
    "early_voting_status",
    "telephone_voting_status",
];

/// Where a Post stands over every channel it is voted in: open while any
/// channel is, else paused while any is, else closed once any was, else not
/// started.
pub fn voting_status(status: Option<&Value>) -> &'static str {
    let channels: Vec<&str> = VOTING_CHANNELS
        .iter()
        .filter_map(|channel| status?.get(channel)?.as_str())
        .collect();
    ["OPEN", "PAUSED", "CLOSED"]
        .into_iter()
        .find(|wanted| channels.contains(wanted))
        .unwrap_or("NOT_STARTED")
}

/// Where a Post stands in final testing and lockdown: tested once its final
/// testing window has closed, and locked down once tested while the event
/// is locked down. A window that is open, or was never scheduled, is not
/// tested yet.
pub fn final_testing_state(window: Option<LifecycleWindowState>, event: &LockedDown) -> PostState {
    match (window, event) {
        (Some(LifecycleWindowState::CLOSED), LockedDown::LOCKED_DOWN) => PostState::LockedDown,
        (Some(LifecycleWindowState::CLOSED), LockedDown::NOT_LOCKED_DOWN) => PostState::Tested,
        (Some(LifecycleWindowState::OPEN) | None, _) => PostState::NotTested,
    }
}

/// Where a Post stands in the poll, from its status and whether its
/// initialization report was generated.
pub fn poll_state(voting_status: Option<&str>, initialized: bool) -> PostState {
    match voting_status {
        Some("CLOSED") => PostState::Closed,
        Some("PAUSED") => PostState::Paused,
        Some("OPEN") => PostState::Opened,
        _ if initialized => PostState::Initialized,
        _ => PostState::NotInitialized,
    }
}

#[cfg(test)]
#[path = "producers_tests.rs"]
mod producers_tests;
