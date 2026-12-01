// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! A ballot design's digest: what one area's voters are shown for one
//! election, hashed so that the same design gives the same digest in the
//! Election Architect, before import, and in windmill, at publication.
//!
//! The input is the ballot style the platform builds
//! ([`crate::ballot_style::create_ballot_style`]), not a second description of
//! a ballot. Three things in a style change on their way through an import
//! without the design changing, and the digest leaves them out:
//!
//! * Ids. The importer renumbers every UUID, so each id is replaced by the
//!   entity's stable key: an area's name (the voters CSV resolves areas by
//!   name, so names are unique), an election's, contest's or candidate's
//!   external id, and an image document's file name. Only in the fields that
//!   hold ids and urls ([`FieldKind`]): what voters read is hashed as written,
//!   so a name that spells an id is not taken for one.
//! * The tenant, the event id, the public key, timestamps and the election's
//!   dates. The schedule is configuration, and the manifest covers it through
//!   the scheduled events file; the dates a style carries also record when
//!   voting actually started, which is not.
//! * The order of contests and candidates. A style lists them in database id
//!   order, which the renumbering shuffles; voters see `sort_order` and the
//!   ordering policy, which stay in.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::ballot::{BallotStyle, Enrollment, LockedDown};
use crate::types::hasura::core::{Area, Candidate, Contest, Election};

use super::problem::{Code, Problem};

/// Keys dropped at every depth.
const VOLATILE_FIELDS: &[&str] = &[
    "tenant_id",
    "election_event_id",
    "public_key",
    "created_at",
    "last_updated_at",
    "election_dates",
];

/// Lists whose order is the database's rather than the voter's.
const UNORDERED_LISTS: &[&str] = &["contests", "candidates"];

/// The kinds of entity a style refers to by id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum EntityKind {
    Area,
    Election,
    Contest,
    Candidate,
    Document,
}

impl EntityKind {
    fn prefix(self) -> &'static str {
        match self {
            EntityKind::Area => "area",
            EntityKind::Election => "election",
            EntityKind::Contest => "contest",
            EntityKind::Candidate => "candidate",
            EntityKind::Document => "document",
        }
    }
}

/// Every id a style can carry, and the stable key that replaces it.
#[derive(Debug, Clone, Default)]
pub struct DesignKeys {
    by_id: BTreeMap<String, (EntityKind, String)>,
}

impl DesignKeys {
    /// The keys of an event's entities. An election, contest or candidate
    /// without an external id, or an area without a name, has no key that
    /// survives an import, so its designs can't be digested.
    pub fn of_entities(
        areas: &[Area],
        elections: &[Election],
        contests: &[Contest],
        candidates: &[Candidate],
    ) -> Result<Self, Problem> {
        let mut keys = DesignKeys::default();
        for area in areas {
            keys.insert(EntityKind::Area, &area.id, area.name.as_deref())?;
        }
        for election in elections {
            keys.insert(
                EntityKind::Election,
                &election.id,
                election.external_id.as_deref(),
            )?;
        }
        for contest in contests {
            keys.insert(
                EntityKind::Contest,
                &contest.id,
                contest.external_id.as_deref(),
            )?;
        }
        for candidate in candidates {
            keys.insert(
                EntityKind::Candidate,
                &candidate.id,
                candidate.external_id.as_deref(),
            )?;
        }
        Ok(keys)
    }

    /// An uploaded file a style may name, such as a candidate's photograph.
    pub fn with_document(mut self, id: &str, file_name: &str) -> Self {
        self.by_id.insert(
            id.to_string(),
            (EntityKind::Document, file_name.to_string()),
        );
        self
    }

    fn insert(
        &mut self,
        kind: EntityKind,
        id: &str,
        key: Option<&str>,
    ) -> Result<(), Problem> {
        match key.map(str::trim).filter(|key| !key.is_empty()) {
            Some(key) => {
                self.by_id.insert(id.to_string(), (kind, key.to_string()));
                Ok(())
            }
            None => Err(no_stable_key(kind, id)),
        }
    }

    /// The key of `id`, if it is one of the event's entities.
    pub fn key(&self, id: &str) -> Option<&str> {
        self.by_id.get(id).map(|(_, key)| key.as_str())
    }

    fn reference(&self, id: &str) -> Option<String> {
        self.by_id
            .get(id)
            .map(|(kind, key)| format!("{}:{key}", kind.prefix()))
    }
}

