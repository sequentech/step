// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The ballot styles of one election, as `election-config.json` lists them,
//! holding what the styles share once.
//!
//! A published ballot style is a full copy, per area, of data that is the
//! same in every area of an election: the election event and election
//! presentation, annotations, dates and public key, and every contest the
//! area votes on with all its candidates. An election with tens of
//! thousands of areas repeats it tens of thousands of times. Here each
//! distinct set of election-level fields and each distinct contest is kept
//! once, and every ballot style keeps only its own fields and the positions
//! of its parts.
//!
//! Sharing is found by comparing values, never assumed: two styles share
//! election-level fields or a contest only when they are equal, so a style
//! whose fields differ from the others' keeps a copy of its own and comes
//! back exactly as it was.
//!
//! # File format
//!
//! The `ballot_styles` field of `election-config.json` is either
//!
//! - a JSON array of ballot styles (format 1, written before this type
//!   existed), or
//! - an object (format 2):
//!
//!   ```json
//!   {
//!     "version": 2,
//!     "shared": [ { "tenant_id": "…", "election_id": "…", "public_key": {…}, … } ],
//!     "contests": [ { "id": "…", "candidates": [ … ], … } ],
//!     "styles": [
//!       { "id": "…", "area_id": "…", "area_presentation": null,
//!         "area_annotations": null, "shared": 0, "contests": [0, 3] }
//!     ]
//!   }
//!   ```
//!
//!   where `shared` and `contests` in a style are positions in the lists of
//!   the same name. The ballot style of an area is its own fields plus the
//!   `shared` entry's fields and the listed contests, in that order.
//!
//! Both are read. Only format 2 is written.
//!
//! The entries of `shared` and `contests` are written with the keys of
//! every JSON object in them sorted. Some of their fields are hash maps
//! (translations, annotations), whose order changes from one map to the
//! next, and the file has to be the same, byte for byte, every time it is
//! written from the same styles.

use sequent_core::ballot::{
    AreaAnnotations, AreaPresentation, BallotBoxKey, BallotStyle, Contest,
    ElectionEventPresentation, ElectionPresentation, MultiContestEncodingMode, PublicKeyConfig,
    StringifiedPeriodDates,
};
use sequent_core::voter_credential::VoterCredentialIssuer;
use serde::de::{self, MapAccess, SeqAccess, Visitor};
use serde::ser;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::HashMap;
use std::fmt;

/// The version written in the `version` field of the shared format. A list
/// of ballot styles, the format before it, has no version field.
pub const SHARED_BALLOT_STYLES_VERSION: u32 = 2;

/// How many earlier distinct values a new one is compared with before it is
/// kept as a distinct copy without further comparison. Equal values are
/// normally found at the first comparison; the bound keeps an election whose
/// styles all differ from taking time quadratic in its areas. A value kept
/// twice still reads back exactly.
const MAX_COMPARED: usize = 16;

/// The fields of a ballot style that publication fills from the election
/// event and the election, the same in each of its areas.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct BallotStyleShared {
    pub tenant_id: String,
    pub election_event_id: String,
    pub election_id: String,
    pub num_allowed_revotes: Option<i64>,
    pub description: Option<String>,
    pub public_key: Option<PublicKeyConfig>,
    pub election_event_presentation: Option<ElectionEventPresentation>,
    pub election_presentation: Option<ElectionPresentation>,
    pub election_dates: Option<StringifiedPeriodDates>,
    pub election_event_annotations: Option<HashMap<String, String>>,
    pub election_annotations: Option<HashMap<String, String>>,
    pub multi_contest_encoding_mode: Option<MultiContestEncodingMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ballot_box_key: Option<BallotBoxKey>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voter_credential_issuer: Option<VoterCredentialIssuer>,
}

