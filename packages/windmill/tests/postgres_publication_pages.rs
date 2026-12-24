// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The signed-design check and the ballots answer an approval signs read a
//! publication a page at a time. Both must say exactly what they said when
//! they held every ballot style, over publications larger than a page.

#[path = "support/schema.rs"]
mod schema;
#[path = "support/whole_design_check.rs"]
mod whole_design_check;

use anyhow::anyhow;
use chrono::{DateTime, Duration, Utc};
use deadpool_postgres::Transaction;
use sequent_core::ballot::{BallotStyle, Enrollment, LockedDown};
use sequent_core::election_config::design::{
    ballot_design_digests_with_algorithm, BallotDesign, DesignDigestAlgorithm, DesignKeys,
};
use sequent_core::election_config::manifest::{
    ConfigurationRevision, Content, Manifest, ManifestFormat, Produced,
};
use sequent_core::serialization::deserialize_with_path::deserialize_str;
use serde_json::{json, Value};
use uuid::Uuid;
use windmill::postgres::ballot_publication::get_ballot_publication_by_id;
use windmill::postgres::ballot_style::get_publication_ballot_styles;
use windmill::services::ballot_styles::ballot_publication::get_ballot_publication_diff;
use windmill::services::ballot_styles::design_check::{
    check_publication_designs, coverage_problems, review_publication_designs,
};
use windmill::services::ballot_styles::runtime_baseline::{ApprovedDesignCheck, RuntimeBaseline};
use windmill::services::signing::actions::configuration::{
    canonical_text, configuration_subject, CHANGED, FIRST_VERSION, NO_CHANGES,
};

/// More than two pages.
const AREAS: usize = 150;

/// One stored ballot style.
#[derive(Clone)]
struct Stored {
    election: Uuid,
    area: Uuid,
    eml: Option<String>,
    deleted: bool,
}

struct Event<'t, 'c> {
    tx: &'t Transaction<'c>,
    tenant: Uuid,
    id: Uuid,
    elections: [Uuid; 2],
    areas: Vec<Uuid>,
}

impl<'t, 'c> Event<'t, 'c> {
    async fn new(tx: &'t Transaction<'c>) -> Self {
        let (tenant, id) = (Uuid::new_v4(), Uuid::new_v4());
        windmill::postgres::trusted_write(tx).await.unwrap();
        tx.execute(
            "INSERT INTO sequent_backend.tenant (id, slug) VALUES ($1, $2)",
            &[&tenant, &format!("pages-{tenant}")],
        )
        .await
        .unwrap();
        tx.execute("INSERT INTO sequent_backend.election_event (id, tenant_id, encryption_protocol, status) VALUES ($1, $2, 'RSA256', '{}'::jsonb)", &[&id, &tenant]).await.unwrap();
        let elections = [Uuid::new_v4(), Uuid::new_v4()];
        for (index, election) in elections.iter().enumerate() {
            tx.execute("INSERT INTO sequent_backend.election (id, tenant_id, election_event_id, external_id, status) VALUES ($1, $2, $3, $4, '{}'::jsonb)", &[election, &tenant, &id, &format!("post-{index}")]).await.unwrap();
        }
        let areas: Vec<Uuid> = (0..=AREAS).map(|_| Uuid::new_v4()).collect();
        for (index, area) in areas.iter().enumerate() {
            tx.execute("INSERT INTO sequent_backend.area (id, tenant_id, election_event_id, name) VALUES ($1, $2, $3, $4)", &[area, &tenant, &id, &format!("Area {index}")]).await.unwrap();
        }
        Self {
            tx,
            tenant,
            id,
            elections,
            areas,
        }
    }

    /// The ballot style of the area at `index`, as it was signed.
    fn style(&self, index: usize) -> BallotStyle {
        let mut style: BallotStyle = serde_json::from_value(json!({
            "id": Uuid::new_v4(),
            "tenant_id": self.tenant,
            "election_event_id": self.id,
            "election_id": self.elections[index % 2],
            "area_id": self.areas[index],
            "description": format!("The ballot of area {index}"),
            "public_key": {"public_key": "a-key", "is_demo": false},
            "contests": []
        }))
        .unwrap();
        style.election_event_presentation = Some(Default::default());
        style.election_presentation = Some(sequent_core::ballot::ElectionPresentation {
            voting_period_end: None,
            ..Default::default()
        });
        style
    }

    fn stored(&self, style: &BallotStyle) -> Stored {
        Stored {
            election: Uuid::parse_str(&style.election_id).unwrap(),
            area: Uuid::parse_str(&style.area_id).unwrap(),
            eml: Some(serde_json::to_string(style).unwrap()),
            deleted: false,
        }
    }

