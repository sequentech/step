// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The published ballot styles a tally execution reads, with what areas
//! share held once.
//!
//! A published ballot style is a full copy, per area, of data that is the same
//! in every area of an election: the election event and election
//! presentation, annotations, dates and public key, and every contest the area
//! votes on with all its candidates. An election with tens of thousands of
//! areas stores it tens of thousands of times. The stored styles are read a
//! page at a time, each is parsed and then reduced to its own fields plus
//! shared handles to its election-level fields and contests, and its stored
//! text and parsed copy are dropped before the next.
//!
//! Sharing is found by comparing values, never assumed: a style whose fields
//! or contests differ from the others' keeps its own copy and comes back
//! exactly as it was published.

use crate::postgres::ballot_style::PublishedBallotStylePages;
use crate::services::cpu_bound::run_in_place_cpu_bound;
use crate::types::error::{Error, Result};
use deadpool_postgres::Transaction;
use sequent_core::ballot::{AreaAnnotations, AreaPresentation, BallotStyle, Contest};
use sequent_core::serialization::deserialize_with_path::deserialize_str;
use sequent_core::types::hasura::core::BallotStyle as BallotStyleRow;
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;
use tracing::{event, instrument, Level};
use velvet::pipes::shared_ballot_styles::{BallotStyleShared, SharedBallotStyles};

/// How many stored ballot styles are read from the database at a time.
const BALLOT_STYLES_PAGE_SIZE: i32 = 256;

/// How many earlier distinct values of the same election or contest a new one
/// is compared with before it is kept as a distinct copy. Equal values are
/// normally found at the first comparison; the bound keeps an election whose
/// styles all differ from taking time quadratic in its areas. A value kept
/// twice is still exact.
const MAX_COMPARED: usize = 16;

/// One published ballot style: its own fields, and shared handles to the
/// parts it has in common with other styles.
#[derive(Clone, PartialEq)]
pub struct TallyBallotStyle {
    pub id: String,
    pub area_id: String,
    pub area_presentation: Option<AreaPresentation>,
    pub area_annotations: Option<AreaAnnotations>,
    /// The election-level fields, shared with every style with equal ones.
    pub shared: Arc<BallotStyleShared>,
    /// The contests in the style's order, each shared with every style that
    /// has an equal copy.
    pub contests: Vec<Arc<Contest>>,
}

impl fmt::Debug for TallyBallotStyle {
    // The shared parts are the same in every area-contest that logs one.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TallyBallotStyle")
            .field("id", &self.id)
            .field("area_id", &self.area_id)
            .field("election_id", &self.shared.election_id)
            .field("contests", &self.contests.len())
            .finish()
    }
}

impl TallyBallotStyle {
    pub fn election_id(&self) -> &str {
        &self.shared.election_id
    }

    /// The contests that are not acclaimed, as
    /// `sequent_core::ballot_codec::multi_ballot::votable_contests` picks
    /// them.
    pub fn votable_contests(&self) -> impl Iterator<Item = &Arc<Contest>> {
        self.contests
            .iter()
            .filter(|contest| !contest.is_acclaimed())
    }

    /// The whole ballot style, as it was published.
    #[cfg(test)]
    pub(crate) fn to_ballot_style(&self) -> BallotStyle {
        let shared = BallotStyleShared::clone(&self.shared);
        BallotStyle {
            id: self.id.clone(),
            tenant_id: shared.tenant_id,
            election_event_id: shared.election_event_id,
            election_id: shared.election_id,
            num_allowed_revotes: shared.num_allowed_revotes,
            description: shared.description,
            public_key: shared.public_key,
            area_id: self.area_id.clone(),
            area_presentation: self.area_presentation.clone(),
            contests: self
                .contests
                .iter()
                .map(|contest| Contest::clone(contest))
                .collect(),
            election_event_presentation: shared.election_event_presentation,
            election_presentation: shared.election_presentation,
            election_dates: shared.election_dates,
            election_event_annotations: shared.election_event_annotations,
            election_annotations: shared.election_annotations,
            area_annotations: self.area_annotations.clone(),
            multi_contest_encoding_mode: shared.multi_contest_encoding_mode,
            ballot_box_key: shared.ballot_box_key,
            voter_credential_issuer: shared.voter_credential_issuer,
        }
    }