impl BallotStyleShared {
    fn matches(&self, style: &BallotStyle) -> bool {
        self.tenant_id == style.tenant_id
            && self.election_event_id == style.election_event_id
            && self.election_id == style.election_id
            && self.num_allowed_revotes == style.num_allowed_revotes
            && self.description == style.description
            && self.public_key == style.public_key
            && self.election_event_presentation == style.election_event_presentation
            && self.election_presentation == style.election_presentation
            && self.election_dates == style.election_dates
            && self.election_event_annotations == style.election_event_annotations
            && self.election_annotations == style.election_annotations
            && self.multi_contest_encoding_mode == style.multi_contest_encoding_mode
            && self.ballot_box_key == style.ballot_box_key
            && self.voter_credential_issuer == style.voter_credential_issuer
    }

    /// The election-level fields of `style`.
    pub fn of(style: &BallotStyle) -> Self {
        Self {
            tenant_id: style.tenant_id.clone(),
            election_event_id: style.election_event_id.clone(),
            election_id: style.election_id.clone(),
            num_allowed_revotes: style.num_allowed_revotes,
            description: style.description.clone(),
            public_key: style.public_key.clone(),
            election_event_presentation: style.election_event_presentation.clone(),
            election_presentation: style.election_presentation.clone(),
            election_dates: style.election_dates.clone(),
            election_event_annotations: style.election_event_annotations.clone(),
            election_annotations: style.election_annotations.clone(),
            multi_contest_encoding_mode: style.multi_contest_encoding_mode,
            ballot_box_key: style.ballot_box_key.clone(),
            voter_credential_issuer: style.voter_credential_issuer.clone(),
        }
    }
}

/// The fields of a ballot style that are its own, and the positions of the
/// parts it shares.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
struct OwnFields {
    id: String,
    area_id: String,
    area_presentation: Option<AreaPresentation>,
    area_annotations: Option<AreaAnnotations>,
    shared: u32,
    contests: Vec<u32>,
}

/// The ballot styles of one election, each distinct shared part kept once.
/// See the module documentation.
#[derive(Clone, Default)]
pub struct SharedBallotStyles {
    shared: Vec<BallotStyleShared>,
    contests: Vec<Contest>,
    styles: Vec<OwnFields>,
    /// Positions in `contests` of the distinct contests with each id.
    contests_by_id: HashMap<String, Vec<u32>>,
}

impl fmt::Debug for SharedBallotStyles {
    // The contents can be gigabytes; a log line gets the counts.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SharedBallotStyles")
            .field("styles", &self.styles.len())
            .field("shared", &self.shared.len())
            .field("contests", &self.contests.len())
            .finish()
    }
}

fn position(index: usize) -> u32 {
    u32::try_from(index).expect("fewer than 2^32 ballot style parts")
}