    /// A generated publication of these ballot styles, for one election or
    /// the whole event, published when `published` says when.
    async fn publish(
        &self,
        election: Option<Uuid>,
        styles: &[Stored],
        created: DateTime<Utc>,
        published: Option<DateTime<Utc>>,
    ) -> Uuid {
        let publication = Uuid::new_v4();
        let elections: Vec<Uuid> = election.map_or(self.elections.to_vec(), |id| vec![id]);
        self.tx.execute("INSERT INTO sequent_backend.ballot_publication (id, tenant_id, election_event_id, election_id, election_ids, is_generated, created_at, published_at) VALUES ($1, $2, $3, $4, $5, true, $6, $7)", &[&publication, &self.tenant, &self.id, &election, &elections, &created, &published]).await.unwrap();
        for style in styles {
            self.tx.execute("INSERT INTO sequent_backend.ballot_style (id, tenant_id, election_event_id, election_id, area_id, ballot_publication_id, ballot_eml, deleted_at) VALUES ($1, $2, $3, $4, $5, $6, $7, CASE WHEN $8 THEN now() END)", &[&Uuid::new_v4(), &self.tenant, &self.id, &style.election, &style.area, &publication, &style.eml, &style.deleted]).await.unwrap();
        }
        publication
    }

    async fn keys(&self) -> DesignKeys {
        let (tenant, event) = (self.tenant.to_string(), self.id.to_string());
        DesignKeys::of_entities(
            &windmill::postgres::area::get_event_areas(self.tx, &tenant, &event)
                .await
                .unwrap(),
            &windmill::postgres::election::get_elections(self.tx, &tenant, &event)
                .await
                .unwrap(),
            &[],
            &[],
        )
        .unwrap()
    }

    /// Records the event as imported from a signed package that approves the
    /// designs of `styles`.
    async fn sign(&self, styles: &[BallotStyle], algorithm: DesignDigestAlgorithm) -> Content {
        let designs = ballot_design_digests_with_algorithm(styles, &self.keys().await, algorithm)
            .unwrap()
            .into_iter()
            .map(|design| BallotDesign {
                area: design.area,
                election: design.election,
                sha256: design.sha256,
                version: 1,
            })
            .collect();
        let content = Content {
            files: vec![],
            ballot_design_digest_algorithm: algorithm,
            ballot_designs: designs,
            reports: vec![],
            companion_events: Vec::new(),
        };
        let manifest = Manifest {
            format: ManifestFormat::V1,
            configuration: ConfigurationRevision {
                external_id: "approved".into(),
                name: "Approved configuration".into(),
                revision: 1,
                previous: None,
            },
            content_sha256: content.sha256().unwrap(),
            content: content.clone(),
            approvals: vec![],
            produced: Produced {
                at: "2026-10-14T10:00:00Z".into(),
                custodian: "Fixture custodian".into(),
                key_label: "fixture".into(),
                producer: Default::default(),
            },
            revocation_lists: vec![],
            signing: None,
        };
        let approvers = json!([{"subject":"CN=Fixture approver", "issuer":"CN=Fixture CA", "serial":"01", "fingerprint_sha256":"11".repeat(32)}]);
        let hash =
            sequent_core::election_config::manifest::sha256_hex(&manifest.to_bytes().unwrap());
        self.tx.execute("INSERT INTO sequent_backend.configuration_package (tenant_id, election_event_id, external_id, revision, manifest_sha256, manifest, signer_subject, signer_serial, signer_fingerprint, approvers) VALUES ($1, $2, 'approved', 1, $3, $4, 'CN=Fixture signer', '02', $5, $6)", &[&self.tenant, &self.id, &hash, &serde_json::to_value(&manifest).unwrap(), &"22".repeat(32), &approvers]).await.unwrap();
        content
    }

