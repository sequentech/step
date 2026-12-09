// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The governed data sources.
//!
//! A data source is a set of facts with a fixed counting unit: *distinct voters
//! at the selected scope*, *Posts in scope*, *attempts, not people*. The unit
//! is what makes a figure mean the same thing on every dashboard, so it is code
//! and not configuration. Configuration picks a source, one of its templates
//! and that template's parameters; it never says how to count.
//!
//! A new data source is therefore a code change, reviewed like one.

use super::payload::Notice;
use serde::{Deserialize, Serialize};
use strum_macros::{Display, EnumIter, EnumString};

/// Every data source the platform knows, whether or not its producer exists.
///
/// A source whose producer is owned by another team is listed anyway, so a
/// preset can place its widget today and the widget says "Not connected"
/// until the producer lands — never zero.
///
/// The monitoring tables list these names in a CHECK constraint, so a new
/// source needs a migration deployed before the code that writes it.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
    Display,
    EnumString,
    EnumIter,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum DataSourceId {
    VoterTurnout,
    TestVoting,
    EnrollmentDecisions,
    VotingCredentials,
    PollStatus,
    FinalTestingLockdown,
    CountingTransmission,
    VotingEnrollmentActivity,
    AccessSecurity,
    AttackDetections,
    Helpdesk,
}

/// What one unit of a source's figures is.
///
/// The Admin Portal names this beside the data source ("Counts distinct
/// voters; counting rules are fixed by the data source"), so it is an enum the
/// portal can translate rather than a sentence.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Display, EnumIter,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[strum(serialize_all = "SCREAMING_SNAKE_CASE")]
pub enum CountingUnit {
    /// Each voter once at the selected scope, never summed across elections
    /// or groups.
    DistinctVoters,
    /// Each pre-enrolled voter once.
    DistinctPreEnrolledVoters,
    /// Each voter's latest enrollment decision.
    LatestDecisionPerVoter,
    /// Each approved voter once.
    ApprovedVoters,
    /// Each Post (election) in scope once.
    PostsInScope,
    /// Each voter's first valid vote or approval, in the bucket it happened.
    FirstEventPerVoter,
    /// Attempts, not people: two failed logins by one voter count twice.
    Attempts,
    Detections,
    ReportedIssues,
}

/// A number a source can report.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
    Display,
    EnumString,
    EnumIter,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum Measure {
    /// Voters in the census for the scope.
    Registered,
    PreEnrolled,
    CredentialsIssued,
    TestVoted,
    /// Voters with at least one valid vote. Revotes do not count again.
    Voted,
    /// Pre-enrolled voters with at least one valid vote: the voters both
    /// `pre_enrolled` and `voted` count, so a share of the pre-enrolled
    /// that counts it never passes 100%.
    VotedPreEnrolled,
    Applications,
    Pending,
    Approved,
    Disapproved,
    Posts,
    Initialized,
    Opened,
    Paused,
    Closed,
    Tested,
    LockedDown,
    Tallied,
    Transmitted,
    TransmissionFailed,
    Logins,
    /// Every failed attempt: those of a valid user and of an unknown
    /// username together.
    LoginFailures,
    /// Failed attempts whose username named an account.
    LoginFailuresValidUser,
    /// Failed attempts whose username named no account.
    LoginFailuresUnregistered,
    /// Completed password resets.
    PasswordResets,
    /// Forgot-password requests: a new password sent.
    PasswordResetRequests,
    Detections,
    Issues,
    PendingIssues,
}