/// What the value of a field is, going by the field's name. Only a field
/// that holds an id or an uploaded file's path is rewritten: a name, a
/// description or an annotation is what voters read, and is hashed as written
/// even when it reads like an id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FieldKind {
    /// `id`, `contest_id`, `image_document_id`: one entity's id.
    Id,
    /// `contest_ids`: a list of ids.
    Ids,
    /// `url`, `logo_url`: possibly an uploaded file's bucket path.
    Url,
    /// `name_i18n`, `annotations`: translations and annotations, whose own
    /// keys are language codes and names somebody chose (`id` is Indonesian).
    /// Nothing under them is a reference.
    Text,
    Other,
}

const ID_FIELD: &str = "id";
const ID_SUFFIX: &str = "_id";
const IDS_SUFFIX: &str = "_ids";
const URL_FIELD: &str = "url";
const URL_SUFFIX: &str = "_url";
const TEXT_FIELDS: &[&str] = &["i18n", "annotations"];
const TEXT_SUFFIXES: &[&str] = &["_i18n", "_annotations"];

impl FieldKind {
    fn of(name: &str) -> Self {
        if TEXT_FIELDS.contains(&name)
            || TEXT_SUFFIXES.iter().any(|suffix| name.ends_with(suffix))
        {
            FieldKind::Text
        } else if name == ID_FIELD || name.ends_with(ID_SUFFIX) {
            FieldKind::Id
        } else if name.ends_with(IDS_SUFFIX) {
            FieldKind::Ids
        } else if name == URL_FIELD || name.ends_with(URL_SUFFIX) {
            FieldKind::Url
        } else {
            FieldKind::Other
        }
    }
}

fn document_reference(path: &str) -> Option<String> {
    public_file_name(path)
        .map(|name| format!("{}:{name}", EntityKind::Document.prefix()))
}

/// `tenant-<id>/document-<id>/<name>`, the bucket-relative path of an
/// uploaded file, as its file name. Both ids change on import.
fn public_file_name(text: &str) -> Option<&str> {
    let rest = text.strip_prefix("tenant-")?;
    let (_, rest) = rest.split_once("/document-")?;
    let (_, name) = rest.split_once('/')?;
    (!name.is_empty() && !name.contains('/')).then_some(name)
}

fn no_stable_key(kind: EntityKind, id: &str) -> Problem {
    let what = match kind {
        EntityKind::Area => "name",
        _ => "external id",
    };
    Problem::error(
        Code::MissingField,
        format!("{}s", kind.prefix()),
        format!(
            "{} {id} has no {what}, so its ballot designs can't be identified \
             after an import",
            kind.prefix()
        ),
    )
    .id("design.no-stable-key")
    .detail("kind", kind.prefix())
    .detail("id", id)
}

/// One ballot design in a configuration: an area's ballot for an election.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BallotDesign {
    /// The area's name.
    pub area: String,
    /// The election's external id.
    pub election: String,
    /// Starts at 1 and goes up by one each time the digest changes.
    pub version: u32,
    pub sha256: String,
}

/// A design's digest, before it is given a version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesignDigest {
    pub area: String,
    pub election: String,
    pub sha256: String,
}

/// The signed projection used by the producer and the publishing receiver.
/// This is independent of the signature/manifest format and the per-ballot
/// revision counter.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum DesignDigestAlgorithm {
    #[default]
    V1,
    V2,
}

impl DesignDigestAlgorithm {
    pub(crate) fn is_v1(&self) -> bool {
        *self == Self::V1
    }
}

const V2_DOMAIN: &[u8] = b"sequent.ballot-design/v2\n";
const EVENT_ANNOTATIONS: &str = "election_event_annotations";
const JANITOR_MESSAGING: &str = "janitor.param.event.messaging_config";

/// The historical digest of one ballot style.
pub fn ballot_design_digest(
    style: &BallotStyle,
    keys: &DesignKeys,
) -> Result<DesignDigest, Problem> {
    ballot_design_digest_with_algorithm(style, keys, DesignDigestAlgorithm::V1)
}