impl SharedBallotStyles {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.styles.len()
    }

    pub fn is_empty(&self) -> bool {
        self.styles.is_empty()
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// How many distinct sets of election-level fields are kept.
    pub fn shared_count(&self) -> usize {
        self.shared.len()
    }

    /// How many distinct contests are kept.
    pub fn contest_count(&self) -> usize {
        self.contests.len()
    }

    /// The ballot styles in the order they were added.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = BallotStyleRef<'_>> + '_ {
        self.styles
            .iter()
            .map(move |own| BallotStyleRef { styles: self, own })
    }

    /// Every ballot style as an owned copy, in order. For tests and small
    /// elections: with many areas the copies are what this type avoids.
    pub fn to_ballot_styles(&self) -> Vec<BallotStyle> {
        self.iter().map(|style| style.to_ballot_style()).collect()
    }

    fn find_shared(&self, style: &BallotStyle) -> Option<u32> {
        self.shared
            .iter()
            .enumerate()
            .rev()
            .take(MAX_COMPARED)
            .find(|(_, shared)| shared.matches(style))
            .map(|(index, _)| position(index))
    }

    fn find_contest(&self, contest: &Contest) -> Option<u32> {
        self.contests_by_id.get(&contest.id).and_then(|positions| {
            positions
                .iter()
                .rev()
                .take(MAX_COMPARED)
                .copied()
                .find(|index| self.contests[*index as usize] == *contest)
        })
    }

    fn add_contest(&mut self, contest: Contest) -> u32 {
        let index = position(self.contests.len());
        self.contests_by_id
            .entry(contest.id.clone())
            .or_default()
            .push(index);
        self.contests.push(contest);
        index
    }

    /// Adds a ballot style, keeping each of its shared parts only if no
    /// equal one is kept already.
    pub fn push(&mut self, style: BallotStyle) {
        let shared = match self.find_shared(&style) {
            Some(index) => index,
            None => {
                self.shared.push(BallotStyleShared::of(&style));
                position(self.shared.len() - 1)
            }
        };
        // Exhaustive, so that a field added to `BallotStyle` fails to compile
        // here rather than being dropped from the config.
        let BallotStyle {
            id,
            tenant_id: _,
            election_event_id: _,
            election_id: _,
            num_allowed_revotes: _,
            description: _,
            public_key: _,
            area_id,
            area_presentation,
            contests,
            election_event_presentation: _,
            election_presentation: _,
            election_dates: _,
            election_event_annotations: _,
            election_annotations: _,
            area_annotations,
            multi_contest_encoding_mode: _,
            ballot_box_key: _,
            voter_credential_issuer: _,
        } = style;
        let contests = contests
            .into_iter()
            .map(|contest| match self.find_contest(&contest) {
                Some(index) => index,
                None => self.add_contest(contest),
            })
            .collect();
        self.styles.push(OwnFields {
            id,
            area_id,
            area_presentation,
            area_annotations,
            shared,
            contests,
        });
    }

    /// Adds a borrowed ballot style, copying only the parts not kept yet.
    pub fn push_ref(&mut self, style: &BallotStyle) {
        let shared = match self.find_shared(style) {
            Some(index) => index,
            None => {
                self.shared.push(BallotStyleShared::of(style));
                position(self.shared.len() - 1)
            }
        };
        let contests = style
            .contests
            .iter()
            .map(|contest| match self.find_contest(contest) {
                Some(index) => index,
                None => self.add_contest(contest.clone()),
            })
            .collect();
        self.styles.push(OwnFields {
            id: style.id.clone(),
            area_id: style.area_id.clone(),
            area_presentation: style.area_presentation.clone(),
            area_annotations: style.area_annotations.clone(),
            shared,
            contests,
        });
    }

    /// Adds a ballot style given as its own fields, its election-level
    /// fields and its contests, for a caller that keeps a style in parts.
    /// The result is the one [`Self::push_ref`] gives for the whole style.
    pub fn push_parts<'c>(
        &mut self,
        id: &str,
        area_id: &str,
        area_presentation: Option<&AreaPresentation>,
        area_annotations: Option<&AreaAnnotations>,
        shared: &BallotStyleShared,
        contests: impl IntoIterator<Item = &'c Contest>,
    ) {
        let shared = match self
            .shared
            .iter()
            .enumerate()
            .rev()
            .take(MAX_COMPARED)
            .find(|(_, kept)| *kept == shared)
        {
            Some((index, _)) => position(index),
            None => {
                self.shared.push(shared.clone());
                position(self.shared.len() - 1)
            }
        };
        let contests = contests
            .into_iter()
            .map(|contest| match self.find_contest(contest) {
                Some(index) => index,
                None => self.add_contest(contest.clone()),
            })
            .collect();
        self.styles.push(OwnFields {
            id: id.to_string(),
            area_id: area_id.to_string(),
            area_presentation: area_presentation.cloned(),
            area_annotations: area_annotations.cloned(),
            shared,
            contests,
        });
    }

    fn from_file(file: SharedBallotStylesFile) -> Result<Self, String> {
        if file.version != SHARED_BALLOT_STYLES_VERSION {
            return Err(format!(
                "unsupported ballot styles version {}, expected {}",
                file.version, SHARED_BALLOT_STYLES_VERSION
            ));
        }
        for style in &file.styles {
            if style.shared as usize >= file.shared.len() {
                return Err(format!(
                    "ballot style {} names shared fields {} of {}",
                    style.id,
                    style.shared,
                    file.shared.len()
                ));
            }
            if let Some(contest) = style
                .contests
                .iter()
                .find(|contest| **contest as usize >= file.contests.len())
            {
                return Err(format!(
                    "ballot style {} names contest {} of {}",
                    style.id,
                    contest,
                    file.contests.len()
                ));
            }
        }
        let mut contests_by_id: HashMap<String, Vec<u32>> = HashMap::new();
        for (index, contest) in file.contests.iter().enumerate() {
            contests_by_id
                .entry(contest.id.clone())
                .or_default()
                .push(position(index));
        }
        Ok(Self {
            shared: file.shared,
            contests: file.contests,
            styles: file.styles,
            contests_by_id,
        })
    }
}