impl Measure {
    /// Shown for the measure unless a query relabels it.
    pub fn default_label(self) -> &'static str {
        match self {
            Measure::Registered => "Registered",
            Measure::PreEnrolled => "Pre-enrolled",
            Measure::CredentialsIssued => "Credentials issued",
            Measure::TestVoted => "Test voted",
            Measure::Voted => "Voted",
            Measure::VotedPreEnrolled => "Pre-enrolled and voted",
            Measure::Applications => "Applications",
            Measure::Pending => "Pending",
            Measure::Approved => "Approved",
            Measure::Disapproved => "Disapproved",
            Measure::Posts => "Posts",
            Measure::Initialized => "Initialized",
            Measure::Opened => "Opened",
            Measure::Paused => "Paused",
            Measure::Closed => "Closed",
            Measure::Tested => "Tested",
            Measure::LockedDown => "Locked down",
            Measure::Tallied => "Tallied",
            Measure::Transmitted => "Transmitted",
            Measure::TransmissionFailed => "Transmission failed",
            Measure::Logins => "Logins",
            Measure::LoginFailures => "Login failures",
            Measure::LoginFailuresValidUser => "Failed, valid user",
            Measure::LoginFailuresUnregistered => "Failed, unregistered user",
            Measure::PasswordResets => "Password resets",
            Measure::PasswordResetRequests => "Password reset requests",
            Measure::Detections => "Detections",
            Measure::Issues => "Issues",
            Measure::PendingIssues => "Pending issues",
        }
    }
}

/// The shapes of result a source can return. Each fixes its output columns,
/// which is what lets a chart refer to them by name.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    Display,
    EnumString,
    EnumIter,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum QueryTemplate {
    /// One row of totals for the scope.
    Summary,
    /// One row per value of a dimension.
    ByGroup,
    /// One row per Post in scope, with its state.
    ByPost,
    /// One row per time bucket.
    Timeseries,
    /// One row per listed measure, for a pie of outcomes or a funnel.
    ByMeasure,
}

/// How wide a time bucket is. Buckets are `[start, end)` in the event's time
/// zone, so they sum to the totals.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    Display,
    EnumString,
    EnumIter,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum TimeGrain {
    Hour,
    Day,
}

/// A dimension every deployment has, because it comes from the platform's own
/// entities rather than from a voter attribute.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    Display,
    EnumString,
    EnumIter,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum BuiltinDimension {
    Region,
    Post,
    Country,
    /// Why an application was disapproved.
    Reason,
    /// Where a Post stands, for a source that counts Posts. Worked out from
    /// the Posts in scope, each in one state.
    State,
    /// The kind of a helpdesk issue or of a detected attack, as the system
    /// reporting it classifies it.
    Category,
}

/// Whether a source's rows carry the voter dimensions a deployment configures
/// (sex, age band, status abroad — whatever its settings declare).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum VoterDimensions {
    Configured,
    NotApplicable,
}

/// Where a source's facts come from, and whether that producer exists yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Producer {
    Available,
    /// Counted by a stand-in rule until the producer it names exists. Every
    /// payload carries the rule's notice, so a viewer knows how it counts.
    Interim(InterimRule),
    Pending(PendingProducer),
}

impl Producer {
    /// Whether the source is counted at all: by its producer or a stand-in.
    pub const fn counts(self) -> bool {
        !matches!(self, Producer::Pending(_))
    }
}

/// A stand-in for a producer another part of the platform owns. Its owner
/// replaces it by writing the same facts from their own record and making
/// the source [`Producer::Available`]; nothing that reads the facts changes.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Display, EnumIter,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[strum(serialize_all = "SCREAMING_SNAKE_CASE")]
pub enum InterimRule {
    /// A voter's credentials count as issued when their password is set
    /// (D1's proposed answer), read from Keycloak into
    /// `monitoring_voter.credentials_at`. DEV-ENROLLMENT's credential-issued
    /// event replaces it by writing that column from the event instead.
    CredentialsAtPasswordSet,
    /// Attack detections are counted from the sign-in counters Access and
    /// security reads, by [`DetectionCategory`]: each account lockout
    /// Keycloak records is a brute force detection, and each quarter hour
    /// in which failures for unknown usernames, or password reset requests,
    /// reach the settings' threshold is a credential stuffing or an OTP
    /// abuse detection. A detection feed replaces it.
    DetectionsBySignInRules,
    /// Helpdesk issues are the ones recorded in Step's own issue log,
    /// `monitoring_helpdesk_issue`. A helpdesk system replaces it by pushing
    /// its tickets into that table, keyed by their own reference.
    IssuesRecordedInStep,
}