    /// The styles of a publication as the checks used to load them, and how
    /// many had no EML.
    async fn whole(
        &self,
        publication: Uuid,
        deleted_too: bool,
    ) -> anyhow::Result<(Vec<BallotStyle>, usize)> {
        let mut rows: Vec<_> = get_publication_ballot_styles(
            self.tx,
            &self.tenant.to_string(),
            &self.id.to_string(),
            &publication.to_string(),
            None,
        )
        .await?
        .into_iter()
        .filter(|row| deleted_too || row.deleted_at.is_none())
        .collect();
        // That query leaves the order of two styles of one area open; the
        // paged read takes them in id order.
        for area in rows.chunk_by_mut(|one, next| {
            (&one.election_id, &one.area_id) == (&next.election_id, &next.area_id)
        }) {
            area.sort_by(|one, next| one.id.cmp(&next.id));
        }
        let unreadable = rows.iter().filter(|row| row.ballot_eml.is_none()).count();
        let styles = rows
            .into_iter()
            .filter_map(|row| row.ballot_eml)
            .map(|eml| deserialize_str::<BallotStyle>(&eml).map_err(|error| anyhow!("{error}")))
            .collect::<anyhow::Result<Vec<_>>>()?;
        Ok((styles, unreadable))
    }

    /// Compares the design check and the review of a publication with what
    /// holding every style says; returns the refusals, or the error.
    async fn compare_designs(
        &self,
        case: &str,
        publication: Uuid,
        content: &Content,
    ) -> Result<Vec<String>, String> {
        let (tenant, event) = (self.tenant.to_string(), self.id.to_string());
        let id = publication.to_string();
        let checked = check_publication_designs(self.tx, &tenant, &event, &id).await;
        let review = review_publication_designs(self.tx, &tenant, &event, &id).await;
        let expected = match self.whole(publication, true).await {
            Ok((styles, unreadable)) => whole_design_check::check_approved_designs(
                &styles,
                &self.keys().await,
                content.ballot_design_digest_algorithm,
                &content.ballot_designs,
            )
            .map(|check| (check, unreadable))
            .map_err(|problem| problem.message),
            Err(error) => Err(error.to_string()),
        };
        match (checked, expected) {
            (Ok(checked), Ok((whole, unreadable))) => {
                let checked = checked.expect("a signed configuration");
                assert_eq!(checked.digests, whole.digests, "{case}");
                assert_eq!(checked.mismatches, whole.mismatches, "{case}");
                assert_eq!(checked.restored, whole.restored, "{case}");
                assert_eq!(checked.unreadable_styles, unreadable, "{case}");

                let review = review.unwrap();
                let signed = review.signed.expect("a signed configuration");
                let problems: Vec<String> = whole
                    .mismatches
                    .iter()
                    .map(ToString::to_string)
                    .chain(coverage_problems(
                        &checked.expected,
                        &whole.digests,
                        unreadable,
                        &checked.posts_without_design,
                    ))
                    .collect();
                assert_eq!(signed.mismatches, problems, "{case}");
                assert_eq!(signed.approved, problems.is_empty(), "{case}");
                assert_eq!(signed.restored, whole.restored, "{case}");
                let (live, _) = self.whole(publication, false).await.unwrap();
                let official = !live.is_empty()
                    && live
                        .iter()
                        .all(|style| style.public_key.as_ref().is_some_and(|key| !key.is_demo));
                assert_eq!(review.official_keys, official, "{case}");
                Ok(problems)
            }
            (Err(error), Err(expected)) => {
                assert_eq!(error.to_string(), expected, "{case}");
                assert_eq!(review.unwrap_err().to_string(), expected, "{case}");
                Err(expected)
            }
            (checked, expected) => panic!("{case}: {checked:?} is not {expected:?}"),
        }
    }
}