impl From<Vec<BallotStyle>> for SharedBallotStyles {
    fn from(styles: Vec<BallotStyle>) -> Self {
        styles.into_iter().collect()
    }
}

impl FromIterator<BallotStyle> for SharedBallotStyles {
    fn from_iter<I: IntoIterator<Item = BallotStyle>>(styles: I) -> Self {
        let mut shared = Self::new();
        for style in styles {
            shared.push(style);
        }
        shared
    }
}

impl<'a> FromIterator<&'a BallotStyle> for SharedBallotStyles {
    fn from_iter<I: IntoIterator<Item = &'a BallotStyle>>(styles: I) -> Self {
        let mut shared = Self::new();
        for style in styles {
            shared.push_ref(style);
        }
        shared
    }
}

/// One ballot style of a [`SharedBallotStyles`], read in place.
#[derive(Clone, Copy)]
pub struct BallotStyleRef<'a> {
    styles: &'a SharedBallotStyles,
    own: &'a OwnFields,
}

impl<'a> BallotStyleRef<'a> {
    pub fn id(&self) -> &'a str {
        &self.own.id
    }

    pub fn area_id(&self) -> &'a str {
        &self.own.area_id
    }

    pub fn area_presentation(&self) -> Option<&'a AreaPresentation> {
        self.own.area_presentation.as_ref()
    }

    pub fn area_annotations(&self) -> Option<&'a AreaAnnotations> {
        self.own.area_annotations.as_ref()
    }

    /// The election-level fields.
    pub fn shared(&self) -> &'a BallotStyleShared {
        &self.styles.shared[self.own.shared as usize]
    }

    pub fn multi_contest_encoding_mode(&self) -> Option<MultiContestEncodingMode> {
        self.shared().multi_contest_encoding_mode
    }

    /// The contests of the style, in its order.
    pub fn contests(&self) -> impl ExactSizeIterator<Item = &'a Contest> + 'a {
        let contests = &self.styles.contests;
        self.own
            .contests
            .iter()
            .map(move |index| &contests[*index as usize])
    }

    /// The ballot style as an owned value, equal to the one added.
    pub fn to_ballot_style(&self) -> BallotStyle {
        let shared = self.shared().clone();
        BallotStyle {
            id: self.own.id.clone(),
            tenant_id: shared.tenant_id,
            election_event_id: shared.election_event_id,
            election_id: shared.election_id,
            num_allowed_revotes: shared.num_allowed_revotes,
            description: shared.description,
            public_key: shared.public_key,
            area_id: self.own.area_id.clone(),
            area_presentation: self.own.area_presentation.clone(),
            contests: self.contests().cloned().collect(),
            election_event_presentation: shared.election_event_presentation,
            election_presentation: shared.election_presentation,
            election_dates: shared.election_dates,
            election_event_annotations: shared.election_event_annotations,
            election_annotations: shared.election_annotations,
            area_annotations: self.own.area_annotations.clone(),
            multi_contest_encoding_mode: shared.multi_contest_encoding_mode,
            ballot_box_key: shared.ballot_box_key,
            voter_credential_issuer: shared.voter_credential_issuer,
        }
    }
}

/// Serializes a value with the keys of every JSON object in it sorted, so
/// that a value holding hash maps is written the same way every time.
pub struct SortedKeys<'a, T: ?Sized>(pub &'a T);

impl<T: Serialize + ?Sized> Serialize for SortedKeys<'_, T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut value = serde_json::to_value(self.0).map_err(ser::Error::custom)?;
        value.sort_all_objects();
        value.serialize(serializer)
    }
}

/// A list written as [`SortedKeys`] entries, one entry converted at a time.
struct SortedKeysList<'a, T>(&'a [T]);