pub fn ballot_design_digest_with_algorithm(
    style: &BallotStyle,
    keys: &DesignKeys,
    algorithm: DesignDigestAlgorithm,
) -> Result<DesignDigest, Problem> {
    let key_of = |kind: EntityKind, id: &str| {
        keys.key(id)
            .map(str::to_string)
            .ok_or_else(|| no_stable_key(kind, id))
    };
    let area = key_of(EntityKind::Area, &style.area_id)?;
    let election = key_of(EntityKind::Election, &style.election_id)?;

    let value = serde_json::to_value(style).map_err(|error| {
        Problem::error(
            Code::InvalidValue,
            "ballot_styles",
            format!("a ballot style could not be read: {error}"),
        )
        .id("design.unreadable-style")
        .detail("reason", error)
    })?;
    let mut normalised = normalise(value, keys);
    if let Value::Object(map) = &mut normalised {
        // The style's own id: windmill mints a v4 one per publication.
        map.remove("id");
        // The receiver provisions and verifies this public receipt key when
        // publishing, after the design was signed. It is not ballot design.
        map.remove("ballot_box_key");
        if algorithm == DesignDigestAlgorithm::V2 {
            // These two root event annotations mirror messaging configuration.
            // Never remove the same keys from any other annotation object.
            if let Some(Value::Object(annotations)) =
                map.get_mut(EVENT_ANNOTATIONS)
            {
                annotations.remove(
                    crate::types::messaging::MESSAGING_CONFIG_ANNOTATION,
                );
                annotations.remove(JANITOR_MESSAGING);
                if annotations.is_empty() {
                    map.remove(EVENT_ANNOTATIONS);
                }
            } else if matches!(map.get(EVENT_ANNOTATIONS), Some(Value::Null)) {
                map.remove(EVENT_ANNOTATIONS);
            }
        }
    }

    // Without this domain separator an old publisher that overlooked an
    // unknown manifest field could accept a V2 design with no messaging.
    let mut bytes = match algorithm {
        DesignDigestAlgorithm::V1 => Vec::new(),
        DesignDigestAlgorithm::V2 => V2_DOMAIN.to_vec(),
    };
    write_sorted(&normalised, &mut bytes);
    Ok(DesignDigest {
        area,
        election,
        sha256: hex::encode(Sha256::digest(&bytes)),
    })
}

/// Every style's digest, ordered by area and election.
pub fn ballot_design_digests(
    styles: &[BallotStyle],
    keys: &DesignKeys,
) -> Result<Vec<DesignDigest>, Problem> {
    ballot_design_digests_with_algorithm(
        styles,
        keys,
        DesignDigestAlgorithm::V1,
    )
}

pub fn ballot_design_digests_with_algorithm(
    styles: &[BallotStyle],
    keys: &DesignKeys,
    algorithm: DesignDigestAlgorithm,
) -> Result<Vec<DesignDigest>, Problem> {
    let mut digests = styles
        .iter()
        .map(|style| {
            ballot_design_digest_with_algorithm(style, keys, algorithm)
        })
        .collect::<Result<Vec<_>, _>>()?;
    digests.sort_by(|left, right| {
        (&left.area, &left.election).cmp(&(&right.area, &right.election))
    });
    Ok(digests)
}

/// The designs of a new revision, numbered against the previous revision's:
/// an unchanged design keeps its version, a changed one goes up by one and a
/// new one starts at 1.
pub fn versioned(
    previous: &[BallotDesign],
    current: Vec<DesignDigest>,
) -> Vec<BallotDesign> {
    current
        .into_iter()
        .map(|digest| {
            let before = previous.iter().find(|design| {
                design.area == digest.area && design.election == digest.election
            });
            let version = match before {
                Some(design) if design.sha256 == digest.sha256 => {
                    design.version
                }
                Some(design) => design.version.saturating_add(1),
                None => 1,
            };
            BallotDesign {
                area: digest.area,
                election: digest.election,
                version,
                sha256: digest.sha256,
            }
        })
        .collect()
}

/// The event presentation fields the platform itself writes after a package
/// is signed, with no new approval, and that every ballot style embeds:
///
/// - `enrollment`: a scheduled START_ENROLLMENT_PERIOD or END_ENROLLMENT_PERIOD
///   (windmill `tasks::manage_election_event_enrollment`).
/// - `locked_down`: a scheduled START_LOCKDOWN_PERIOD or END_LOCKDOWN_PERIOD
///   (windmill `tasks::manage_election_event_lockdown`).
///
/// Nothing else is: the signing and ceremony policies, the electoral options
/// and the voter-facing design stay bound to the signed digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeBaseline {
    pub enrollment: Option<Enrollment>,
    pub locked_down: Option<LockedDown>,
}