    /// Adds the style to velvet's shared ballot styles, as
    /// `SharedBallotStyles::push_ref` would add the whole style.
    pub fn push_to(&self, styles: &mut SharedBallotStyles) {
        styles.push_parts(
            &self.id,
            &self.area_id,
            self.area_presentation.as_ref(),
            self.area_annotations.as_ref(),
            &self.shared,
            self.contests.iter().map(|contest| &**contest),
        );
    }
}

/// A style on its own, sharing nothing with other styles.
#[cfg(test)]
impl From<BallotStyle> for TallyBallotStyle {
    fn from(style: BallotStyle) -> Self {
        BallotStyleInterner::default().intern(style)
    }
}

/// The distinct values of each id, each kept once. Values are only compared
/// with those of the same id, in whatever order the ids come.
struct DistinctValues<T> {
    by_id: HashMap<String, Vec<Arc<T>>>,
    count: usize,
}

impl<T> Default for DistinctValues<T> {
    fn default() -> Self {
        Self {
            by_id: HashMap::new(),
            count: 0,
        }
    }
}

impl<T: PartialEq> DistinctValues<T> {
    fn intern(&mut self, id: String, value: T) -> Arc<T> {
        let kept = self.by_id.entry(id).or_default();
        if let Some(equal) = kept
            .iter()
            .rev()
            .take(MAX_COMPARED)
            .find(|kept| ***kept == value)
        {
            return Arc::clone(equal);
        }
        let value = Arc::new(value);
        kept.push(Arc::clone(&value));
        self.count += 1;
        value
    }
}

/// Turns ballot styles into [`TallyBallotStyle`]s, keeping each distinct set
/// of election-level fields and each distinct contest once.
#[derive(Default)]
pub struct BallotStyleInterner {
    shared: DistinctValues<BallotStyleShared>,
    contests: DistinctValues<Contest>,
}

impl BallotStyleInterner {
    /// How many distinct sets of election-level fields are held.
    pub fn shared_count(&self) -> usize {
        self.shared.count
    }

    /// How many distinct contests are held.
    pub fn contest_count(&self) -> usize {
        self.contests.count
    }

    pub fn intern(&mut self, style: BallotStyle) -> TallyBallotStyle {
        let shared = self
            .shared
            .intern(style.election_id.clone(), BallotStyleShared::of(&style));
        // Exhaustive, so that a field added to `BallotStyle` fails to compile
        // here rather than being dropped.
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
            .map(|contest| self.contests.intern(contest.id.clone(), contest))
            .collect();
        TallyBallotStyle {
            id,
            area_id,
            area_presentation,
            area_annotations,
            shared,
            contests,
        }
    }
}

/// The ballot style stored in a row, parsed in full. A row without a
/// `ballot_eml` fails as an empty document does.
pub fn parse_ballot_style_row(row: &BallotStyleRow) -> Result<BallotStyle> {
    deserialize_str(row.ballot_eml.as_deref().unwrap_or("")).map_err(Error::from)
}

/// Builds the tally's ballot styles from stored rows, one row at a time.
#[derive(Default)]
pub struct TallyBallotStylesBuilder {
    interner: BallotStyleInterner,
    styles: Vec<Arc<TallyBallotStyle>>,
}

impl TallyBallotStylesBuilder {
    /// Parses and adds one stored ballot style; its text is dropped with it.
    pub fn push_row(&mut self, row: BallotStyleRow) -> Result<()> {
        let style = parse_ballot_style_row(&row)?;
        drop(row);
        self.styles.push(Arc::new(self.interner.intern(style)));
        Ok(())
    }

    /// The styles in the order their rows were added.
    pub fn finish(self) -> Vec<Arc<TallyBallotStyle>> {
        self.styles
    }
}