impl<T: Serialize> Serialize for SortedKeysList<'_, T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter().map(SortedKeys))
    }
}

#[derive(Serialize)]
struct SharedBallotStylesFileRef<'a> {
    version: u32,
    shared: SortedKeysList<'a, BallotStyleShared>,
    contests: SortedKeysList<'a, Contest>,
    styles: &'a [OwnFields],
}

#[derive(Deserialize)]
struct SharedBallotStylesFile {
    version: u32,
    shared: Vec<BallotStyleShared>,
    contests: Vec<Contest>,
    styles: Vec<OwnFields>,
}

impl Serialize for SharedBallotStyles {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        SharedBallotStylesFileRef {
            version: SHARED_BALLOT_STYLES_VERSION,
            shared: SortedKeysList(&self.shared),
            contests: SortedKeysList(&self.contests),
            styles: &self.styles,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for SharedBallotStyles {
    /// Reads either format. A list of ballot styles is read one style at a
    /// time, so an old config never holds its full copies in memory at once.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct FormatVisitor;

        impl<'de> Visitor<'de> for FormatVisitor {
            type Value = SharedBallotStyles;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("a list of ballot styles or a shared ballot styles object")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut styles = SharedBallotStyles::new();
                while let Some(style) = seq.next_element::<BallotStyle>()? {
                    styles.push(style);
                }
                Ok(styles)
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                let file = SharedBallotStylesFile::deserialize(
                    de::value::MapAccessDeserializer::new(map),
                )?;
                SharedBallotStyles::from_file(file).map_err(de::Error::custom)
            }
        }

