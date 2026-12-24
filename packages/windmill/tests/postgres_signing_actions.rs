// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! What the protected actions the existing routes start sign, and when they
//! wait: with the rule off every route runs as today; with it on the gate
//! refuses what can't happen now (a change the Post doesn't allow, reopening
//! voting closed under signatures, initializing without a publication, an
//! ambiguous Post)
//! and otherwise starts the request for what it will do. A new publication,
//! another registry match or a rejection cancels what waits. The effects
//! check what was signed before they act. Scheduled dates leave opening and
//! closing that need signatures to people.
//!
//! Each test commits its own tenant. Labels and numbers come from the two
//! configurations each test runs under.

#![recursion_limit = "256"]

#[path = "support/schema.rs"]
mod schema;
#[path = "support/signing.rs"]
mod signing;
#[path = "support/signing_actions.rs"]
mod signing_actions;

use async_trait::async_trait;
use deadpool_postgres::Transaction;
use electoral_log::messages::newtypes::SigningStatementKind;
use sequent_core::ballot::{VotingStatus, VotingStatusChannel};
use sequent_core::signing::{CancelReason, RequesterSigning, SigningAction, SigningRequestStatus};
use sequent_core::signing::{SigningRequirement, SigningRule};
use sequent_core::types::permissions::Permissions;
use serde_json::{json, Value};
use signing::*;
use signing_actions::*;
use std::sync::Mutex;
use uuid::Uuid;
use windmill::postgres::signing::{
    get_signing_rule, upsert_signing_rule, SigningApprovalRow, SigningRequestRow,
};
use windmill::services::ballot_styles::ballot_publication::{
    update_publish_ballot, BallotPublicationValidationError,
};
use windmill::services::scheduled_outcome::{rule_snapshot, PublicationLifecycle};
use windmill::services::signing::actions::configuration::{
    cancel_for_new_publication, cancel_unpublishable_requests, gate_publication,
    publication_digest, publish, NO_CHANGES,
};
use windmill::services::signing::actions::design::{design_publish, gate_design_publication};
use windmill::services::signing::actions::initialize::{create_report_tally, gate_tally_creation};
use windmill::services::signing::actions::voter::{
    approve, cancel_for_rejection, gate_voter_approval, gate_voter_decision, VoterApprover,
    VoterDecision,
};
use windmill::services::signing::actions::voting::scheduled_change_needs_signatures;
use windmill::services::signing::actions::{
    executors, run_dispatched, EffectProgress, EffectRefused, NoSeal, RunOutcome,
    SignedActionEffects,
};
use windmill::services::signing::guard::{GuardOutcome, GuardRequest, RequestScope};
use windmill::services::signing::log::{stage, Actor, LogScope, LogStep, SystemOutcome};
use windmill::services::signing::requests::{
    can_sign, cancel_request, export_requests, ExportFilter,
};
use windmill::services::signing::{InvalidReason, SigningCaller, SigningError, SigningResult};

/// Two configurations: a Post label and how many sign.
const PRESETS: [(&str, u16); 2] = [("madrid-pe", 2), ("faculty-of-science", 3)];

fn invalid<T: std::fmt::Debug>(result: SigningResult<T>) -> InvalidReason {
    match result {
        Err(SigningError::Invalid { reason, .. }) => reason,
        other => panic!("expected an invalid input, got {other:?}"),
    }
}

fn refused_code(result: anyhow::Result<serde_json::Value>) -> String {
    match result {
        Err(error) => error
            .downcast_ref::<EffectRefused>()
            .unwrap_or_else(|| panic!("expected a refusal, got {error:#}"))
            .code
            .clone(),
        Ok(value) => panic!("expected a refusal, got {value}"),
    }
}

async fn request_count(w: &World) -> i64 {
    w.pool
        .get()
        .await
        .unwrap()
        .query_one(
            "SELECT count(*) FROM sequent_backend.signing_request
             WHERE tenant_id = $1 AND election_event_id = $2",
            &[&w.tenant, &w.event],
        )
        .await
        .unwrap()
        .get(0)
}

async fn tally_gate(
    w: &World,
    who: &SigningCaller,
    tally_type: &str,
    elections: Vec<String>,
    configuration: bool,
) -> SigningResult<GuardOutcome> {
    let mut client = w.pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let outcome = gate_tally_creation(
        &tx,
        who,
        &w.tenant.to_string(),
        &w.event.to_string(),
        &elections,
        tally_type,
        configuration,
        None,
    )
    .await;
    tx.commit().await.unwrap();
    outcome
}

async fn publication_gate(w: &World, who: &SigningCaller, id: &str) -> SigningResult<GuardOutcome> {
    let mut client = w.pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let outcome = gate_publication(&tx, who, &w.tenant.to_string(), &w.event.to_string(), id).await;
    tx.commit().await.unwrap();
    outcome
}