impl InterimRule {
    /// The producer this rule stands in for.
    pub const fn stands_in_for(self) -> PendingProducer {
        match self {
            InterimRule::CredentialsAtPasswordSet => {
                PendingProducer::CredentialIssuedEvent
            }
            InterimRule::DetectionsBySignInRules => {
                PendingProducer::AttackDetectionFeed
            }
            InterimRule::IssuesRecordedInStep => {
                PendingProducer::HelpdeskIntegration
            }
        }
    }

    /// What every payload counted by this rule says about it.
    pub const fn notice(self) -> Notice {
        match self {
            InterimRule::CredentialsAtPasswordSet => {
                Notice::CredentialsIssuedWhenPasswordSet
            }
            InterimRule::DetectionsBySignInRules => {
                Notice::DetectionsBySignInRules
            }
            InterimRule::IssuesRecordedInStep => Notice::IssuesRecordedInStep,
        }
    }
}

/// What an attack detection was, as the `category` dimension of the attack
/// detections source names it.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    Display,
    EnumString,
    EnumIter,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum DetectionCategory {
    BruteForce,
    CredentialStuffing,
    OtpAbuse,
}

impl DetectionCategory {
    /// How a chart labels the category.
    pub fn label(self) -> &'static str {
        match self {
            DetectionCategory::BruteForce => "Brute force",
            DetectionCategory::CredentialStuffing => "Credential stuffing",
            DetectionCategory::OtpAbuse => "OTP abuse",
        }
    }
}

/// Where a helpdesk issue stands. Every issue not resolved is pending.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    Display,
    EnumString,
    EnumIter,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[strum(serialize_all = "SCREAMING_SNAKE_CASE")]
pub enum HelpdeskIssueStatus {
    Open,
    InProgress,
    Resolved,
}

impl HelpdeskIssueStatus {
    pub fn is_pending(self) -> bool {
        self != HelpdeskIssueStatus::Resolved
    }
}

/// A producer another part of the platform has still to deliver. The widget
/// names it in its "Not connected" state.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Display, EnumIter,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[strum(serialize_all = "SCREAMING_SNAKE_CASE")]
pub enum PendingProducer {
    /// Issuing credentials does not yet record an event.
    CredentialIssuedEvent,
    /// No attack detection feed is connected.
    AttackDetectionFeed,
    /// No helpdesk system is connected.
    HelpdeskIntegration,
}

/// Where a Post stands in a Post-counting source.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
    Display,
    EnumString,
    EnumIter,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum PostState {
    NotInitialized,
    Initialized,
    Opened,
    Paused,
    Closed,
    NotTested,
    /// Final testing passed; not yet locked down.
    Tested,
    LockedDown,
    NotTallied,
    Tallied,
    Transmitted,
    TransmissionFailed,
}

impl PostState {
    /// Whether a Post in this state counts towards `measure`: the one place
    /// a milestone is defined. A milestone stays reached as the Post moves
    /// on — a closed Post was opened — while a pause or a failed
    /// transmission counts only while it lasts.
    pub fn has_reached(self, measure: Measure) -> bool {
        use PostState::*;
        match measure {
            Measure::Posts => true,
            Measure::Initialized => {
                matches!(self, Initialized | Opened | Paused | Closed)
            }
            Measure::Opened => matches!(self, Opened | Paused | Closed),
            Measure::Paused => self == Paused,
            Measure::Closed => self == Closed,
            Measure::Tested => matches!(self, Tested | LockedDown),
            Measure::LockedDown => self == LockedDown,
            Measure::Tallied => {
                matches!(self, Tallied | Transmitted | TransmissionFailed)
            }
            Measure::Transmitted => self == Transmitted,
            Measure::TransmissionFailed => self == TransmissionFailed,
            _ => false,
        }
    }

    /// Shown unless a query relabels it.
    pub fn default_label(self) -> &'static str {
        match self {
            PostState::NotInitialized => "Not initialized",
            PostState::Initialized => "Initialized",
            PostState::Opened => "Opened",
            PostState::Paused => "Paused",
            PostState::Closed => "Closed",
            PostState::NotTested => "Not tested",
            PostState::Tested => "Tested",
            PostState::LockedDown => "Locked down",
            PostState::NotTallied => "Not tallied",
            PostState::Tallied => "Tallied",
            PostState::Transmitted => "Transmitted",
            PostState::TransmissionFailed => "Transmission failed",
        }
    }
}