/// The published ballot styles of the elections, in the order
/// `get_ballot_styles_by_elections` returns their rows, read and parsed a
/// page at a time.
#[instrument(skip(hasura_transaction), err)]
pub async fn load_tally_ballot_styles(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    election_ids: &[String],
) -> Result<Vec<Arc<TallyBallotStyle>>> {
    let mut pages = PublishedBallotStylePages::open(
        hasura_transaction,
        tenant_id,
        election_event_id,
        election_ids,
        BALLOT_STYLES_PAGE_SIZE,
    )
    .await?;
    let mut builder = TallyBallotStylesBuilder::default();
    while let Some(rows) = pages.next_page(hasura_transaction).await? {
        run_in_place_cpu_bound(|| -> Result<()> {
            for row in rows {
                builder.push_row(row)?;
            }
            Ok(())
        })?;
    }
    event!(
        Level::INFO,
        "Read {} ballot styles holding {} distinct election-level fields and {} distinct contests",
        builder.styles.len(),
        builder.interner.shared_count(),
        builder.interner.contest_count()
    );
    Ok(builder.finish())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::postgres::ballot_style::get_ballot_styles_by_elections;
    use crate::postgres::trusted_write;
    use crate::services::database::hasura_test_pool;
    use sequent_core::ballot::{BallotBoxKey, MultiContestEncodingMode};
    use sequent_core::voter_credential::VoterCredentialIssuer;
    use uuid::Uuid;
    use velvet::fixtures::ballot_styles::get_ballot_style_1;

    /// `count` styles of one election, each in its own area with the same
    /// `contests` contests.
    pub(crate) fn styles_sharing_contests(count: usize, contests: usize) -> Vec<BallotStyle> {
        let template = get_ballot_style_1(
            &Uuid::new_v4(),
            &Uuid::new_v4(),
            &Uuid::new_v4(),
            &Uuid::new_v4(),
        );
        let contest_template = template.contests[0].clone();
        let contests: Vec<Contest> = (0..contests)
            .map(|index| Contest {
                id: format!("contest-{index}"),
                name: Some(format!("Contest {index}")),
                ..contest_template.clone()
            })
            .collect();
        (0..count)
            .map(|index| BallotStyle {
                id: format!("style-{index}"),
                area_id: format!("area-{index}"),
                contests: contests.clone(),
                ..template.clone()
            })
            .collect()
    }

    fn row(style: &BallotStyle) -> BallotStyleRow {
        BallotStyleRow {
            id: style.id.clone(),
            tenant_id: style.tenant_id.clone(),
            election_id: style.election_id.clone(),
            area_id: Some(style.area_id.clone()),
            created_at: None,
            last_updated_at: None,
            labels: None,
            annotations: None,
            ballot_eml: Some(serde_json::to_string(style).unwrap()),
            ballot_signature: None,
            status: None,
            election_event_id: style.election_event_id.clone(),
            deleted_at: None,
            ballot_publication_id: "publication".to_string(),
        }
    }

    /// The rows parsed at once, each in full.
    fn reference_parse(rows: &[BallotStyleRow]) -> Result<Vec<BallotStyle>> {
        rows.iter()
            .map(|row| {
                deserialize_str::<BallotStyle>(row.ballot_eml.as_deref().unwrap_or(""))
                    .map_err(|error| error.into())
            })
            .collect()
    }

    fn build(rows: Vec<BallotStyleRow>) -> Result<Vec<Arc<TallyBallotStyle>>> {
        let mut builder = TallyBallotStylesBuilder::default();
        for row in rows {
            builder.push_row(row)?;
        }
        Ok(builder.finish())
    }

    /// Styles that differ from the others in their election-level fields,
    /// their own fields or one contest.
    fn shared_and_differing_styles() -> Vec<BallotStyle> {
        let mut styles = styles_sharing_contests(14, 4);
        styles[3].public_key = None;
        styles[5].election_annotations =
            Some(HashMap::from([("key".to_string(), "value".to_string())]));
        styles[7].description = Some("another description".to_string());
        styles[9].multi_contest_encoding_mode = Some(MultiContestEncodingMode::EXPANDED_CAPACITY);
        styles[4].contests[1].name = Some("renamed in one area".to_string());
        styles[6].contests[0].candidates.pop();
        styles[8].area_presentation = Some(Default::default());
        styles[10].area_id = styles[1].area_id.clone();
        styles[11].contests.reverse();
        styles[2].contests[0].is_acclaimed = Some(true);
        styles[12].ballot_box_key = Some(BallotBoxKey {
            key_id: "key-1".to_string(),
            public_key: "cHVibGljIGtleQ==".to_string(),
        });
        styles[13].voter_credential_issuer = Some(VoterCredentialIssuer {
            key_id: "issuer-1".to_string(),
            key_version: 1,
            public_key: "aXNzdWVyIGtleQ==".to_string(),
        });
        styles
    }

    /// Each row reads back as the full parse of its `ballot_eml`, in order,
    /// whether it shares its parts or not.
    #[test]
    fn each_style_reads_back_as_its_full_parse() {
        let styles = shared_and_differing_styles();
        let rows: Vec<BallotStyleRow> = styles.iter().map(row).collect();
        let expected = reference_parse(&rows).unwrap();
        assert_eq!(expected, styles);

        let mut builder = TallyBallotStylesBuilder::default();
        for row in rows {
            builder.push_row(row).unwrap();
        }
        assert_eq!(builder.interner.shared_count(), 7);
        assert_eq!(builder.interner.contest_count(), 7);
        let actual = builder.finish();

        let read_back: Vec<BallotStyle> =
            actual.iter().map(|style| style.to_ballot_style()).collect();
        assert_eq!(read_back, expected);
        for (style, expected) in actual.iter().zip(&expected) {
            assert_eq!(style.election_id(), expected.election_id);
            assert_eq!(
                style
                    .votable_contests()
                    .map(|contest| &**contest)
                    .collect::<Vec<_>>(),
                sequent_core::ballot_codec::multi_ballot::votable_contests(&expected.contests)
                    .collect::<Vec<_>>()
            );
        }
        // the one style with a renamed contest keeps its own copy only of it
        assert!(!Arc::ptr_eq(&actual[4].contests[1], &actual[0].contests[1]));
        assert!(Arc::ptr_eq(&actual[4].contests[0], &actual[0].contests[0]));
    }

    /// A row without a ballot or with one that does not parse fails as the
    /// full parse of every row does.
    #[test]
    fn missing_and_invalid_ballot_styles_are_refused() {
        let styles = styles_sharing_contests(2, 1);
        for broken in [
            None,
            Some("{".to_string()),
            Some(r#"{"id": 3}"#.to_string()),
        ] {
            let mut rows: Vec<BallotStyleRow> = styles.iter().map(row).collect();
            rows[1].ballot_eml = broken;
            let expected = reference_parse(&rows).unwrap_err().to_string();
            let actual = build(rows).unwrap_err().to_string();
            assert_eq!(actual, expected);
        }
    }

    /// However many areas share them, `k` equal contests and one set of
    /// election-level fields are held once.
    #[test]
    fn shared_parts_are_held_once_whatever_the_number_of_areas() {
        for areas in [1, 10, 2_000] {
            let rows: Vec<BallotStyleRow> =
                styles_sharing_contests(areas, 5).iter().map(row).collect();
            let styles = build(rows).unwrap();

            let first = &styles[0];
            for contest in &first.contests {
                // one handle per style, nothing else
                assert_eq!(Arc::strong_count(contest), areas);
            }
            assert_eq!(Arc::strong_count(&first.shared), areas);
            assert!(styles.iter().all(|style| {
                Arc::ptr_eq(&style.shared, &first.shared)
                    && style
                        .contests
                        .iter()
                        .zip(&first.contests)
                        .all(|(contest, first)| Arc::ptr_eq(contest, first))
            }));
        }
    }

    /// The rows of an area's elections may follow each other, and there may be
    /// more elections than a value is compared with.
    #[test]
    fn election_fields_are_held_once_when_many_elections_alternate() {
        let elections = 2 * MAX_COMPARED;
        let areas = styles_sharing_contests(5, 1);
        let mut builder = TallyBallotStylesBuilder::default();
        for area in &areas {
            for election in 0..elections {
                let style = BallotStyle {
                    election_id: format!("election-{election}"),
                    ..area.clone()
                };
                builder.push_row(row(&style)).unwrap();
            }
        }
        assert_eq!(builder.interner.shared_count(), elections);
    }

    /// Velvet's shared ballot styles built from the parts are the ones built
    /// from the whole styles, byte for byte.
    #[test]
    fn velvet_shared_styles_from_parts_match_the_whole_styles() {
        let styles = shared_and_differing_styles();
        let whole: SharedBallotStyles = styles.iter().collect();
        let tally = build(styles.iter().map(row).collect()).unwrap();
        let mut parts = SharedBallotStyles::new();
        for style in &tally {
            style.push_to(&mut parts);
        }
        assert_eq!(
            serde_json::to_vec(&parts).unwrap(),
            serde_json::to_vec(&whole).unwrap()
        );
    }

    #[test]
    fn a_style_on_its_own_is_unchanged() {
        let style = shared_and_differing_styles().remove(11);
        assert_eq!(
            TallyBallotStyle::from(style.clone()).to_ballot_style(),
            style
        );
    }

    /// Publishes `count` copies of `ballot_eml`, each for a new area.
    async fn publish(
        transaction: &Transaction<'_>,
        [tenant, event, election, publication]: [Uuid; 4],
        count: i32,
        ballot_eml: &str,
    ) {
        trusted_write(transaction).await.unwrap();
        transaction
            .execute(
                "WITH area AS (
                     INSERT INTO sequent_backend.area (id, tenant_id, election_event_id, name)
                     SELECT gen_random_uuid(), $1, $2, 'area' FROM generate_series(1, $5)
                     RETURNING id
                 )
                 INSERT INTO sequent_backend.ballot_style
                     (id, tenant_id, election_event_id, election_id, area_id,
                      ballot_publication_id, ballot_eml)
                 SELECT gen_random_uuid(), $1, $2, $3, id, $4, $6 FROM area",
                &[
                    &tenant,
                    &event,
                    &election,
                    &publication,
                    &count,
                    &ballot_eml,
                ],
            )
            .await
            .unwrap();
    }

    /// The published ballot styles are read a page at a time, and are those of
    /// the rows read at once, in their order. Equal contests are shared across
    /// pages. One that can't be read stops the tally.
    #[tokio::test]
    #[ignore = "requires the PostgreSQL server named by HASURA_DB__*"]
    async fn every_published_ballot_style_of_the_elections_is_read() {
        let mut client = hasura_test_pool().get().await.unwrap();
        let transaction = client.transaction().await.unwrap();
        let ids = [(); 4].map(|_| Uuid::new_v4());
        let [tenant, event, election, publication] = ids;
        trusted_write(&transaction).await.unwrap();
        for insert in [
            format!("tenant (id, slug) VALUES ('{tenant}', 'tenant-{tenant}')"),
            format!(
                "election_event (id, tenant_id, encryption_protocol)
                 VALUES ('{event}', '{tenant}', 'RSA256')"
            ),
            format!(
                "election (id, tenant_id, election_event_id)
                 VALUES ('{election}', '{tenant}', '{event}')"
            ),
            format!(
                "ballot_publication (id, tenant_id, election_event_id, is_generated, published_at)
                 VALUES ('{publication}', '{tenant}', '{event}', TRUE, now())"
            ),
        ] {
            transaction
                .execute(&format!("INSERT INTO sequent_backend.{insert}"), &[])
                .await
                .unwrap();
        }
        let styles = shared_and_differing_styles();
        let same_contests = serde_json::to_string(&styles[0]).unwrap();
        let another_contest = serde_json::to_string(&styles[4]).unwrap();
        publish(&transaction, ids, BALLOT_STYLES_PAGE_SIZE, &same_contests).await;
        publish(&transaction, ids, 1, &another_contest).await;
        publish(&transaction, ids, 1, &same_contests).await;
        let (tenant, event) = (tenant.to_string(), event.to_string());
        let elections = vec![election.to_string()];

        let read = load_tally_ballot_styles(&transaction, &tenant, &event, &elections)
            .await
            .unwrap();

        let rows = get_ballot_styles_by_elections(&transaction, &tenant, &event, &elections)
            .await
            .unwrap();
        assert_eq!(rows.len(), BALLOT_STYLES_PAGE_SIZE as usize + 2);
        let read_in_full: Vec<BallotStyle> =
            read.iter().map(|style| style.to_ballot_style()).collect();
        assert_eq!(read_in_full, reference_parse(&rows).unwrap());
        let renamed = &styles[4].contests[1];
        for style in &read {
            assert!(Arc::ptr_eq(&style.contests[0], &read[0].contests[0]));
            assert!(
                *style.contests[1] == *renamed
                    || Arc::ptr_eq(&style.contests[1], &read[0].contests[1])
            );
        }

        publish(&transaction, ids, 1, "{").await;
        let refused = load_tally_ballot_styles(&transaction, &tenant, &event, &elections).await;
        assert!(refused.is_err());
        transaction.rollback().await.unwrap();
    }
}