// Without the optional local runtime, a durable scope must block the *direct*
// tally route, even when the event rule is off. Substitute only the optional
// schema boundary, in this transaction in the test binary's private database.
#[cfg(not(feature = "comelec-demo-direct-hsm"))]
#[tokio::test]
async fn persisted_post_without_runtime_never_proceeds_or_presses_other_posts_into_hsm() {
    use windmill::services::signing::operational_device::installed_profile;
    use windmill::services::signing::operational_policy::{signing_mode, OperationalSigningMode};

    let w = world_in(schema::isolated_pool().await, "scope-no-runtime").await;
    let who = caller("operator", &[], &[]);
    let other = Uuid::new_v4();
    let t = w.tenant.to_string();
    let e = w.event.to_string();
    let publication = Uuid::new_v4();
    let installation = Uuid::new_v4();
    let mut client = w.pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    // Same exclusive lock used by installation; the fixture DDL is rolled back.
    tx.query_one(
        "SELECT pg_advisory_xact_lock(hashtextextended('operational-signing-policy:deployment',0))",
        &[],
    )
    .await
    .unwrap();
    tx.batch_execute(&format!(
        "CREATE FUNCTION sequent_backend.operational_signing_local_initialize_scope(uuid,uuid)
         RETURNS TABLE(post_id uuid, publication_id uuid, installation_id uuid)
         LANGUAGE sql STABLE AS $$ SELECT '{post}'::uuid, '{publication}'::uuid,
         '{installation}'::uuid WHERE $1='{t}'::uuid AND $2='{e}'::uuid $$",
        post = w.post
    ))
    .await
    .unwrap();
    assert_eq!(
        signing_mode(&tx, w.tenant).await.unwrap(),
        OperationalSigningMode::LegacyP12
    );
    for selected in [
        vec![w.post.to_string()],
        vec![],
        vec![other.to_string(), w.post.to_string()],
    ] {
        assert!(gate_tally_creation(
            &tx,
            &who,
            &t,
            &e,
            &selected,
            "INITIALIZATION_REPORT",
            false,
            None
        )
        .await
        .is_err());
    }
    let country = [w.area.to_string()];
    let only = [w.post.to_string()];
    let filtered = gate_tally_creation(
        &tx,
        &who,
        &t,
        &e,
        &only,
        "INITIALIZATION_REPORT",
        false,
        Some(&country),
    )
    .await
    .unwrap_err();
    assert!(filtered.to_string().contains("without a country filter"));
    assert_eq!(
        installed_profile(&tx, w.tenant, w.event, SigningAction::InitializeVoting)
            .await
            .unwrap(),
        None
    );
    for (event, posts, kind) in [
        (e.clone(), vec![other.to_string()], "INITIALIZATION_REPORT"),
        (
            Uuid::new_v4().to_string(),
            vec![w.post.to_string()],
            "INITIALIZATION_REPORT",
        ),
        (e, vec![w.post.to_string()], "ELECTORAL_RESULTS"),
    ] {
        assert_eq!(
            gate_tally_creation(&tx, &who, &t, &event, &posts, kind, false, None)
                .await
                .unwrap(),
            GuardOutcome::Proceed
        );
    }
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn with_the_rules_off_every_action_runs_as_today() {
    let w = world("rules-off").await;
    let who = starter(&w);
    for status in [VotingStatus::OPEN, VotingStatus::CLOSED] {
        let outcome = status_gate(&w, &who, status, Some(vec![VotingStatusChannel::ONLINE])).await;
        assert_eq!(outcome.unwrap(), GuardOutcome::Proceed);
    }
    let post = vec![w.post.to_string()];
    assert_eq!(
        tally_gate(&w, &who, "INITIALIZATION_REPORT", post, false)
            .await
            .unwrap(),
        GuardOutcome::Proceed
    );
    assert_eq!(
        publication_gate(&w, &who, &Uuid::new_v4().to_string())
            .await
            .unwrap(),
        GuardOutcome::Proceed
    );
    let mut client = w.pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    // A reviewer without a Post label is not limited to Posts, so the rule
    // being off lets the route run as it always did.
    let reviewer = caller("reviewer", &[Permissions::APPLICATION_WRITE], &[]);
    let voter = gate_voter_approval(
        &tx,
        &tx,
        &reviewer,
        &w.tenant.to_string(),
        &w.event.to_string(),
        "not-a-uuid",
        "registry-user",
    )
    .await;
    assert_eq!(voter.unwrap(), GuardOutcome::Proceed);
    // One limited to a Post is refused an application it can't see, the rule
    // on or off.
    let post_reviewer = caller("ofov", &[Permissions::APPLICATION_WRITE], &[&w.label]);
    let refused = gate_voter_approval(
        &tx,
        &tx,
        &post_reviewer,
        &w.tenant.to_string(),
        &w.event.to_string(),
        "not-a-uuid",
        "registry-user",
    )
    .await;
    assert!(matches!(refused, Err(SigningError::Forbidden(_))));
    // Ids that are not UUIDs fail in the route as they always did.
    let malformed = gate_publication(&tx, &who, "tenant", "event", "publication").await;
    assert_eq!(malformed.unwrap(), GuardOutcome::Proceed);
    tx.commit().await.unwrap();
    assert_eq!(request_count(&w).await, 0);
}

#[tokio::test]
async fn opening_and_closing_sign_their_channels_and_each_one_s_status_before() {
    for (label, required) in PRESETS {
        let w = world(label).await;
        w.do_not_seal().await;
        let who = starter(&w);
        w.rule(
            SigningAction::OpenVoting,
            required,
            RequesterSigning::NotAllowed,
            Some(60),
        )
        .await;
        w.rule(
            SigningAction::CloseVoting,
            required,
            RequesterSigning::NotAllowed,
            Some(60),
        )
        .await;
        w.execute(
            "UPDATE sequent_backend.election_event
             SET voting_channels = '{\"online\": true, \"kiosk\": true}' WHERE id = $1",
            &[&w.event],
        )
        .await;
        set_post_status(
            &w,
            json!({"voting_status": "NOT_STARTED", "kiosk_voting_status": "PAUSED"}),
        )
        .await;

        // Without channels, the event's enabled channels open.
        let open = waiting_id(status_gate(&w, &who, VotingStatus::OPEN, None).await);
        let request = w.request(open).await;
        assert_eq!(
            request.subject,
            json!({"channels": ["KIOSK", "ONLINE"], "from": ["KIOSK=PAUSED", "ONLINE=NOT_STARTED"]})
        );
        assert_eq!(request.election_id, Some(w.post));
        assert_eq!(request.required, i32::from(required));
        assert_eq!(request.permission_label.as_deref(), Some(label));
        // Asking again answers the same request.
        assert_eq!(
            waiting_id(status_gate(&w, &who, VotingStatus::OPEN, None).await),
            open
        );
        // Closing a channel that never started can't happen.
        assert_eq!(
            invalid(
                status_gate(
                    &w,
                    &who,
                    VotingStatus::CLOSED,
                    Some(vec![VotingStatusChannel::ONLINE])
                )
                .await
            ),
            InvalidReason::Transition
        );
        let close = waiting_id(
            status_gate(
                &w,
                &who,
                VotingStatus::CLOSED,
                Some(vec![VotingStatusChannel::KIOSK]),
            )
            .await,
        );
        assert_eq!(
            w.request(close).await.subject,
            json!({"channels": ["KIOSK"], "from": ["KIOSK=PAUSED"]})
        );
        // Pausing is not protected.
        assert_eq!(
            status_gate(&w, &who, VotingStatus::PAUSED, None)
                .await
                .unwrap(),
            GuardOutcome::Proceed
        );
        // Someone outside the Post can't start it.
        let outsider = caller(
            "outsider",
            &[Permissions::ELECTION_STATE_WRITE],
            &["other-post"],
        );
        assert!(matches!(
            status_gate(
                &w,
                &outsider,
                VotingStatus::OPEN,
                Some(vec![VotingStatusChannel::ONLINE])
            )
            .await,
            Err(SigningError::Forbidden(_))
        ));
    }
}

#[tokio::test]
async fn opening_waits_for_a_required_initialization_report() {
    let w = world("init-required").await;
    w.rule(
        SigningAction::OpenVoting,
        1,
        RequesterSigning::NotAllowed,
        Some(60),
    )
    .await;
    w.execute(
        "UPDATE sequent_backend.election
         SET presentation = presentation || '{\"initialization_report_policy\": \"required\"}'
         WHERE id = $1",
        &[&w.post],
    )
    .await;
    assert_eq!(
        invalid(
            status_gate(
                &w,
                &starter(&w),
                VotingStatus::OPEN,
                Some(vec![VotingStatusChannel::ONLINE])
            )
            .await
        ),
        InvalidReason::Transition
    );
}

#[tokio::test]
async fn while_closing_needs_signatures_voting_closed_under_signatures_is_not_reopened() {
    let w = world("closed-post").await;
    w.do_not_seal().await;
    let who = starter(&w);
    set_post_status(&w, json!({"voting_status": "CLOSED"})).await;
    let reopen = || {
        status_gate(
            &w,
            &who,
            VotingStatus::OPEN,
            Some(vec![VotingStatusChannel::ONLINE]),
        )
    };
    // Opening needs no signatures and closing neither: reopening runs.
    assert_eq!(reopen().await.unwrap(), GuardOutcome::Proceed);
    w.rule(
        SigningAction::CloseVoting,
        2,
        RequesterSigning::NotAllowed,
        Some(60),
    )
    .await;
    match reopen().await {
        Err(SigningError::Invalid { reason, message }) => {
            assert_eq!(reason, InvalidReason::ClosedUnderSignatures);
            // The wire value the portal reads in `extensions.reason`.
            assert_eq!(
                serde_json::to_value(reason).unwrap(),
                json!("closed-under-signatures")
            );
            assert_eq!(
                message,
                "The ONLINE channel was closed under signatures: it can't be reopened through signing."
            );
        }
        other => panic!("expected an invalid input, got {other:?}"),
    }
    assert_eq!(request_count(&w).await, 0);
}

/// Inserts a ballot publication of the world's event with one style.
async fn publication(w: &World, published: bool, generated: bool, election: Option<Uuid>) -> Uuid {
    let id = Uuid::new_v4();
    publication_fixture_write(
        w,
        "INSERT INTO sequent_backend.ballot_publication
             (id, tenant_id, election_event_id, is_generated, election_ids, election_id,
              published_at, created_at)
         VALUES ($1, $2, $3, $4, ARRAY[$5::uuid], $6,
                 CASE WHEN $7 THEN now() - interval '1 hour' END,
                 now() - CASE WHEN $7 THEN interval '2 hours' ELSE interval '0' END)",
        &[
            &id, &w.tenant, &w.event, &generated, &w.post, &election, &published,
        ],
    )
    .await;
    publication_fixture_write(
        w,
        "INSERT INTO sequent_backend.ballot_style
             (id, tenant_id, election_event_id, election_id, area_id, ballot_publication_id, status)
         VALUES ($1, $2, $3, $4, $5, $6, 'generated')",
        &[&Uuid::new_v4(), &w.tenant, &w.event, &w.post, &w.area, &id],
    )
    .await;
    id
}

#[tokio::test]
async fn initializing_a_post_signs_its_published_publication() {
    let w = world("init-post").await;
    let who = caller("sbei-chair", &[Permissions::ADMIN_CEREMONY], &[&w.label]);
    w.rule(
        SigningAction::InitializeVoting,
        2,
        RequesterSigning::Allowed,
        Some(60),
    )
    .await;
    let post = vec![w.post.to_string()];
    assert_eq!(
        invalid(tally_gate(&w, &who, "INITIALIZATION_REPORT", post.clone(), false).await),
        InvalidReason::NoPublication
    );
    let published = publication(&w, true, true, None).await;
    let id = waiting_id(tally_gate(&w, &who, "INITIALIZATION_REPORT", post.clone(), false).await);
    assert_eq!(
        w.request(id).await.subject,
        json!({ "publication_id": published.to_string() })
    );
    assert_eq!(
        tally_gate(&w, &who, "ELECTORAL_RESULTS", post.clone(), false)
            .await
            .unwrap(),
        GuardOutcome::Proceed
    );
    assert_eq!(
        invalid(
            tally_gate(
                &w,
                &who,
                "INITIALIZATION_REPORT",
                vec![w.post.to_string(), Uuid::new_v4().to_string()],
                false
            )
            .await
        ),
        InvalidReason::Input
    );
    assert_eq!(
        invalid(tally_gate(&w, &who, "INITIALIZATION_REPORT", post, true).await),
        InvalidReason::Input
    );
}

#[tokio::test]
async fn a_configuration_version_signs_what_publishing_writes() {
    for (label, required) in PRESETS {
        let w = world(label).await;
        let who = caller("configuration-manager", &[Permissions::PUBLISH_WRITE], &[]);
        w.rule(
            SigningAction::ApproveConfiguration,
            required,
            RequesterSigning::Allowed,
            None,
        )
        .await;
        publication(&w, true, true, None).await;
        // A published publication soft-deleted later still counts as a version.
        let deleted = publication(&w, true, true, None).await;
        w.execute(
            "UPDATE sequent_backend.ballot_publication SET deleted_at = now() WHERE id = $1",
            &[&deleted],
        )
        .await;
        let current = publication(&w, false, true, None).await;
        // The event is locked down: that doesn't change what publishing needs.
        w.execute(
            "UPDATE sequent_backend.election_event
             SET presentation = '{\"locked_down\": \"LOCKED_DOWN\"}' WHERE id = $1 AND set_config('sequent.trusted_write', 'on', true) = 'on'",
            &[&w.event],
        )
        .await;

        let id = waiting_id(publication_gate(&w, &who, &current.to_string()).await);
        let request = w.request(id).await;
        assert_eq!(request.election_id, None);
        // Two versions were published (one deleted later): this publishes the third.
        assert_eq!(request.config_revision.as_deref(), Some("3"));
        let mut client = w.pool.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        let digest = publication_digest(&tx, w.tenant, w.event, current)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        assert_eq!(
            request.subject,
            json!({
                "ballot_publication_id": current.to_string(),
                "digest": digest,
                // Saved without a change log: what it needs now only.
                "signing_rules": [format!("approve-configuration={required}")],
                "scheduled_events": 0,
                "ballots_and_contests": NO_CHANGES,
                // Nothing configured: the default policies and rules, no schedule.
                "policies": {"initialization_scope": "post", "unsigned_scheduled_close": "refuse"},
                "open_voting": rule_snapshot(&SigningRule::default_for(SigningAction::OpenVoting)),
                "close_voting": rule_snapshot(&SigningRule::default_for(SigningAction::CloseVoting)),
                "schedule": [],
                // The Post enables the default channel.
                "post_channels": { w.post.to_string(): ["ONLINE"] },
                "initialization_report_policies": { w.post.to_string(): "not-required" },
                // The fixture publication contains one country for this Post.
                "initialization_countries": { w.post.to_string(): [w.area.to_string()] },
            })
        );

        // What publishing writes changes: the effect refuses before acting.
        w.execute(
            "UPDATE sequent_backend.ballot_style SET status = 'regenerated'
             WHERE ballot_publication_id = $1",
            &[&current],
        )
        .await;
        let tx = client.transaction().await.unwrap();
        let progress = EffectProgress::default();
        assert_eq!(
            refused_code(publish(&tx, &request, &progress).await),
            "payload-changed"
        );
        assert!(!progress.reached_outside());
        tx.rollback().await.unwrap();

        // An unpublishable publication can't wait for signatures.
        let draft = publication(&w, false, false, None).await;
        assert_eq!(
            invalid(publication_gate(&w, &who, &draft.to_string()).await),
            InvalidReason::Transition
        );
    }
}

/// Saves `action`'s rule (`None`: off) and logs the change as the rule
/// drawer's save does: the rule before and after.
async fn save_rule(w: &World, action: SigningAction, signatures: Option<u16>) {
    let mut client = w.pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let current = get_signing_rule(&tx, w.tenant, w.event, action)
        .await
        .unwrap();
    let old = current
        .as_ref()
        .map(|row| row.rule.clone())
        .unwrap_or_else(|| SigningRule::default_for(action));
    let saved = upsert_signing_rule(
        &tx,
        w.tenant,
        w.event,
        &SigningRule {
            action,
            requirement: match signatures {
                Some(_) => SigningRequirement::Required,
                None => SigningRequirement::NotRequired,
            },
            signatures: signatures.unwrap_or(1),
            requester_signing: RequesterSigning::Allowed,
            expires_minutes: None,
            revision: 0,
        },
        current.map_or(0, |row| row.rule.revision),
        "configuration-manager",
        Some("Configuration Manager"),
    )
    .await
    .unwrap()
    .unwrap();
    stage(
        &tx,
        &LogStep {
            kind: SigningStatementKind::SigningRuleChanged,
            user: caller("configuration-manager", &[], &[]).actor(),
            system: SystemOutcome::Info,
            scope: LogScope {
                tenant_id: w.tenant,
                election_event_id: w.event,
                election_id: None,
                area_id: None,
            },
            description: format!("Changed the signing rule of {action}"),
            details: json!({"action": action.to_string(), "old": old, "new": saved.rule}),
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

/// A configuration version signs each signing rule saved since the last
/// publication with what it needs now and what it needed then, from the
/// first change logged since (`ACTION=BEFORE>AFTER`, `off` or the
/// signatures); the version it publishes is the next one, or, for a Post's
/// publication, the one in force.
#[tokio::test]
async fn a_configuration_version_signs_each_rule_before_and_after() {
    for (label, required) in PRESETS {
        let w = world(label).await;
        // Reaches the Post, whose own publication it also starts.
        let who = caller(
            "configuration-manager",
            &[Permissions::PUBLISH_WRITE],
            &[w.label.as_str()],
        );
        // Changed before the last publication: not part of this version.
        save_rule(&w, SigningAction::OpenVoting, Some(5)).await;
        w.execute(
            "UPDATE sequent_backend.signing_log_outbox SET occurred_at = now() - interval '2 hours'
             WHERE tenant_id = $1 AND election_event_id = $2",
            &[&w.tenant, &w.event],
        )
        .await;
        publication(&w, true, true, None).await;
        // Since then.
        save_rule(&w, SigningAction::ApproveConfiguration, Some(required)).await;
        save_rule(&w, SigningAction::CloseVoting, Some(1)).await;
        save_rule(&w, SigningAction::CloseVoting, Some(required)).await;
        save_rule(&w, SigningAction::OpenVoting, Some(2)).await;
        save_rule(&w, SigningAction::OpenVoting, None).await;
        // Saved without a change log (e.g. imported).
        w.rule(
            SigningAction::TransmitResults,
            2,
            RequesterSigning::Allowed,
            None,
        )
        .await;

        let current = publication(&w, false, true, None).await;
        let request = w
            .request(waiting_id(
                publication_gate(&w, &who, &current.to_string()).await,
            ))
            .await;
        assert_eq!(request.config_revision.as_deref(), Some("2"));
        let mut rules: Vec<String> =
            serde_json::from_value(request.subject["signing_rules"].clone()).unwrap();
        rules.sort();
        assert_eq!(
            rules,
            [
                format!("approve-configuration=off>{required}"),
                format!("close-voting=off>{required}"),
                "open-voting=5>off".to_string(),
                "transmit-results=2".to_string(),
            ]
        );

        let post_level = publication(&w, false, true, Some(w.post)).await;
        let request = w
            .request(waiting_id(
                publication_gate(&w, &who, &post_level.to_string()).await,
            ))
            .await;
        assert_eq!(request.config_revision.as_deref(), Some("1"));
    }
}

#[tokio::test]
async fn only_the_posts_own_people_start_and_sign_its_configuration_version() {
    let w = world("madrid-pe").await;
    w.rule(
        SigningAction::ApproveConfiguration,
        2,
        RequesterSigning::Allowed,
        None,
    )
    .await;
    publication(&w, true, true, Some(w.post)).await;
    let current = publication(&w, false, true, Some(w.post)).await;

    // Publishing one election, but not this Post's: refused at the start.
    let outsider = caller(
        "outsider",
        &[Permissions::PUBLISH_ELECTION_WRITE],
        &["other-post"],
    );
    assert!(matches!(
        publication_gate(&w, &outsider, &current.to_string()).await,
        Err(SigningError::Forbidden(_))
    ));
    assert_eq!(request_count(&w).await, 0);

    // The Post's own publisher starts it, for the Post.
    let who = caller(
        "board-member",
        &[Permissions::PUBLISH_ELECTION_WRITE],
        &[w.label.as_str()],
    );
    let id = waiting_id(publication_gate(&w, &who, &current.to_string()).await);
    assert_eq!(w.request(id).await.election_id, Some(w.post));

    // A configuration signer of another Post can't sign it.
    let certificate = cert_with_pem(
        "other-signer",
        "other-signer",
        "other-signer",
        &real_pem("Other SBEI"),
    );
    w.register("other-signer", &certificate, None).await;
    let other_signer = caller(
        "other-signer",
        &[SigningAction::ApproveConfiguration.sign_permission()],
        &["other-post"],
    );
    let dispatched = Dispatched::default();
    let services = services(
        FakeVerifier::knowing(&[&certificate]),
        executors(std::sync::Arc::new(dispatched.clone())),
    );
    assert!(matches!(
        w.sign(&services, &other_signer, id, &certificate, at(1))
            .await,
        Err(SigningError::Forbidden(_))
    ));
    assert!(w.approvals(id).await.is_empty());

    // The Post's own signers can.
    sign_all(
        &w,
        SigningAction::ApproveConfiguration,
        id,
        2,
        "sbei",
        &dispatched,
    )
    .await;
    assert_eq!(w.approvals(id).await.len(), 2);
}

/// The labels migration 1796050000000 gives a Post's configuration requests
/// from before they carried the Post; its up.sql, then down.sql.
const LEGACY_LABELS_UP: &str = include_str!(
    "../../../hasura/migrations/backend-db/1796050000000_signing_legacy_post_configuration_labels/up.sql"
);
const LEGACY_LABELS_DOWN: &str = include_str!(
    "../../../hasura/migrations/backend-db/1796050000000_signing_legacy_post_configuration_labels/down.sql"
);

/// Starts an approve-configuration request as it was created before
/// configuration versions carried their Post: no election_id, so no label,
/// under the Post's old key `|||<post>` (or `|||event`).
async fn legacy_configuration_request(w: &World, target: &str, subject: serde_json::Value) -> Uuid {
    let publisher = caller("legacy-publisher", &[Permissions::PUBLISH_WRITE], &[]);
    let outcome = w
        .guard_request(
            &publisher,
            &GuardRequest {
                action: SigningAction::ApproveConfiguration,
                scope: RequestScope {
                    tenant_id: w.tenant,
                    election_event_id: w.event,
                    election_id: None,
                    area_id: None,
                    trustee_id: None,
                    subject_key: Some(target.to_owned()),
                },
                subject,
                document: None,
                config_revision: None,
            },
            at(0),
        )
        .await;
    waiting_id(outcome)
}

/// Whether `who`'s export of the event's requests lists `id`.
async fn exported(w: &World, who: &SigningCaller, id: Uuid) -> bool {
    let mut client = w.pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let export = export_requests(&tx, who, w.tenant, w.event, &ExportFilter::default(), at(5))
        .await
        .unwrap();
    tx.rollback().await.unwrap();
    export.content.contains(&id.to_string())
}

/// Whether Hasura's `sign-approve-configuration` row filter, for a token
/// with `labels`, shows `id` in the waiting list.
async fn listed_by_hasura(w: &World, labels: &[&str], id: Uuid) -> bool {
    let labels: Vec<String> = labels.iter().map(|label| label.to_string()).collect();
    let client = w.pool.get().await.unwrap();
    client
        .query_one(
            "SELECT EXISTS (SELECT FROM sequent_backend.signing_request
                 WHERE tenant_id = $1 AND id = $2 AND action = 'approve-configuration'
                   AND (permission_label IS NULL OR permission_label = ANY($3)))",
            &[&w.tenant, &id, &labels],
        )
        .await
        .unwrap()
        .get(0)
}

#[tokio::test]
async fn a_posts_configuration_request_from_before_it_carried_the_post_is_that_posts() {
    let w = world("madrid-pe").await;
    w.rule(
        SigningAction::ApproveConfiguration,
        2,
        RequesterSigning::Allowed,
        None,
    )
    .await;
    let current = publication(&w, false, true, Some(w.post)).await;
    let subject = json!({"ballot_publication_id": current.to_string(), "digest": "legacy"});
    let post = w.post.to_string();
    let legacy = legacy_configuration_request(&w, &post, subject.clone()).await;
    let event = legacy_configuration_request(&w, "event", subject).await;
    let before = w.request(legacy).await;
    assert_eq!(
        (
            before.election_id,
            before.scope_key.as_str(),
            before.permission_label.as_deref()
        ),
        (None, format!("|||{post}").as_str(), None)
    );

    let own_signer = w.signer("own-signer", SigningAction::ApproveConfiguration);
    let other_signer = caller(
        "other-signer",
        &[SigningAction::ApproveConfiguration.sign_permission()],
        &["other-post"],
    );
    let other_reader = caller(
        "other-reader",
        &[Permissions::SIGNING_REQUESTS_EXPORT],
        &["other-post"],
    );
    // Unlabelled, it was open to another Post's people: what the migration closes.
    assert!(can_sign(&other_signer, &before));
    assert!(exported(&w, &other_reader, legacy).await);
    assert!(listed_by_hasura(&w, &["other-post"], legacy).await);

    w.execute(LEGACY_LABELS_UP, &[]).await;
    let after = w.request(legacy).await;
    assert_eq!(after.permission_label.as_deref(), Some(w.label.as_str()));
    // Only the label changes: what was signed, its code and key stay.
    assert_eq!(
        (
            after.election_id,
            &after.scope_key,
            &after.canonical_payload,
            &after.payload_sha256,
            &after.code
        ),
        (
            None,
            &before.scope_key,
            &before.canonical_payload,
            &before.payload_sha256,
            &before.code
        )
    );
    // The event's configuration stays every configuration signer's.
    assert_eq!(w.request(event).await.permission_label, None);
    assert!(can_sign(&other_signer, &w.request(event).await));

    // Another Post's people neither see nor sign it.
    assert!(!can_sign(&other_signer, &after));
    assert!(!exported(&w, &other_reader, legacy).await);
    assert!(!listed_by_hasura(&w, &["other-post"], legacy).await);
    let certificate = cert_with_pem(
        "other-signer",
        "other-signer",
        "other-signer",
        &real_pem("Other SBEI"),
    );
    w.register("other-signer", &certificate, None).await;
    let dispatched = Dispatched::default();
    let services = services(
        FakeVerifier::knowing(&[&certificate]),
        executors(std::sync::Arc::new(dispatched.clone())),
    );
    assert!(matches!(
        w.sign(&services, &other_signer, legacy, &certificate, at(1))
            .await,
        Err(SigningError::Forbidden(_))
    ));
    assert!(w.approvals(legacy).await.is_empty());

    // Rolled back and reapplied, as the migration check does.
    w.execute(LEGACY_LABELS_DOWN, &[]).await;
    assert_eq!(w.request(legacy).await.permission_label, None);
    w.execute(LEGACY_LABELS_UP, &[]).await;
    assert_eq!(
        w.request(legacy).await.permission_label.as_deref(),
        Some(w.label.as_str())
    );

    // The Post's own people see it and sign it.
    assert!(can_sign(&own_signer, &w.request(legacy).await));
    let own_reader = caller(
        "own-reader",
        &[Permissions::SIGNING_REQUESTS_EXPORT],
        &[w.label.as_str()],
    );
    assert!(exported(&w, &own_reader, legacy).await);
    assert!(listed_by_hasura(&w, &[w.label.as_str()], legacy).await);
    sign_all(
        &w,
        SigningAction::ApproveConfiguration,
        legacy,
        2,
        "sbei",
        &dispatched,
    )
    .await;
    assert_eq!(w.approvals(legacy).await.len(), 2);
}

#[tokio::test]
async fn a_new_publication_cancels_what_it_supersedes() {
    let w = world("supersede-post").await;
    // Reaches the Post, whose own publication it also starts.
    let who = caller(
        "configuration-manager",
        &[Permissions::PUBLISH_WRITE],
        &[w.label.as_str()],
    );
    w.rule(
        SigningAction::ApproveConfiguration,
        2,
        RequesterSigning::Allowed,
        None,
    )
    .await;
    let event_level = publication(&w, false, true, None).await;
    let post_level = publication(&w, false, true, Some(w.post)).await;
    let event_request = waiting_id(publication_gate(&w, &who, &event_level.to_string()).await);
    let post_request = waiting_id(publication_gate(&w, &who, &post_level.to_string()).await);

    let cancel = |election: Option<String>| {
        let (w, who) = (w.clone(), who.clone());
        async move {
            let mut client = w.pool.get().await.unwrap();
            let tx = client.transaction().await.unwrap();
            let cancelled = cancel_for_new_publication(
                &tx,
                &who,
                &w.tenant.to_string(),
                &w.event.to_string(),
                election.as_deref(),
            )
            .await
            .unwrap();
            tx.commit().await.unwrap();
            cancelled
        }
    };
    // A Post's new publication cancels only its own.
    assert_eq!(cancel(Some(Uuid::new_v4().to_string())).await, 0);
    assert_eq!(cancel(Some(w.post.to_string())).await, 1);
    assert_eq!(
        w.request(post_request).await.cancel_reason,
        Some(CancelReason::PayloadChanged)
    );
    assert_eq!(
        w.request(event_request).await.status,
        SigningRequestStatus::Waiting
    );
    // An event-level one supersedes every one.
    let again = waiting_id(publication_gate(&w, &who, &post_level.to_string()).await);
    assert_eq!(cancel(None).await, 2);
    for id in [event_request, again] {
        assert_eq!(
            w.request(id).await.cancel_reason,
            Some(CancelReason::PayloadChanged)
        );
    }
}

/// The message of a publication refused because of a later one.
fn refusal<T: std::fmt::Debug>(result: SigningResult<T>) -> String {
    match result {
        Err(SigningError::Invalid {
            reason: InvalidReason::Transition,
            message,
            ..
        }) => message,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

/// The requester cancels a waiting request.
async fn cancel(w: &World, id: Uuid) {
    let request = w.request(id).await;
    let mut client = w.pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let by = Actor {
        user_id: request.requested_by.clone(),
        username: request.requested_by_username.clone(),
    };
    cancel_request(&tx, &request, CancelReason::ByRequester, by, None)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn publishing_an_older_publication_keeps_the_signatures_of_a_newer_one() {
    let action = SigningAction::ApproveConfiguration;
    let w = world("older-publication").await;
    let who = caller(
        "configuration-manager",
        &[Permissions::PUBLISH_WRITE],
        &[w.label.as_str()],
    );
    w.rule(action, 3, RequesterSigning::Allowed, None).await;
    let older = publication(&w, false, true, None).await.to_string();
    let newer = publication(&w, false, true, None).await.to_string();

    // A newer publication replaces the request of an older one.
    let older_request = waiting_id(publication_gate(&w, &who, &older).await);
    let newer_request = waiting_id(publication_gate(&w, &who, &newer).await);
    assert_eq!(
        w.request(older_request).await.cancel_reason,
        Some(CancelReason::PayloadChanged)
    );

    // The older one doesn't replace the newer one's, which has 2 of 3 signatures.
    let dispatched = Dispatched::default();
    sign_all(&w, action, newer_request, 2, "sbei", &dispatched).await;
    assert_eq!(
        refusal(publication_gate(&w, &who, &older).await),
        format!("Publication {newer}, created later, is waiting for signatures. Cancel its request before publishing this one.")
    );
    assert_eq!(
        w.request(newer_request).await.status,
        SigningRequestStatus::Waiting
    );
    assert_eq!(w.approvals(newer_request).await.len(), 2);

    // Another target isn't affected, and the newer one's request still stands.
    let post = publication(&w, false, true, Some(w.post)).await.to_string();
    waiting_id(publication_gate(&w, &who, &post).await);
    assert_eq!(
        waiting_id(publication_gate(&w, &who, &newer).await),
        newer_request
    );

    // Once it's cancelled, or its time is up, the older one can be published.
    cancel(&w, newer_request).await;
    waiting_id(publication_gate(&w, &who, &older).await);
    let again = waiting_id(publication_gate(&w, &who, &newer).await);
    w.make_overdue(again).await;
    waiting_id(publication_gate(&w, &who, &older).await);

    // Signed and about to run: it isn't answered as if it were the older one's.
    let signed = waiting_id(publication_gate(&w, &who, &newer).await);
    sign_all(&w, action, signed, 3, "beac", &dispatched).await;
    assert_eq!(
        refusal(publication_gate(&w, &who, &older).await),
        format!("Publication {newer}, created later, is signed and about to be published.")
    );
}

#[tokio::test]
async fn design_publishing_an_older_publication_keeps_the_request_of_a_newer_one() {
    let action = SigningAction::PublishDesign;
    let w = world("older-design").await;
    let who = caller("board-member", &[Permissions::PUBLISH_ELECTION_WRITE], &[]);
    // Publish's rule is Design Publish's too.
    w.rule(
        SigningAction::ApproveConfiguration,
        2,
        RequesterSigning::Allowed,
        None,
    )
    .await;
    let older = publication(&w, false, true, None).await.to_string();
    let newer = publication(&w, false, true, None).await.to_string();
    let request = GuardRequest {
        action,
        scope: RequestScope {
            tenant_id: w.tenant,
            election_event_id: w.event,
            election_id: None,
            area_id: None,
            trustee_id: None,
            subject_key: Some("design:event".into()),
        },
        subject: json!({ "ballot_publication_id": newer }),
        document: None,
        config_revision: None,
    };
    let waiting = waiting_id(w.guard_request(&who, &request, at(0)).await);

    let design_gate = |id: String| {
        let (w, who) = (w.clone(), who.clone());
        async move {
            let mut client = w.pool.get().await.unwrap();
            let tx = client.transaction().await.unwrap();
            let (tenant, event) = (w.tenant.to_string(), w.event.to_string());
            refusal(gate_design_publication(&tx, &who, &tenant, &event, &id).await)
        }
    };
    let waits = format!("Publication {newer}, created later, is waiting for signatures. Cancel its request before publishing this one.");
    assert_eq!(design_gate(older.clone()).await, waits);
    assert_eq!(
        w.request(waiting).await.status,
        SigningRequestStatus::Waiting
    );
    // The fixtures have no approved design: that is what refuses them otherwise.
    assert_ne!(design_gate(newer.clone()).await, waits);
    cancel(&w, waiting).await;
    assert_ne!(design_gate(older.clone()).await, waits);

    // Signed, it hasn't run yet: the older one doesn't go first.
    let signed = waiting_id(w.guard_request(&who, &request, at(0)).await);
    sign_all(&w, action, signed, 2, "sbei", &Dispatched::default()).await;
    assert_eq!(
        w.request(signed).await.status,
        SigningRequestStatus::Completed
    );
    assert_eq!(
        design_gate(older).await,
        format!("Publication {newer}, created later, is signed and about to be published.")
    );
}

/// The review of a publication can stay open while a later one is published,
/// which retires it. Publishing it then says why it can't be.
#[tokio::test]
async fn a_publication_retired_by_a_newer_one_is_refused_with_the_reason() {
    let w = world("retired-publication").await;
    let who = caller(
        "configuration-manager",
        &[
            Permissions::PUBLISH_WRITE,
            Permissions::PUBLISH_ELECTION_WRITE,
        ],
        &[w.label.as_str()],
    );
    let older = publication(&w, false, true, None).await;
    let newer = publication(&w, false, true, None).await;
    publication_fixture_write(
        &w,
        "UPDATE sequent_backend.ballot_publication
         SET published_at = CASE WHEN id = $1 THEN now() END,
             deleted_at = CASE WHEN id = $2 THEN now() END
         WHERE id IN ($1, $2)",
        &[&newer, &older],
    )
    .await;
    let reason = format!("Publication {newer}, created later, was already published.");
    let older = older.to_string();
    let (tenant, event) = (w.tenant.to_string(), w.event.to_string());
    let mut client = w.pool.get().await.unwrap();

    // Without signatures.
    assert!(matches!(
        publication_gate(&w, &who, &older).await,
        Ok(GuardOutcome::Proceed)
    ));
    let tx = client.transaction().await.unwrap();
    let error = update_publish_ballot(
        &tx,
        "publisher".into(),
        "publisher".into(),
        tenant.clone(),
        event.clone(),
        older.clone(),
        &PublicationLifecycle::Current,
    )
    .await
    .unwrap_err();
    tx.rollback().await.unwrap();
    // The route shows people this kind of error only.
    let refused = error
        .downcast_ref::<BallotPublicationValidationError>()
        .unwrap_or_else(|| panic!("not a refusal: {error:#}"));
    assert!(refused.to_string().contains(&reason), "{refused}");

    let tx = client.transaction().await.unwrap();
    let error = design_publish(&tx, w.tenant, w.event, &older, None, "publisher", None)
        .await
        .unwrap_err();
    tx.rollback().await.unwrap();
    let refused = error.downcast_ref::<EffectRefused>().unwrap();
    assert!(refused.message.contains(&reason), "{refused}");

    // With signatures, nobody is asked to sign it. Publish's rule is Design
    // Publish's too.
    w.rule(
        SigningAction::ApproveConfiguration,
        2,
        RequesterSigning::Allowed,
        None,
    )
    .await;
    let message = refusal(publication_gate(&w, &who, &older).await);
    assert!(message.starts_with(&reason), "{message}");
    let tx = client.transaction().await.unwrap();
    let message = refusal(gate_design_publication(&tx, &who, &tenant, &event, &older).await);
    assert!(message.contains(&reason), "{message}");
}

#[tokio::test]
async fn publishing_cancels_the_requests_that_can_no_longer_be_published() {
    let w = world("unpublishable").await;
    let who = caller(
        "configuration-manager",
        &[Permissions::PUBLISH_WRITE],
        &[w.label.as_str()],
    );
    w.rule(
        SigningAction::ApproveConfiguration,
        2,
        RequesterSigning::Allowed,
        None,
    )
    .await;
    let cancel_unpublishable = || {
        let w = w.clone();
        async move {
            let mut client = w.pool.get().await.unwrap();
            let tx = client.transaction().await.unwrap();
            let by = Actor {
                user_id: "publisher".into(),
                username: "publisher".into(),
            };
            let (tenant, event) = (w.tenant.to_string(), w.event.to_string());
            let cancelled = cancel_unpublishable_requests(&tx, &tenant, &event, &by)
                .await
                .unwrap();
            tx.commit().await.unwrap();
            cancelled
        }
    };
    // Another election's, older than what is published below, keeps waiting.
    let other_election = Uuid::new_v4();
    w.execute(
        "INSERT INTO sequent_backend.election (id, tenant_id, election_event_id, permission_label)
         VALUES ($1, $2, $3, $4)",
        &[&other_election, &w.tenant, &w.event, &w.label],
    )
    .await;
    let other = publication(&w, false, true, Some(other_election)).await;
    publication_fixture_write(
        &w,
        "UPDATE sequent_backend.ballot_publication SET election_ids = ARRAY[election_id]
         WHERE id = $1",
        &[&other],
    )
    .await;
    let other_request = waiting_id(publication_gate(&w, &who, &other.to_string()).await);
    let dispatched = Dispatched::default();
    let action = SigningAction::ApproveConfiguration;
    sign_all(&w, action, other_request, 1, "other", &dispatched).await;

    let event = publication(&w, false, true, None).await.to_string();
    let event_request = waiting_id(publication_gate(&w, &who, &event).await);
    let post = publication(&w, false, true, Some(w.post)).await;
    assert_eq!(cancel_unpublishable().await, 0);

    // The Post's own publication, created later, is published.
    publication_fixture_write(
        &w,
        "UPDATE sequent_backend.ballot_publication SET published_at = now() WHERE id = $1",
        &[&post],
    )
    .await;
    let later = publication(&w, false, true, Some(w.post)).await.to_string();
    let later_request = waiting_id(publication_gate(&w, &who, &later).await);
    assert_eq!(cancel_unpublishable().await, 1);
    assert_eq!(
        w.request(event_request).await.cancel_reason,
        Some(CancelReason::Superseded)
    );
    assert_eq!(
        w.request(later_request).await.status,
        SigningRequestStatus::Waiting
    );

    // Signed instead of published directly: once it ran, the same happens.
    let event = publication(&w, false, true, None).await.to_string();
    let event_request = waiting_id(publication_gate(&w, &who, &event).await);
    let last = publication(&w, false, true, Some(w.post)).await.to_string();
    let last_request = waiting_id(publication_gate(&w, &who, &last).await);
    sign_all(&w, action, last_request, 2, "sbei", &dispatched).await;
    assert_eq!(
        w.request(event_request).await.status,
        SigningRequestStatus::Waiting
    );
    let mut client = w.pool.get().await.unwrap();
    let outcome = run_dispatched(&mut client, &Publishes, &NoSeal, &dispatched.tasks()[0])
        .await
        .unwrap();
    assert!(matches!(outcome, RunOutcome::Executed(_)), "{outcome:?}");
    assert_eq!(
        w.request(event_request).await.cancel_reason,
        Some(CancelReason::Superseded)
    );
    assert_eq!(
        w.request(other_request).await.status,
        SigningRequestStatus::Waiting
    );
    assert_eq!(w.approvals(other_request).await.len(), 1);
}

/// The effect of a signed configuration, without the ballot files it needs.
struct Publishes;

#[async_trait]
impl SignedActionEffects for Publishes {
    async fn run(
        &self,
        tx: &Transaction<'_>,
        request: &SigningRequestRow,
        _approvals: &[SigningApprovalRow],
        _progress: &EffectProgress,
    ) -> anyhow::Result<Value> {
        let id = request.subject["ballot_publication_id"].as_str().unwrap();
        windmill::postgres::trusted_write(tx).await?;
        tx.execute(
            "UPDATE sequent_backend.ballot_publication SET published_at = now() WHERE id = $1",
            &[&Uuid::parse_str(id)?],
        )
        .await?;
        Ok(json!({ "ballot_publication_id": id }))
    }
}

/// Generating a new publication (of `election`, or of the event), as the
/// route does before it prepares it: how many waiting requests it cancelled.
async fn new_publication(w: &World, who: &SigningCaller, election: Option<Uuid>) -> usize {
    let mut client = w.pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let cancelled = cancel_for_new_publication(
        &tx,
        who,
        &w.tenant.to_string(),
        &w.event.to_string(),
        election.map(|id| id.to_string()).as_deref(),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    cancelled
}

/// A new configuration version changes what initializing a Post would
/// create its report from, so the Post's waiting initialization is
/// cancelled (PayloadChanged) as it is generated, not refused later.
#[tokio::test]
async fn a_new_configuration_version_cancels_the_posts_waiting_initialization() {
    for (label, required) in PRESETS {
        let w = world(label).await;
        let who = caller("sbei-chair", &[Permissions::ADMIN_CEREMONY], &[&w.label]);
        w.rule(
            SigningAction::InitializeVoting,
            required,
            RequesterSigning::Allowed,
            Some(60),
        )
        .await;
        publication(&w, true, true, None).await;
        let post = vec![w.post.to_string()];
        let first =
            waiting_id(tally_gate(&w, &who, "INITIALIZATION_REPORT", post.clone(), false).await);

        // Another Post's new publication leaves it waiting.
        assert_eq!(new_publication(&w, &who, Some(Uuid::new_v4())).await, 0);
        assert_eq!(w.request(first).await.status, SigningRequestStatus::Waiting);

        // Its own Post's cancels it.
        assert_eq!(new_publication(&w, &who, Some(w.post)).await, 1);
        let cancelled = w.request(first).await;
        assert_eq!(cancelled.status, SigningRequestStatus::Cancelled);
        assert_eq!(cancelled.cancel_reason, Some(CancelReason::PayloadChanged));

        // An event-level one cancels every Post's.
        let again =
            waiting_id(tally_gate(&w, &who, "INITIALIZATION_REPORT", post.clone(), false).await);
        assert_ne!(again, first);
        assert_eq!(new_publication(&w, &who, None).await, 1);
        assert_eq!(
            w.request(again).await.cancel_reason,
            Some(CancelReason::PayloadChanged)
        );
        let cancels = w.entries("SigningRequestCancelled").await;
        assert_eq!(cancels.len(), 2, "{cancels:?}");
    }
}

/// The initialization runs only for the publication it signed: once the
/// Post's published publication is another one, or none, it refuses
/// before it acts.
#[tokio::test]
async fn initializing_refuses_once_the_posts_publication_changed() {
    let w = world("init-changed").await;
    let who = caller("sbei-chair", &[Permissions::ADMIN_CEREMONY], &[&w.label]);
    w.rule(
        SigningAction::InitializeVoting,
        2,
        RequesterSigning::Allowed,
        Some(60),
    )
    .await;
    let signed = publication(&w, true, true, None).await;
    publication_fixture_write(
        &w,
        "UPDATE sequent_backend.ballot_publication
         SET published_at = now() - interval '3 hours' WHERE id = $1",
        &[&signed],
    )
    .await;
    let id = waiting_id(
        tally_gate(
            &w,
            &who,
            "INITIALIZATION_REPORT",
            vec![w.post.to_string()],
            false,
        )
        .await,
    );
    let request = w.request(id).await;
    let run = |request: windmill::postgres::signing::SigningRequestRow| {
        let w = w.clone();
        async move {
            let mut client = w.pool.get().await.unwrap();
            let tx = client.transaction().await.unwrap();
            let progress = EffectProgress::default();
            let outcome = create_report_tally(&tx, &request, &progress).await;
            tx.rollback().await.unwrap();
            (outcome, progress.reached_outside())
        }
    };

    // Control: with the signed publication it goes on to create the tally
    // (which this world can't), past the publication check.
    let (outcome, _) = run(request.clone()).await;
    if let Err(error) = &outcome {
        assert!(
            error
                .downcast_ref::<EffectRefused>()
                .map_or(true, |refused| refused.code != "publication-changed"),
            "{error:#}"
        );
    }

    // A newer publication of the Post was published meanwhile.
    let newer = publication(&w, true, true, None).await;
    let (outcome, reached) = run(request.clone()).await;
    assert_eq!(refused_code(outcome), "publication-changed");
    assert!(!reached);

    // Or the Post has none any more.
    w.execute(
        "UPDATE sequent_backend.ballot_publication SET deleted_at = now()
         WHERE id = ANY($1)",
        &[&vec![signed, newer]],
    )
    .await;
    let (outcome, reached) = run(request).await;
    assert_eq!(refused_code(outcome), "publication-changed");
    assert!(!reached);
}

/// An application of the world's area, which takes part in the Post
/// through a contest, and the registry record's Keycloak rows.
async fn application(w: &World, tx: &Transaction<'_>) -> Uuid {
    let contest = Uuid::new_v4();
    tx.execute(
        "INSERT INTO sequent_backend.contest (id, tenant_id, election_event_id, election_id)
         VALUES ($1, $2, $3, $4)",
        &[&contest, &w.tenant, &w.event, &w.post],
    )
    .await
    .unwrap();
    tx.execute(
        "INSERT INTO sequent_backend.area_contest (id, tenant_id, election_event_id, area_id, contest_id)
         VALUES ($1, $2, $3, $4, $5)",
        &[&Uuid::new_v4(), &w.tenant, &w.event, &w.area, &contest],
    )
    .await
    .unwrap();
    let id = Uuid::new_v4();
    tx.execute(
        "INSERT INTO sequent_backend.applications
             (id, tenant_id, election_event_id, area_id, applicant_id, status, verification_type,
              applicant_data, annotations, created_at, permission_label)
         VALUES ($1, $2, $3, $4, 'applicant', 'PENDING', 'MANUAL', '{}',
                 '{\"manual_verify_reason\": \"Passport renewed after the registry record\"}',
                 '2028-03-02T10:00:00Z', $5)",
        &[&id, &w.tenant, &w.event, &w.area, &w.label],
    )
    .await
    .unwrap();
    keycloak_tables(tx).await;
    let realm = format!("tenant-{}-event-{}", w.tenant, w.event);
    tx.execute(
        "INSERT INTO realm (id, name) VALUES ('realm', $1)",
        &[&realm],
    )
    .await
    .unwrap();
    for (user, first, last) in [("ramon", "Ramon", "Garcia"), ("other", "Rosa", "Garcia")] {
        tx.execute(
            "INSERT INTO user_entity (id, username, first_name, last_name, enabled, realm_id)
             VALUES ($1, $2, $3, $4, true, 'realm')",
            &[&user, &format!("{user}-name"), &first, &last],
        )
        .await
        .unwrap();
    }
    id
}

async fn voter_gate(
    w: &World,
    tx: &Transaction<'_>,
    who: &SigningCaller,
    application: Uuid,
    registry: &str,
) -> SigningResult<GuardOutcome> {
    gate_voter_approval(
        tx,
        tx,
        who,
        &w.tenant.to_string(),
        &w.event.to_string(),
        &application.to_string(),
        registry,
    )
    .await
}

#[tokio::test]
async fn approving_a_voter_signs_the_application_and_rejecting_it_cancels() {
    for (label, required) in PRESETS {
        let w = world(label).await;
        let who = caller("ofov", &[Permissions::APPLICATION_WRITE], &[&w.label]);
        w.rule(
            SigningAction::ApproveVoter,
            required,
            RequesterSigning::NotAllowed,
            Some(60),
        )
        .await;
        let mut client = w.pool.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        let application = application(&w, &tx).await;
        let first = waiting_id(voter_gate(&w, &tx, &who, application, "ramon").await);
        // Matching the application to another registry record replaces it.
        let second = waiting_id(voter_gate(&w, &tx, &who, application, "other").await);
        tx.commit().await.unwrap();

        assert_ne!(first, second);
        let first = w.request(first).await;
        assert_eq!(first.cancel_reason, Some(CancelReason::PayloadChanged));
        assert_eq!(
            first.subject,
            json!({
                "application_id": application.to_string(),
                "applicant_registry_id": "ramon",
                "decision": "approve",
                "status": "PENDING",
                "submitted_at": "2028-03-02",
                "reason": "Passport renewed after the registry record",
                "registry_record": "Garcia, Ramon (ramon-name)",
            })
        );
        let second_row = w.request(second).await;
        assert_eq!(second_row.election_id, Some(w.post));
        assert_eq!(second_row.area_id, Some(w.area));
        assert_eq!(second_row.required, i32::from(required));

        // Rejecting the application cancels the approval waiting for it.
        let tx = client.transaction().await.unwrap();
        #[cfg(feature = "comelec-demo-direct-hsm")]
        {
            use windmill::services::signing::direct_actions::enrollment_scope;
            let exact = enrollment_scope(&tx, &second_row).await.unwrap();
            assert_eq!((exact.election, exact.area), (Some(w.post), Some(w.area)));
            for wrong in [None, Some(Uuid::new_v4())] {
                let mut changed = second_row.clone();
                changed.area_id = wrong;
                assert!(enrollment_scope(&tx, &changed).await.is_err());
            }
            let mut changed = second_row.clone();
            changed.election_id = Some(Uuid::new_v4());
            assert!(enrollment_scope(&tx, &changed).await.is_err());
            // Even a genuine, unmodified request no longer authorizes a moved application.
            tx.execute(
                "UPDATE sequent_backend.applications SET area_id=NULL WHERE id=$1",
                &[&application],
            )
            .await
            .unwrap();
            assert!(enrollment_scope(&tx, &second_row).await.is_err());
            tx.execute(
                "UPDATE sequent_backend.applications SET area_id=$2 WHERE id=$1",
                &[&application, &w.area],
            )
            .await
            .unwrap();
        }
        let cancelled = cancel_for_rejection(
            &tx,
            &who,
            &w.tenant.to_string(),
            &w.event.to_string(),
            &application.to_string(),
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        assert_eq!(cancelled, 1);
        assert_eq!(
            w.request(second).await.cancel_reason,
            Some(CancelReason::PayloadChanged)
        );
    }
}

#[tokio::test]
async fn an_area_voting_in_two_posts_needs_the_application_s_label() {
    let w = world("ambiguous-post").await;
    let who = caller("ofov", &[Permissions::APPLICATION_WRITE], &[&w.label]);
    w.rule(
        SigningAction::ApproveVoter,
        1,
        RequesterSigning::NotAllowed,
        Some(60),
    )
    .await;
    let mut client = w.pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let application = application(&w, &tx).await;
    let other_post = Uuid::new_v4();
    let contest = Uuid::new_v4();
    tx.execute(
        "INSERT INTO sequent_backend.election (id, tenant_id, election_event_id, permission_label)
         VALUES ($1, $2, $3, 'another-label')",
        &[&other_post, &w.tenant, &w.event],
    )
    .await
    .unwrap();
    tx.execute(
        "INSERT INTO sequent_backend.contest (id, tenant_id, election_event_id, election_id)
         VALUES ($1, $2, $3, $4)",
        &[&contest, &w.tenant, &w.event, &other_post],
    )
    .await
    .unwrap();
    tx.execute(
        "INSERT INTO sequent_backend.area_contest (id, tenant_id, election_event_id, area_id, contest_id)
         VALUES ($1, $2, $3, $4, $5)",
        &[&Uuid::new_v4(), &w.tenant, &w.event, &w.area, &contest],
    )
    .await
    .unwrap();
    // The application's label names one of the two.
    let id = waiting_id(voter_gate(&w, &tx, &who, application, "ramon").await);
    assert_eq!(w_request_post(&tx, id).await, Some(w.post));
    tx.execute(
        "UPDATE sequent_backend.applications SET permission_label = NULL WHERE id = $1",
        &[&application],
    )
    .await
    .unwrap();
    assert_eq!(
        invalid(voter_gate(&w, &tx, &who, application, "ramon").await),
        InvalidReason::AmbiguousPost
    );
    tx.rollback().await.unwrap();
}

/// COMELEC pairs each Post's official election with its TEST election on the
/// same areas, under the official label or `<LABEL>-TEST`: one Post. The
/// approval is scoped to the official election, the area keeps both, and
/// another Post's reviewer still can't approve.
#[tokio::test]
async fn an_area_with_an_official_and_a_test_election_is_one_post() {
    for test_label in [None, Some("-TEST")] {
        // An official label never ends in the TEST suffix itself.
        let w = world(&format!("official-and-test-{}", test_label.is_some())).await;
        let who = caller("ofov", &[Permissions::APPLICATION_WRITE], &[&w.label]);
        w.rule(
            SigningAction::ApproveVoter,
            1,
            RequesterSigning::NotAllowed,
            Some(60),
        )
        .await;
        let mut client = w.pool.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        let application = application(&w, &tx).await;
        // The TEST election: the same label, or the official one + "-TEST".
        // Its id sorts first, so the scope is chosen by label, not by id.
        let test_election = Uuid::from_u128(w.post.as_u128().saturating_sub(1));
        let label = match test_label {
            Some(suffix) => format!("{}{suffix}", w.label),
            None => w.label.clone(),
        };
        let contest = Uuid::new_v4();
        tx.execute(
            "INSERT INTO sequent_backend.election (id, tenant_id, election_event_id, permission_label)
             VALUES ($1, $2, $3, $4)",
            &[&test_election, &w.tenant, &w.event, &label],
        )
        .await
        .unwrap();
        tx.execute(
            "INSERT INTO sequent_backend.contest (id, tenant_id, election_event_id, election_id)
             VALUES ($1, $2, $3, $4)",
            &[&contest, &w.tenant, &w.event, &test_election],
        )
        .await
        .unwrap();
        tx.execute(
            "INSERT INTO sequent_backend.area_contest (id, tenant_id, election_event_id, area_id, contest_id)
             VALUES ($1, $2, $3, $4, $5)",
            &[&Uuid::new_v4(), &w.tenant, &w.event, &w.area, &contest],
        )
        .await
        .unwrap();
        // The voter's area gives both elections.
        let elections: Vec<Uuid> =
            windmill::postgres::signing_actions::posts_of_area(&tx, w.tenant, w.event, w.area)
                .await
                .unwrap()
                .into_iter()
                .map(|election| election.id)
                .collect();
        assert_eq!(elections, vec![test_election, w.post]);

        // Another Post's reviewer can't approve it.
        let outsider = caller(
            "outsider",
            &[Permissions::APPLICATION_WRITE],
            &["other-post"],
        );
        assert!(matches!(
            voter_gate(&w, &tx, &outsider, application, "ramon").await,
            Err(SigningError::Forbidden(_))
        ));

        let id = waiting_id(voter_gate(&w, &tx, &who, application, "ramon").await);
        let expected = match test_label {
            // `<LABEL>-TEST`: the official election carries the label.
            Some(_) => w.post,
            // A shared label: the first by id, every time.
            None => test_election,
        };
        assert_eq!(w_request_post(&tx, id).await, Some(expected));
        // Without its label the application's area is still one Post.
        tx.execute(
            "UPDATE sequent_backend.applications SET permission_label = NULL WHERE id = $1",
            &[&application],
        )
        .await
        .unwrap();
        let id = waiting_id(voter_gate(&w, &tx, &who, application, "ramon").await);
        assert_eq!(w_request_post(&tx, id).await, Some(expected));
        tx.rollback().await.unwrap();
    }
}

async fn w_request_post(tx: &Transaction<'_>, id: Uuid) -> Option<Uuid> {
    tx.query_one(
        "SELECT election_id FROM sequent_backend.signing_request WHERE id = $1",
        &[&id],
    )
    .await
    .unwrap()
    .get(0)
}

/// Keycloak and the messages, as a fake: whether the registry record is
/// verified, and the confirmations it made.
/// A rejection the fake made: application, reason, message and who.
type FakeRejection = (String, Option<String>, Option<String>, String);

struct FakeVoters {
    verified: bool,
    confirmed: Mutex<Vec<(String, String, String)>>,
    rejected: Mutex<Vec<FakeRejection>>,
}

#[async_trait]
impl VoterApprover for FakeVoters {
    async fn is_verified(&self, _realm: &str, _user_id: &str) -> anyhow::Result<bool> {
        Ok(self.verified)
    }

    async fn group_names(
        &self,
        _tenant_realm: &str,
        _user_id: &str,
    ) -> anyhow::Result<Vec<String>> {
        Ok(vec!["ofov".into()])
    }

    async fn confirm(
        &self,
        _tx: &Transaction<'_>,
        application_id: &str,
        _tenant_id: &str,
        _election_event_id: &str,
        registry_user_id: &str,
        _admin_id: &str,
        admin_name: &str,
        _group_names: &[String],
    ) -> anyhow::Result<()> {
        self.confirmed.lock().unwrap().push((
            application_id.to_owned(),
            registry_user_id.to_owned(),
            admin_name.to_owned(),
        ));
        Ok(())
    }

    async fn reject(
        &self,
        _tx: &Transaction<'_>,
        application_id: &str,
        _tenant_id: &str,
        _election_event_id: &str,
        _registry_user_id: &str,
        _admin_id: &str,
        rejection_reason: Option<String>,
        rejection_message: Option<String>,
        admin_name: &str,
        _group_names: &[String],
    ) -> anyhow::Result<()> {
        self.rejected.lock().unwrap().push((
            application_id.to_owned(),
            rejection_reason,
            rejection_message,
            admin_name.to_owned(),
        ));
        Ok(())
    }
}

async fn reject_gate(
    w: &World,
    tx: &Transaction<'_>,
    who: &SigningCaller,
    application: Uuid,
) -> SigningResult<GuardOutcome> {
    gate_voter_decision(
        tx,
        tx,
        who,
        &w.tenant.to_string(),
        &w.event.to_string(),
        &application.to_string(),
        "",
        &VoterDecision::Reject {
            reason: Some("other".into()),
            message: Some("Not a resident".into()),
        },
    )
    .await
}

/// Rejecting by hand is the same protected action as approving
/// (sequentech/meta#15551): same Post, area and threshold; it waits; and the
/// newer decision replaces the waiting one, either way round.
#[tokio::test]
async fn rejecting_a_voter_waits_like_approving_and_replaces_it() {
    for (label, required) in PRESETS {
        let w = world(&format!("reject-{label}")).await;
        let who = caller("ofov", &[Permissions::APPLICATION_WRITE], &[&w.label]);
        w.rule(
            SigningAction::ApproveVoter,
            required,
            RequesterSigning::NotAllowed,
            Some(60),
        )
        .await;
        let mut client = w.pool.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        let application = application(&w, &tx).await;
        let approval = waiting_id(voter_gate(&w, &tx, &who, application, "ramon").await);
        // A rejection after a waiting approval replaces it.
        let rejection = waiting_id(reject_gate(&w, &tx, &who, application).await);
        // The same rejection again answers the waiting one.
        assert_eq!(
            waiting_id(reject_gate(&w, &tx, &who, application).await),
            rejection
        );
        let status: String = tx
            .query_one(
                "SELECT status FROM sequent_backend.applications WHERE id = $1",
                &[&application],
            )
            .await
            .unwrap()
            .get(0);
        assert_eq!(status, "PENDING");
        // An approval after a waiting rejection replaces it.
        let again = waiting_id(voter_gate(&w, &tx, &who, application, "ramon").await);
        tx.commit().await.unwrap();

        let approval = w.request(approval).await;
        let rejection = w.request(rejection).await;
        let again = w.request(again).await;
        assert_eq!(approval.cancel_reason, Some(CancelReason::PayloadChanged));
        assert_eq!(rejection.cancel_reason, Some(CancelReason::PayloadChanged));
        assert_eq!(again.cancel_reason, None);
        assert_eq!(rejection.action, SigningAction::ApproveVoter);
        assert_eq!(
            (rejection.election_id, rejection.area_id, rejection.required),
            (Some(w.post), Some(w.area), i32::from(required))
        );
        assert_eq!(rejection.scope_key, approval.scope_key);
        assert_eq!(
            rejection.subject,
            json!({
                "application_id": application.to_string(),
                "applicant_registry_id": "",
                "decision": "reject",
                "rejection_reason": "other",
                "rejection_message": "Not a resident",
                "status": "PENDING",
                "submitted_at": "2028-03-02",
                "reason": "Passport renewed after the registry record",
                "registry_record": "",
            })
        );
        // The approval signs what it always did, and differs from the rejection.
        assert_eq!(again.subject, approval.subject);
        assert_eq!(again.subject["decision"], json!("approve"));
        assert!(again.subject.get("rejection_reason").is_none());
        assert_ne!(rejection.payload_sha256, approval.payload_sha256);
    }
}

#[tokio::test]
async fn a_signed_rejection_rejects_with_the_signed_reason() {
    let w = world("rejection-effect").await;
    let who = caller("ofov", &[Permissions::APPLICATION_WRITE], &[&w.label]);
    w.rule(
        SigningAction::ApproveVoter,
        1,
        RequesterSigning::NotAllowed,
        Some(60),
    )
    .await;
    let mut client = w.pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let application = application(&w, &tx).await;
    let id = waiting_id(reject_gate(&w, &tx, &who, application).await);
    tx.commit().await.unwrap();
    let request = w.request(id).await;
    let fake = || FakeVoters {
        verified: true,
        confirmed: Mutex::new(vec![]),
        rejected: Mutex::new(vec![]),
    };

    let tx = client.transaction().await.unwrap();
    let voters = fake();
    let progress = EffectProgress::default();
    approve(&tx, &request, &[], &voters, &progress)
        .await
        .unwrap();
    assert!(progress.reached_outside());
    assert!(voters.confirmed.lock().unwrap().is_empty());
    assert_eq!(
        *voters.rejected.lock().unwrap(),
        vec![(
            application.to_string(),
            Some("other".to_owned()),
            Some("Not a resident".to_owned()),
            "ofov display".to_owned()
        )]
    );
    let annotations: serde_json::Value = tx
        .query_one(
            "SELECT annotations FROM sequent_backend.applications WHERE id = $1",
            &[&application],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(annotations["signing_request_id"], json!(id));
    // Decided meanwhile: refused.
    tx.execute(
        "UPDATE sequent_backend.applications SET status = 'ACCEPTED' WHERE id = $1",
        &[&application],
    )
    .await
    .unwrap();
    let progress = EffectProgress::default();
    assert_eq!(
        refused_code(approve(&tx, &request, &[], &fake(), &progress).await),
        "application-changed"
    );
    tx.rollback().await.unwrap();
}

/// The enrollment matrix's own rejection (no-matching-voter policy REJECT)
/// is stored at once, with no signing request, whatever the rule says.
#[tokio::test]
async fn an_automatic_rejection_needs_no_signatures() {
    use windmill::services::application::{
        store_verified_application, ApplicationAnnotations, ApplicationVerificationResult,
    };
    use windmill::types::application::{
        ApplicationRejectReason, ApplicationStatus, ApplicationType,
    };
    let w = world("automatic-rejection").await;
    w.rule(
        SigningAction::ApproveVoter,
        2,
        RequesterSigning::NotAllowed,
        Some(60),
    )
    .await;
    let mut client = w.pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let annotations: ApplicationAnnotations = serde_json::from_value(json!({})).unwrap();
    let result = ApplicationVerificationResult {
        application_id: None,
        user_id: None,
        username: String::new(),
        application_status: ApplicationStatus::REJECTED,
        application_type: ApplicationType::AUTOMATIC,
        mismatches: None,
        fields_match: None,
        attributes_unset: None,
        rejection_reason: Some(ApplicationRejectReason::NO_VOTER),
        rejection_message: None,
        manual_verify_reason: None,
    };
    let id = store_verified_application(
        &tx,
        &w.tenant.to_string(),
        &w.event.to_string(),
        &Some(w.area),
        "applicant",
        &Default::default(),
        &None,
        &annotations,
        &result,
        &Some(w.label.clone()),
    )
    .await
    .unwrap();
    let row = tx
        .query_one(
            "SELECT status, (SELECT count(*) FROM sequent_backend.signing_request r
                 WHERE r.tenant_id = a.tenant_id AND r.election_event_id = a.election_event_id)
             FROM sequent_backend.applications a WHERE id = $1",
            &[&id],
        )
        .await
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "REJECTED");
    assert_eq!(row.get::<_, i64>(1), 0);
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn the_approval_checks_the_application_before_it_confirms_it() {
    let w = world("approval-effect").await;
    let who = caller("ofov", &[Permissions::APPLICATION_WRITE], &[&w.label]);
    w.rule(
        SigningAction::ApproveVoter,
        1,
        RequesterSigning::NotAllowed,
        Some(60),
    )
    .await;
    let mut client = w.pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let application = application(&w, &tx).await;
    let id = waiting_id(voter_gate(&w, &tx, &who, application, "ramon").await);
    tx.commit().await.unwrap();
    let request = w.request(id).await;
    let voters = |verified| FakeVoters {
        verified,
        confirmed: Mutex::new(vec![]),
        rejected: Mutex::new(vec![]),
    };

    // Already a verified voter: refused before acting.
    let tx = client.transaction().await.unwrap();
    let verified = voters(true);
    let progress = EffectProgress::default();
    assert_eq!(
        refused_code(approve(&tx, &request, &[], &verified, &progress).await),
        "already-verified"
    );
    assert!(verified.confirmed.lock().unwrap().is_empty());
    tx.rollback().await.unwrap();

    // Confirmed by the person who started it; the signers on the application.
    let tx = client.transaction().await.unwrap();
    let fresh = voters(false);
    let progress = EffectProgress::default();
    approve(&tx, &request, &[], &fresh, &progress)
        .await
        .unwrap();
    assert!(progress.reached_outside());
    assert_eq!(
        *fresh.confirmed.lock().unwrap(),
        vec![(
            application.to_string(),
            "ramon".to_owned(),
            "ofov display".to_owned()
        )]
    );
    let annotations: serde_json::Value = tx
        .query_one(
            "SELECT annotations FROM sequent_backend.applications WHERE id = $1",
            &[&application],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(annotations["signing_request_id"], json!(id));
    assert_eq!(annotations["signed_by"], json!([]));

    // The application changed meanwhile: refused.
    tx.execute(
        "UPDATE sequent_backend.applications SET status = 'REJECTED' WHERE id = $1",
        &[&application],
    )
    .await
    .unwrap();
    let progress = EffectProgress::default();
    assert_eq!(
        refused_code(approve(&tx, &request, &[], &voters(false), &progress).await),
        "application-changed"
    );
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn scheduled_dates_leave_protected_changes_to_people() {
    let w = world("scheduled-post").await;
    let scheduled = |status: VotingStatus| {
        let w = w.clone();
        async move {
            let mut client = w.pool.get().await.unwrap();
            let tx = client.transaction().await.unwrap();
            let skipped = scheduled_change_needs_signatures(
                &tx,
                &w.tenant.to_string(),
                &w.event.to_string(),
                Some(&w.post.to_string()),
                &status,
                "scheduled-1",
            )
            .await
            .unwrap();
            tx.commit().await.unwrap();
            skipped
        }
    };
    assert!(!scheduled(VotingStatus::OPEN).await);
    w.rule(
        SigningAction::OpenVoting,
        2,
        RequesterSigning::NotAllowed,
        Some(60),
    )
    .await;
    assert!(scheduled(VotingStatus::OPEN).await);
    assert!(!scheduled(VotingStatus::CLOSED).await);
    assert!(!scheduled(VotingStatus::PAUSED).await);
    let rows = w.outbox().await;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].4.as_deref(), Some("scheduled-event"));
    let (_, kind, event_type, log_type, _, description) = &rows[1];
    assert_eq!(kind, "SigningActionExecuted");
    assert_eq!(event_type, "SYSTEM");
    assert_eq!(log_type, "ERROR");
    assert!(description.contains("open voting"), "{description}");
}