/// Everything configuration may ask of a source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct SourceSpec {
    pub id: DataSourceId,
    pub counting_unit: CountingUnit,
    pub measures: &'static [Measure],
    /// The measures counted per hour, as the timeseries template shows
    /// them. The others are totals the producer never splits into hours,
    /// such as the voters registered; empty without a timeseries template.
    pub series_measures: &'static [Measure],
    pub templates: &'static [QueryTemplate],
    pub builtin_dimensions: &'static [BuiltinDimension],
    pub voter_dimensions: VoterDimensions,
    /// The states a Post can be in, for a source that counts Posts.
    pub states: &'static [PostState],
    pub producer: Producer,
}

use BuiltinDimension as D;
use Measure as M;
use QueryTemplate as T;

const VOTER_TEMPLATES: &[QueryTemplate] =
    &[T::Summary, T::ByGroup, T::Timeseries, T::ByMeasure];
const POST_TEMPLATES: &[QueryTemplate] =
    &[T::Summary, T::ByGroup, T::ByPost, T::ByMeasure];
const SCOPE: &[BuiltinDimension] = &[D::Region, D::Post, D::Country];
const POST_SCOPE: &[BuiltinDimension] = &[D::Region, D::Post];
const ISSUES: &[BuiltinDimension] = &[D::Region, D::Post, D::Category];
const POSTS_BY_STATE: &[BuiltinDimension] = &[D::Region, D::Post, D::State];