#[tokio::test]
async fn the_paged_design_check_says_what_holding_every_ballot_said() {
    let mut db = schema::pool().await.get().await.unwrap();
    for algorithm in [DesignDigestAlgorithm::V1, DesignDigestAlgorithm::V2] {
        let tx = db.transaction().await.unwrap();
        let event = Event::new(&tx).await;
        let signed: Vec<BallotStyle> = (0..AREAS).map(|index| event.style(index)).collect();
        let content = event.sign(&signed, algorithm).await;
        let as_signed: Vec<Stored> = signed.iter().map(|style| event.stored(style)).collect();
        let scheduled: Vec<Stored> = signed
            .iter()
            .cloned()
            .map(|mut style| {
                let presentation = style.election_event_presentation.as_mut().unwrap();
                presentation.enrollment = Some(Enrollment::ENABLED);
                presentation.locked_down = Some(LockedDown::LOCKED_DOWN);
                event.stored(&style)
            })
            .collect();
        // The last ballot read: the highest area of the higher election.
        let last = (0..AREAS)
            .max_by_key(|index| (as_signed[*index].election, as_signed[*index].area))
            .unwrap();
        let edit = |stored: &Stored| {
            let mut value: Value = serde_json::from_str(stored.eml.as_deref().unwrap()).unwrap();
            value["description"] = json!("Edited after signing");
            Stored {
                eml: Some(value.to_string()),
                ..stored.clone()
            }
        };
        let demo = |stored: &Stored| {
            let mut value: Value = serde_json::from_str(stored.eml.as_deref().unwrap()).unwrap();
            value["public_key"]["is_demo"] = json!(true);
            Stored {
                eml: Some(value.to_string()),
                ..stored.clone()
            }
        };
        let with = |styles: &[Stored], index: usize, style: Stored| {
            let mut styles = styles.to_vec();
            styles[index] = style;
            styles
        };
        let without = |styles: &[Stored], index: usize| {
            let mut styles = styles.to_vec();
            styles.remove(index);
            styles
        };
        let and = |styles: &[Stored], more: Stored| {
            let mut styles = styles.to_vec();
            styles.push(more);
            styles
        };
        let extra = event.stored(&event.style(AREAS));
        let unknown_area = {
            let mut style = event.style(0);
            style.area_id = Uuid::new_v4().to_string();
            Stored {
                eml: Some(serde_json::to_string(&style).unwrap()),
                ..as_signed[0].clone()
            }
        };
        let no_eml = Stored {
            eml: None,
            ..as_signed[last].clone()
        };
        let not_json = Stored {
            eml: Some("not json".into()),
            ..as_signed[last].clone()
        };
        let not_a_style = Stored {
            eml: Some(json!({"id": "x"}).to_string()),
            ..as_signed[last].clone()
        };
        let deleted = Stored {
            deleted: true,
            ..demo(&as_signed[last])
        };

        // Each case, and the problem it is refused for (none when accepted).
        let cases = [
            ("as signed", as_signed.clone(), None),
            ("scheduled changes", scheduled.clone(), None),
            (
                "edited on the last page",
                with(&as_signed, last, edit(&as_signed[last])),
                Some("not the approved design"),
            ),
            (
                "scheduled, and one edited on the last page",
                with(&scheduled, last, edit(&scheduled[last])),
                Some("not the approved design"),
            ),
            (
                "scheduled, but the last not",
                with(&scheduled, last, as_signed[last].clone()),
                None,
            ),
            (
                "one missing",
                without(&as_signed, last),
                Some("is not in this publication"),
            ),
            (
                "one extra",
                and(&as_signed, extra),
                Some("not in the signed configuration"),
            ),
            (
                "one twice",
                and(&as_signed, as_signed[last].clone()),
                Some("more than one ballot for"),
            ),
            (
                "one twice, the copy edited",
                and(&as_signed, edit(&as_signed[last])),
                Some("not the approved design"),
            ),
            (
                "one without EML",
                with(&as_signed, last, no_eml),
                Some("have no EML"),
            ),
            (
                "one with a demo key",
                with(&as_signed, last, demo(&as_signed[last])),
                None,
            ),
            ("one soft-deleted", with(&as_signed, last, deleted), None),
            ("no ballots", Vec::new(), Some("has no ballots")),
        ];
        let now = Utc::now();
        for (case, styles, refusal) in cases {
            let publication = event.publish(None, &styles, now, None).await;
            let problems = event
                .compare_designs(case, publication, &content)
                .await
                .unwrap();
            match refusal {
                None if case.contains("demo") || case.contains("deleted") => {}
                None => assert!(problems.is_empty(), "{case}: {problems:?}"),
                Some(refusal) => assert!(
                    problems.iter().any(|problem| problem.contains(refusal)),
                    "{case}: {problems:?}"
                ),
            }
        }
        // A ballot that can't be read is the error, even after one whose
        // design has no digest.
        for (case, styles, unknown) in [
            ("not JSON", with(&as_signed, last, not_json.clone()), false),
            (
                "not a ballot style",
                with(&as_signed, last, not_a_style),
                false,
            ),
            (
                "an unknown area",
                and(&as_signed, unknown_area.clone()),
                true,
            ),
            (
                "an unknown area, then one that is not JSON",
                and(&with(&as_signed, last, not_json), unknown_area),
                false,
            ),
        ] {
            let publication = event.publish(None, &styles, now, None).await;
            let error = event
                .compare_designs(case, publication, &content)
                .await
                .unwrap_err();
            assert_eq!(error.contains("has no name"), unknown, "{case}: {error}");
        }
        // A publication that isn't there.
        let missing = Uuid::new_v4().to_string();
        let error = check_publication_designs(
            &tx,
            &event.tenant.to_string(),
            &event.id.to_string(),
            &missing,
        )
        .await
        .unwrap_err();
        assert_eq!(
            error.to_string(),
            format!("Can't find ballot publication {missing}")
        );
        tx.rollback().await.unwrap();
    }
}