const ENROLLMENT_VALUES: [Option<Enrollment>; 3] =
    [None, Some(Enrollment::ENABLED), Some(Enrollment::DISABLED)];
const LOCKED_DOWN_VALUES: [Option<LockedDown>; 3] = [
    None,
    Some(LockedDown::LOCKED_DOWN),
    Some(LockedDown::NOT_LOCKED_DOWN),
];

impl RuntimeBaseline {
    /// Every value the two fields can hold together.
    fn candidates() -> impl Iterator<Item = RuntimeBaseline> {
        ENROLLMENT_VALUES.into_iter().flat_map(|enrollment| {
            LOCKED_DOWN_VALUES.into_iter().map(move |locked_down| {
                RuntimeBaseline {
                    enrollment: enrollment.clone(),
                    locked_down,
                }
            })
        })
    }

    /// The styles with these values put in, or `None` when that changes none.
    fn restore(&self, styles: &[BallotStyle]) -> Option<Vec<BallotStyle>> {
        let mut changed = false;
        let restored: Vec<BallotStyle> = styles
            .iter()
            .cloned()
            .map(|mut style| {
                if let Some(presentation) =
                    style.election_event_presentation.as_mut()
                {
                    if presentation.enrollment != self.enrollment
                        || presentation.locked_down != self.locked_down
                    {
                        presentation.enrollment = self.enrollment.clone();
                        presentation.locked_down = self.locked_down.clone();
                        changed = true;
                    }
                }
                style
            })
            .collect();
        changed.then_some(restored)
    }
}

/// What [`check_approved_designs`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovedDesignCheck {
    /// Each style's digest: as published, or, when [`Self::restored`] is set,
    /// with the runtime fields back at their signed values, which are then
    /// exactly the approved digests.
    pub digests: Vec<DesignDigest>,
    /// Empty when every style is an approved design.
    pub mismatches: Vec<DesignMismatch>,
    /// The runtime fields as the designs were signed, when the published ones
    /// differ and putting them back made every style the approved design.
    pub restored: Option<RuntimeBaseline>,
}

/// Checks published ballot styles against the approved designs, allowing
/// only for the documented runtime changes of [`RuntimeBaseline`].
///
/// The digests themselves (V1 or V2, as the manifest says) are computed as
/// always. When they differ from the approved ones, the runtime fields of
/// every style are set to one same pair of values (the event has one
/// presentation), for each pair they can hold; the first that makes every
/// digest the approved one is what the signers approved, and the styles pass.
/// The approved digest covers those fields as signed, so nothing else can be
/// made to match: a change to any other field, a ballot the manifest never
/// approved, or styles that would need different values remain mismatches,
/// reported with their digests as published. Only the comparison is changed:
/// what is published, and every gate that reads the event's presentation
/// (the lockdown among them), keep the event's actual values.
pub fn check_approved_designs(
    styles: &[BallotStyle],
    keys: &DesignKeys,
    algorithm: DesignDigestAlgorithm,
    approved: &[BallotDesign],
) -> Result<ApprovedDesignCheck, Problem> {
    let digests =
        ballot_design_digests_with_algorithm(styles, keys, algorithm)?;
    let found = mismatches(approved, &digests);
    if found.is_empty() {
        return Ok(ApprovedDesignCheck {
            digests,
            mismatches: found,
            restored: None,
        });
    }
    for baseline in RuntimeBaseline::candidates() {
        let Some(restored) = baseline.restore(styles) else {
            continue;
        };
        let candidate =
            ballot_design_digests_with_algorithm(&restored, keys, algorithm)?;
        if mismatches(approved, &candidate).is_empty() {
            return Ok(ApprovedDesignCheck {
                digests: candidate,
                mismatches: Vec::new(),
                restored: Some(baseline),
            });
        }
    }
    Ok(ApprovedDesignCheck {
        digests,
        mismatches: found,
        restored: None,
    })
}

/// A published ballot that differs from what the signed manifest approved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesignMismatch {
    pub area: String,
    pub election: String,
    /// What the manifest approved; `None` when it approved no such ballot.
    pub expected: Option<String>,
    pub actual: String,
}

