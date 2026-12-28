// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What a producer stores for one data source at one scope.
//!
//! The snapshot job writes one payload per source, scope and set of visible
//! elections; Harvest only ever reads them, so the number of viewers never
//! changes how often a source is scanned. Every count in a payload was
//! counted at its own scope — a region's voters are counted over the region,
//! never added up from its Posts — which is what keeps distinct voters
//! distinct.
//!
//! Payloads are content-addressed, so they must serialize the same way every
//! time: maps are ordered, and nothing here carries a clock.
//!
//! During a rolling deploy a newer snapshot job can write a measure, a Post
//! state or a notice an older Harvest cannot name. Readers drop those rather
//! than refuse the payload, so the figures they do know keep showing.

use super::sources::{Measure, PostState};
use serde::de::{DeserializeOwned, Deserializer};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use strum_macros::{Display, EnumIter, EnumString};

/// Counts by measure. A measure the payload leaves out was not counted,
/// which is not the same as zero; compute refuses to read one.
pub type Counts = BTreeMap<Measure, u64>;

/// The key a missing dimension value is stored and returned under.
pub const UNKNOWN_KEY: &str = "__unknown__";

/// How a missing dimension value is shown when the settings name no label.
pub const UNKNOWN_LABEL: &str = "Unknown";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopePayload {
    /// The scope's totals.
    #[serde(deserialize_with = "known_counts")]
    pub totals: Counts,

    /// Rows of a dimension that a voter can have more than one value of
    /// within the scope (region, Post), or that the source counts in groups
    /// of its own (disapproval reason). Keyed by dimension; each row counted
    /// on its own, so the rows need not add up to the totals.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub groups: BTreeMap<String, Vec<GroupRow>>,

    /// The scope's voters partitioned by every configured voter dimension.
    /// Each voter has exactly one value of each (Unknown included), so cells
    /// add up to exact distinct counts for any grouping or filter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cube: Option<Cube>,

    /// One row per Post in scope.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub posts: Vec<PostRow>,

    /// Hourly buckets in the event's time zone, oldest first, with no gaps
    /// between the first and the last. Days are the sum of their hours.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub series: Vec<Bucket>,

    /// Present for the private voting activity source, even if that scope has
    /// no buckets. It is the zone of the counted revision, not the viewer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub private_voting_time_zone: Option<String>,

    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "known_notices"
    )]
    pub notices: Vec<Notice>,
}

/// One value of a dimension and its counts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupRow {
    /// The stored value; [`UNKNOWN_KEY`] when the fact is missing.
    pub key: String,
    /// How to show it, when that differs from the key: a Post's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(deserialize_with = "known_counts")]
    pub counts: Counts,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cube {
    /// The configured voter dimensions, in the order of each cell's values.
    pub dimensions: Vec<String>,
    pub cells: Vec<CubeCell>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CubeCell {
    /// One value per dimension; [`UNKNOWN_KEY`] when the voter has none.
    pub values: Vec<String>,
    #[serde(deserialize_with = "known_counts")]
    pub counts: Counts,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostRow {
    /// The election's id.
    pub post_id: String,
    pub post: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    /// Where the Post stands, for sources that count Posts.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "known_state"
    )]
    pub state: Option<PostState>,
    /// For a Post-counting source each measure is 1 or 0; for a voter source
    /// the Post's own distinct counts.
    #[serde(deserialize_with = "known_counts")]
    pub counts: Counts,
}

/// One hour, `[start, start + 1 h)` in the event's time zone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bucket {
    /// Local wall-clock start, `YYYY-MM-DDTHH:MM:SS`, without an offset so a
    /// chart shows it as the event's local time.
    pub start: String,
    /// The local day the hour belongs to, `YYYY-MM-DD`.
    pub day: String,
    /// The zone's offset from UTC during this hour, `+HH:MM` or `-HH:MM`.
    /// When clocks go back an hour is lived twice; the offset tells the two
    /// apart.
    pub utc_offset: String,
    #[serde(deserialize_with = "known_counts")]
    pub counts: Counts,
}

/// Something a viewer must be told to read a figure correctly.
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
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[strum(serialize_all = "SCREAMING_SNAKE_CASE")]
pub enum Notice {
    /// Attempts by unknown usernames belong to no Post, so they are counted
    /// for the whole event only.
    UnregisteredAttemptsAtEventScopeOnly,
    /// This scope's figures exclude them.
    UnregisteredAttemptsExcluded,
    /// Credentials count as issued when the voter's password is set, until
    /// the platform records their issue.
    CredentialsIssuedWhenPasswordSet,
    /// Detections are counted from sign-in events by Step's own rules until
    /// an attack detection feed is connected.
    DetectionsBySignInRules,
    /// The registry Country filter would require linking private ballots to voter attributes.
    VotingActivityUnavailableForCountry,
    /// The configured Region filter would require linking private ballots to voter attributes.
    VotingActivityUnavailableForRegion,
    /// Issues are the ones recorded in Step until a helpdesk system is
    /// connected.
    IssuesRecordedInStep,
}

impl Notice {
    pub fn private_vote_timing_unavailable(&self) -> bool {
        matches!(
            self,
            Self::VotingActivityUnavailableForCountry
                | Self::VotingActivityUnavailableForRegion
        )
    }
}

impl Cube {
    /// Whether every cell has one value per dimension. A payload is read
    /// from storage, so its shape is checked rather than trusted.
    pub fn is_well_formed(&self) -> bool {
        self.cells
            .iter()
            .all(|cell| cell.values.len() == self.dimensions.len())
    }
}

/// Reads `T`, or `None` for a name this build does not know.
fn known<T: DeserializeOwned>(name: &str) -> Option<T> {
    serde_json::from_value(serde_json::Value::String(name.to_string())).ok()
}

fn known_counts<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Counts, D::Error> {
    let raw = BTreeMap::<String, u64>::deserialize(deserializer)?;
    Ok(raw
        .into_iter()
        .filter_map(|(name, count)| Some((known(&name)?, count)))
        .collect())
}

fn known_notices<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<Notice>, D::Error> {
    let raw = Vec::<String>::deserialize(deserializer)?;
    Ok(raw.iter().filter_map(|name| known(name)).collect())
}

fn known_state<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<PostState>, D::Error> {
    let raw = Option::<String>::deserialize(deserializer)?;
    Ok(raw.as_deref().and_then(known))
}

#[cfg(test)]
#[path = "payload_tests.rs"]
mod payload_tests;