/// What the ballots did, from the whole diff, as approvals signed it before.
fn whole_ballots_change(diff: &Value) -> &'static str {
    let current = diff.pointer("/current/ballot_styles").map(canonical_text);
    match diff.get("previous") {
        None | Some(Value::Null) => FIRST_VERSION,
        Some(previous) if previous.get("ballot_styles").map(canonical_text) == current => {
            NO_CHANGES
        }
        Some(_) => CHANGED,
    }
}

#[tokio::test]
async fn the_signed_ballots_answer_is_the_one_the_whole_diff_gives() {
    let mut db = schema::pool().await.get().await.unwrap();
    let tx = db.transaction().await.unwrap();
    let event = Event::new(&tx).await;
    let base: Vec<Stored> = (0..AREAS)
        .map(|index| event.stored(&event.style(index)))
        .collect();
    let last = (0..AREAS)
        .max_by_key(|index| (base[*index].election, base[*index].area))
        .unwrap();
    let last_election = base[last].election;
    let first_election = *event
        .elections
        .iter()
        .find(|election| **election != last_election)
        .unwrap();
    let with_eml = |eml: Option<String>| {
        let mut styles = base.clone();
        styles[last].eml = eml;
        styles
    };
    let last_value: Value = serde_json::from_str(base[last].eml.as_deref().unwrap()).unwrap();
    // The same JSON with its keys in another order and other spacing.
    let respelled = {
        let fields: Vec<String> = last_value
            .as_object()
            .unwrap()
            .iter()
            .rev()
            .map(|(key, value)| format!("{} : {value}", json!(key)))
            .collect();
        format!("{{ {} }}", fields.join(" , "))
    };
    let edited = {
        let mut value = last_value;
        value["description"] = json!("Another\nballot");
        value.to_string()
    };
    let mut missing = base.clone();
    missing.remove(last);
    let mut extra = base.clone();
    extra.push(event.stored(&event.style(AREAS)));
    let mut twice = base.clone();
    twice.push(base[last].clone());

    let mut at = Utc::now() - Duration::days(30);
    let mut answers = Vec::new();
    // Each new publication after the one before it, which it replaces.
    let cases = [
        ("first", None, base.clone(), FIRST_VERSION),
        ("same", None, base.clone(), NO_CHANGES),
        ("respelled", None, with_eml(Some(respelled)), NO_CHANGES),
        ("edited", None, with_eml(Some(edited.clone())), CHANGED),
        ("edited back", None, base.clone(), CHANGED),
        ("one missing", None, missing.clone(), CHANGED),
        ("one without EML", None, with_eml(None), NO_CHANGES),
        (
            "one not JSON",
            None,
            with_eml(Some("not json".into())),
            NO_CHANGES,
        ),
        ("one extra", None, extra, CHANGED),
        ("one twice", None, twice.clone(), CHANGED),
        ("one twice again", None, twice, NO_CHANGES),
        ("none", None, Vec::new(), CHANGED),
        ("none again", None, Vec::new(), NO_CHANGES),
        ("whole again", None, base.clone(), CHANGED),
        // Only the election's own ballots of the event's publication count.
        (
            "the other election",
            Some(first_election),
            base.iter()
                .filter(|style| style.election == first_election)
                .cloned()
                .collect(),
            NO_CHANGES,
        ),
        (
            "the election edited",
            Some(last_election),
            with_eml(Some(edited))
                .into_iter()
                .filter(|style| style.election == last_election)
                .collect(),
            CHANGED,
        ),
    ];
    for (case, election, styles, expected) in cases {
        at += Duration::hours(2);
        let publication = event
            .publish(election, &styles, at, Some(at + Duration::hours(1)))
            .await;
        let (tenant, id) = (event.tenant.to_string(), event.id.to_string());
        let row = get_ballot_publication_by_id(&tx, &tenant, &id, &publication.to_string())
            .await
            .unwrap()
            .unwrap();
        let subject = configuration_subject(&tx, event.tenant, event.id, &row)
            .await
            .unwrap();
        let diff = get_ballot_publication_diff(&tx, tenant, id, publication.to_string(), None)
            .await
            .unwrap();
        let whole = whole_ballots_change(&serde_json::to_value(diff).unwrap());
        assert_eq!(subject.ballots_and_contests, whole, "{case}");
        assert_eq!(whole, expected, "{case}");
        answers.push(whole);
    }
    assert_eq!(answers.len(), 16);
    tx.rollback().await.unwrap();
}