impl DataSourceId {
    /// The source's contract. The only place a counting rule is stated.
    pub const fn spec(self) -> SourceSpec {
        use DataSourceId::*;
        let states: &'static [PostState] = match self {
            PollStatus => &[
                PostState::NotInitialized,
                PostState::Initialized,
                PostState::Opened,
                PostState::Paused,
                PostState::Closed,
            ],
            FinalTestingLockdown => &[
                PostState::NotTested,
                PostState::Tested,
                PostState::LockedDown,
            ],
            CountingTransmission => &[
                PostState::NotTallied,
                PostState::Tallied,
                PostState::Transmitted,
                PostState::TransmissionFailed,
            ],
            _ => &[],
        };
        let series_measures: &'static [Measure] = match self {
            VoterTurnout => &[M::Voted],
            TestVoting => &[M::TestVoted],
            EnrollmentDecisions => &[M::Approved, M::Disapproved],
            VotingCredentials => &[M::CredentialsIssued],
            VotingEnrollmentActivity => &[M::Approved, M::Voted],
            AccessSecurity => &[
                M::Logins,
                M::LoginFailures,
                M::LoginFailuresValidUser,
                M::LoginFailuresUnregistered,
                M::PasswordResets,
                M::PasswordResetRequests,
            ],
            AttackDetections => &[M::Detections],
            Helpdesk => &[M::Issues],
            PollStatus | FinalTestingLockdown | CountingTransmission => &[],
        };
        let (counting_unit, measures, templates, builtin, voter, producer): (
            CountingUnit,
            &'static [Measure],
            &'static [QueryTemplate],
            &'static [BuiltinDimension],
            VoterDimensions,
            Producer,
        ) = match self {
            VoterTurnout => (
                CountingUnit::DistinctVoters,
                &[M::Registered, M::PreEnrolled, M::Voted, M::VotedPreEnrolled],
                VOTER_TEMPLATES,
                SCOPE,
                VoterDimensions::Configured,
                Producer::Available,
            ),
            TestVoting => (
                CountingUnit::DistinctPreEnrolledVoters,
                &[M::PreEnrolled, M::TestVoted],
                VOTER_TEMPLATES,
                SCOPE,
                VoterDimensions::Configured,
                Producer::Available,
            ),
            EnrollmentDecisions => (
                CountingUnit::LatestDecisionPerVoter,
                &[M::Applications, M::Pending, M::Approved, M::Disapproved],
                VOTER_TEMPLATES,
                &[D::Region, D::Post, D::Country, D::Reason],
                VoterDimensions::NotApplicable,
                Producer::Available,
            ),
            VotingCredentials => (
                CountingUnit::ApprovedVoters,
                &[M::Approved, M::CredentialsIssued],
                VOTER_TEMPLATES,
                SCOPE,
                VoterDimensions::Configured,
                Producer::Interim(InterimRule::CredentialsAtPasswordSet),
            ),
            PollStatus => (
                CountingUnit::PostsInScope,
                &[M::Posts, M::Initialized, M::Opened, M::Paused, M::Closed],
                POST_TEMPLATES,
                POSTS_BY_STATE,
                VoterDimensions::NotApplicable,
                Producer::Available,
            ),
            FinalTestingLockdown => (
                CountingUnit::PostsInScope,
                &[M::Posts, M::Tested, M::LockedDown],
                POST_TEMPLATES,
                POSTS_BY_STATE,
                VoterDimensions::NotApplicable,
                Producer::Available,
            ),
            CountingTransmission => (
                CountingUnit::PostsInScope,
                &[M::Posts, M::Tallied, M::Transmitted, M::TransmissionFailed],
                POST_TEMPLATES,
                POSTS_BY_STATE,
                VoterDimensions::NotApplicable,
                Producer::Available,
            ),
            VotingEnrollmentActivity => (
                CountingUnit::FirstEventPerVoter,
                &[M::Approved, M::Voted],
                &[T::Summary, T::Timeseries, T::ByMeasure],
                SCOPE,
                VoterDimensions::NotApplicable,
                Producer::Available,
            ),
            AccessSecurity => (
                CountingUnit::Attempts,
                &[
                    M::Logins,
                    M::LoginFailures,
                    M::LoginFailuresValidUser,
                    M::LoginFailuresUnregistered,
                    M::PasswordResets,
                    M::PasswordResetRequests,
                ],
                &[T::Summary, T::ByGroup, T::Timeseries, T::ByMeasure],
                POST_SCOPE,
                VoterDimensions::NotApplicable,
                Producer::Available,
            ),
            AttackDetections => (
                CountingUnit::Detections,
                &[M::Detections],
                &[T::Summary, T::ByGroup, T::Timeseries, T::ByMeasure],
                &[D::Category],
                VoterDimensions::NotApplicable,
                Producer::Interim(InterimRule::DetectionsBySignInRules),
            ),
            Helpdesk => (
                CountingUnit::ReportedIssues,
                &[M::Issues, M::PendingIssues],
                &[T::Summary, T::ByGroup, T::Timeseries, T::ByMeasure],
                ISSUES,
                VoterDimensions::NotApplicable,
                Producer::Interim(InterimRule::IssuesRecordedInStep),
            ),
        };
        SourceSpec {
            id: self,
            counting_unit,
            measures,
            series_measures,
            templates,
            builtin_dimensions: builtin,
            voter_dimensions: voter,
            states,
            producer,
        }
    }
}

impl SourceSpec {
    pub fn has_measure(&self, measure: Measure) -> bool {
        self.measures.contains(&measure)
    }

    /// Whether the timeseries template can show `measure`.
    pub fn counts_per_hour(&self, measure: Measure) -> bool {
        self.series_measures.contains(&measure)
    }

    pub fn has_template(&self, template: QueryTemplate) -> bool {
        self.templates.contains(&template)
    }

    /// Whether `group_by: <name>` is a dimension of this source. Voter
    /// dimensions are only known once the deployment's settings are, so a
    /// name that is not built in is accepted here when the source carries
    /// voter dimensions, and checked against the settings by
    /// [`crate::monitoring::policy::validate_set`].
    pub fn may_group_by(&self, name: &str) -> bool {
        match name.parse::<BuiltinDimension>() {
            Ok(builtin) => self.builtin_dimensions.contains(&builtin),
            Err(_) => self.voter_dimensions == VoterDimensions::Configured,
        }
    }
}

#[cfg(test)]
#[path = "sources_tests.rs"]
mod sources_tests;