        deserializer.deserialize_any(FormatVisitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipes::pipe_inputs::tests::realistic_ballot_styles;
    use std::time::Instant;

    fn parse(json: &[u8]) -> SharedBallotStyles {
        serde_json::from_slice(json).unwrap()
    }

    /// Format 1, a list of ballot styles, reads back as the same styles.
    #[test]
    fn a_list_of_ballot_styles_reads_back_unchanged() {
        let styles = realistic_ballot_styles(30, 8, 3);
        let legacy = serde_json::to_vec(&styles).unwrap();

        let read = parse(&legacy);

        assert_eq!(read.to_ballot_styles(), styles);
        assert_eq!(read.shared_count(), 1);
        assert_eq!(read.contest_count(), 8);
    }

    /// Format 2 reads back as the styles it was written from, through both
    /// the owned and the borrowed way of adding them.
    #[test]
    fn the_shared_format_round_trips() {
        let styles = realistic_ballot_styles(30, 8, 3);
        let owned: SharedBallotStyles = styles.clone().into();
        let borrowed: SharedBallotStyles = styles.iter().collect();
        let json = serde_json::to_vec(&owned).unwrap();
        assert_eq!(json, serde_json::to_vec(&borrowed).unwrap());

        let value: serde_json::Value = serde_json::from_slice(&json).unwrap();
        assert_eq!(value["version"], 2);
        assert_eq!(value["shared"].as_array().unwrap().len(), 1);
        assert_eq!(value["contests"].as_array().unwrap().len(), 8);
        assert_eq!(value["styles"].as_array().unwrap().len(), 30);

        let read = parse(&json);
        assert_eq!(read.to_ballot_styles(), styles);
        // written again, the same JSON (maps in a JSON object have no order)
        assert_eq!(serde_json::to_value(&read).unwrap(), value);
    }

    /// Fields that differ between areas are never unified: a style whose
    /// election-level fields or contest differ keeps its own copy.
    #[test]
    fn differing_fields_and_contests_keep_their_own_copy() {
        let mut styles = realistic_ballot_styles(12, 4, 2);
        styles[3].public_key = None;
        styles[5].election_annotations = None;
        styles[7].description = Some("another description".to_string());
        styles[9].multi_contest_encoding_mode = Some(MultiContestEncodingMode::EXPANDED_CAPACITY);
        styles[10].ballot_box_key = Some(BallotBoxKey {
            key_id: "ballot-box".to_string(),
            public_key: "a key".to_string(),
        });
        styles[11].voter_credential_issuer = Some(VoterCredentialIssuer {
            key_id: "issuer".to_string(),
            key_version: 2,
            public_key: "another key".to_string(),
        });
        styles[4].contests[1].name = Some("renamed in one area".to_string());
        styles[6].contests[0].candidates.pop();
        styles[8].area_presentation = Some(Default::default());

        let shared: SharedBallotStyles = styles.clone().into();

        assert_eq!(shared.shared_count(), 7);
        assert_eq!(shared.contest_count(), 6);
        assert_eq!(shared.to_ballot_styles(), styles);
        for (read, style) in shared.iter().zip(&styles) {
            assert_eq!(read.area_presentation(), style.area_presentation.as_ref());
        }
        assert_eq!(
            parse(&serde_json::to_vec(&shared).unwrap()).to_ballot_styles(),
            styles
        );
    }

    /// The same area can have several styles, and the order of styles and of
    /// each style's contests is kept.
    #[test]
    fn order_and_repeated_areas_are_kept() {
        let mut styles = realistic_ballot_styles(6, 5, 3);
        styles[4].area_id = styles[1].area_id.clone();
        styles[2].contests.reverse();

        let shared: SharedBallotStyles = styles.clone().into();
        let ids: Vec<&str> = shared.iter().map(|style| style.id()).collect();

        assert_eq!(
            ids,
            styles
                .iter()
                .map(|style| style.id.as_str())
                .collect::<Vec<_>>()
        );
        let third: Vec<&str> = shared
            .iter()
            .nth(2)
            .unwrap()
            .contests()
            .map(|contest| contest.id.as_str())
            .collect();
        assert_eq!(
            third,
            styles[2]
                .contests
                .iter()
                .map(|contest| contest.id.as_str())
                .collect::<Vec<_>>()
        );
        assert_eq!(shared.to_ballot_styles(), styles);
    }

    /// A style added in parts is kept exactly as the whole style would be.
    #[test]
    fn a_style_added_in_parts_is_kept_as_the_whole_style() {
        let mut styles = realistic_ballot_styles(12, 4, 2);
        styles[3].public_key = None;
        styles[4].contests[1].name = Some("renamed in one area".to_string());
        styles[8].area_presentation = Some(Default::default());
        let whole: SharedBallotStyles = styles.iter().collect();
        let mut parts = SharedBallotStyles::new();
        for style in &styles {
            parts.push_parts(
                &style.id,
                &style.area_id,
                style.area_presentation.as_ref(),
                style.area_annotations.as_ref(),
                &BallotStyleShared::of(style),
                &style.contests,
            );
        }

        assert_eq!(
            serde_json::to_vec(&parts).unwrap(),
            serde_json::to_vec(&whole).unwrap()
        );
        assert_eq!(parts.to_ballot_styles(), styles);
    }

    /// The same styles write the same bytes, however the maps inside them
    /// (translations, annotations) happen to iterate: a `HashMap` built anew
    /// iterates in another order.
    #[test]
    fn equal_styles_write_the_same_bytes_whatever_their_map_order() {
        let languages: Vec<String> = (0..12).map(|index| format!("lang-{index}")).collect();
        let styles = realistic_ballot_styles(6, 3, 2);
        let with_maps = |reverse: bool| -> Vec<BallotStyle> {
            let mut styles = styles.clone();
            let mut keys = languages.clone();
            if reverse {
                keys.reverse();
            }
            for style in &mut styles {
                style.election_annotations = Some(
                    keys.iter()
                        .map(|key| (key.clone(), format!("annotation {key}")))
                        .collect(),
                );
                for contest in &mut style.contests {
                    contest.name_i18n = Some(
                        keys.iter()
                            .map(|key| (key.clone(), Some(format!("name {key}"))))
                            .collect(),
                    );
                }
            }
            styles
        };
        let first = with_maps(false);
        let second = with_maps(true);
        assert_eq!(first, second);

        let first_bytes = serde_json::to_vec(&SharedBallotStyles::from(first)).unwrap();
        let second_bytes = serde_json::to_vec(&SharedBallotStyles::from(second)).unwrap();

        assert_eq!(
            String::from_utf8(first_bytes).unwrap(),
            String::from_utf8(second_bytes).unwrap()
        );
    }

    /// A log line names how many parts are kept, never the parts.
    #[test]
    fn a_log_line_has_only_counts() {
        let shared = SharedBallotStyles::from(realistic_ballot_styles(30, 8, 2));
        assert_eq!(shared.len(), 30);
        assert_eq!(
            format!("{shared:?}"),
            "SharedBallotStyles { styles: 30, shared: 1, contests: 8 }"
        );
    }

    #[test]
    fn empty_lists_read_and_write() {
        let empty = parse(b"[]");
        assert!(empty.is_empty());
        let json = serde_json::to_vec(&empty).unwrap();
        assert!(parse(&json).is_empty());
    }

    /// An unknown version, or a position outside its list, is an error
    /// rather than a config read differently.
    #[test]
    fn a_malformed_shared_object_is_refused() {
        let styles = realistic_ballot_styles(2, 2, 1);
        let mut value = serde_json::to_value(SharedBallotStyles::from(styles)).unwrap();
        let mut future = value.clone();
        future["version"] = 3.into();
        assert!(serde_json::from_value::<SharedBallotStyles>(future).is_err());
        let mut bad_contest = value.clone();
        bad_contest["styles"][0]["contests"][0] = 7.into();
        assert!(serde_json::from_value::<SharedBallotStyles>(bad_contest).is_err());
        value["styles"][1]["shared"] = 1.into();
        assert!(serde_json::from_value::<SharedBallotStyles>(value).is_err());
        let error = serde_json::from_str::<SharedBallotStyles>("\"styles\"").unwrap_err();
        assert!(
            error.to_string().contains("a list of ballot styles or"),
            "{error}"
        );
    }

    /// Every field of a ballot style is either an own field or a shared one,
    /// so the shared format drops nothing.
    #[test]
    fn every_ballot_style_field_is_kept() {
        let style = realistic_ballot_styles(1, 1, 1).remove(0);
        let mut style_keys: Vec<String> = serde_json::to_value(&style)
            .unwrap()
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        let shared = SharedBallotStyles::from(vec![style]);
        let value = serde_json::to_value(&shared).unwrap();
        let mut keys: Vec<String> = value["shared"][0]
            .as_object()
            .unwrap()
            .keys()
            .chain(value["styles"][0].as_object().unwrap().keys())
            .filter(|key| *key != "shared")
            .cloned()
            .collect();
        style_keys.sort();
        keys.sort();
        assert_eq!(keys, style_keys);
    }

    /// The size and parse time of one election's ballot styles at a scale of
    /// tens of thousands of areas, in both formats. Slow in debug builds:
    /// run with `--ignored --nocapture`, preferably `--release`.
    #[test]
    #[ignore]
    fn ballot_styles_size_and_parse_time_at_scale() {
        let (areas, contests, per_area) = (20_000, 1_000, 3);
        let styles = realistic_ballot_styles(areas, contests, per_area);
        let legacy = serde_json::to_vec(&styles).unwrap();
        let shared = serde_json::to_vec(&SharedBallotStyles::from(styles)).unwrap();

        let start = Instant::now();
        let from_legacy = parse(&legacy);
        let legacy_parse = start.elapsed();
        let start = Instant::now();
        let from_shared = parse(&shared);
        let shared_parse = start.elapsed();
        let start = Instant::now();
        let full: Vec<BallotStyle> = serde_json::from_slice(&legacy).unwrap();
        let full_parse = start.elapsed();

        eprintln!(
            "{areas} areas x {per_area} of {contests} contests: list of styles {} bytes, \
             shared {} bytes; parse as Vec<BallotStyle> {full_parse:?}, list into shared \
             {legacy_parse:?}, shared {shared_parse:?}",
            legacy.len(),
            shared.len()
        );
        assert_eq!(from_legacy.len(), areas);
        assert_eq!(from_shared.len(), areas);
        assert_eq!(full.len(), areas);
        assert!(shared.len() * 10 < legacy.len());
    }
}