impl std::fmt::Display for DesignMismatch {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.expected {
            Some(expected) => write!(
                formatter,
                "the ballot of {} in {} is not the approved design: its digest \
                 is {}, and the signed configuration says {expected}. Restore \
                 the approved design, or have its change approved and signed \
                 in a new configuration revision",
                self.area, self.election, self.actual
            ),
            None => write!(
                formatter,
                "the ballot of {} in {} is not in the signed configuration; \
                 have it approved and signed in a new configuration revision",
                self.area, self.election
            ),
        }
    }
}

/// Every published design that the manifest didn't approve as it is.
pub fn mismatches(
    approved: &[BallotDesign],
    published: &[DesignDigest],
) -> Vec<DesignMismatch> {
    published
        .iter()
        .filter_map(|digest| {
            let expected = approved.iter().find(|design| {
                design.area == digest.area && design.election == digest.election
            });
            match expected {
                Some(design) if design.sha256 == digest.sha256 => None,
                _ => Some(DesignMismatch {
                    area: digest.area.clone(),
                    election: digest.election.clone(),
                    expected: expected.map(|design| design.sha256.clone()),
                    actual: digest.sha256.clone(),
                }),
            }
        })
        .collect()
}

fn normalise(value: Value, keys: &DesignKeys) -> Value {
    normalise_field(value, FieldKind::Other, keys)
}

fn normalise_field(value: Value, kind: FieldKind, keys: &DesignKeys) -> Value {
    if kind == FieldKind::Text {
        return value;
    }
    match value {
        Value::String(text) => {
            let replaced = match kind {
                FieldKind::Id => keys.reference(&text),
                FieldKind::Url => document_reference(&text),
                FieldKind::Ids | FieldKind::Text | FieldKind::Other => None,
            };
            Value::String(replaced.unwrap_or(text))
        }
        Value::Array(items) => {
            let of_items = match kind {
                FieldKind::Ids => FieldKind::Id,
                _ => FieldKind::Other,
            };
            Value::Array(
                items
                    .into_iter()
                    .map(|item| normalise_field(item, of_items, keys))
                    .collect(),
            )
        }
        Value::Object(map) => {
            let mut out = Map::new();
            for (name, nested) in map {
                if VOLATILE_FIELDS.contains(&name.as_str()) {
                    continue;
                }
                let mut nested =
                    normalise_field(nested, FieldKind::of(&name), keys);
                if UNORDERED_LISTS.contains(&name.as_str()) {
                    sort_by_key(&mut nested);
                }
                out.insert(name, nested);
            }
            Value::Object(out)
        }
        other => other,
    }
}

/// Orders a list of entities by their (already replaced) id, and by their
/// whole content when two share one.
fn sort_by_key(list: &mut Value) {
    if let Value::Array(items) = list {
        let mut keyed: Vec<(String, Vec<u8>, Value)> = items
            .drain(..)
            .map(|item| {
                let id = item
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let mut text = Vec::new();
                write_sorted(&item, &mut text);
                (id, text, item)
            })
            .collect();
        keyed.sort_by(|left, right| {
            (&left.0, &left.1).cmp(&(&right.0, &right.1))
        });
        items.extend(keyed.into_iter().map(|(_, _, item)| item));
    }
}

/// JSON with every object's keys in byte order. Unlike
/// [`crate::signing::canonical_json`] it accepts floats, which a ballot's
/// presentation may hold; `serde_json` writes each f64 one way.
fn write_sorted(value: &Value, out: &mut Vec<u8>) {
    match value {
        Value::Array(items) => {
            out.push(b'[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(b',');
                }
                write_sorted(item, out);
            }
            out.push(b']');
        }
        Value::Object(map) => {
            let mut entries: Vec<(&String, &Value)> = map.iter().collect();
            entries.sort_by_key(|(name, _)| *name);
            out.push(b'{');
            for (index, (name, nested)) in entries.into_iter().enumerate() {
                if index > 0 {
                    out.push(b',');
                }
                out.extend(Value::String(name.clone()).to_string().as_bytes());
                out.push(b':');
                write_sorted(nested, out);
            }
            out.push(b'}');
        }
        scalar => out.extend(scalar.to_string().as_bytes()),
    }
}

#[cfg(test)]
#[path = "design_tests.rs"]
mod design_tests;
