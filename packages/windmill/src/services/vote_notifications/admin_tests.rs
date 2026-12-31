// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What an administrator saves and reads, against the database of
//! [`super::test_fixture`].

use super::admin::{counts, save_settings, stored_settings, Counts, SaveError, StoredSettings};
use super::settings::MIN_RETRY_WINDOW_SECS;
use super::status::{State, Status};
use super::test_fixture::{one_key, Fixture, DAY};
use crate::services::cast_votes::CastVoteStatus;
use serde_json::{json, Value};
use uuid::Uuid;

async fn save(
    fixture: &Fixture,
    tenant: &Uuid,
    settings: &Value,
) -> Result<StoredSettings, SaveError> {
    let mut client = fixture.pool.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    let saved = save_settings(&transaction, tenant, settings).await?;
    transaction.commit().await.unwrap();
    Ok(saved)
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn settings_are_saved_only_when_a_notification_could_be_sent_with_them() {
    let fixture = Fixture::new("http://receiver.invalid/", one_key(), DAY).await;
    let mut changed = fixture.stored_settings().await;
    changed["policy"] = json!("disabled");
    assert_eq!(
        save(&fixture, &fixture.tenant, &changed)
            .await
            .unwrap()
            .settings,
        changed
    );
    assert_eq!(fixture.stored_settings().await, changed);
    assert!(!fixture.is_enabled(&fixture.tenant).await);

    // Refused: an unknown field, no webhook, a key the secrets do not have.
    let mut unknown = changed.clone();
    unknown["extra"] = json!(1);
    let mut no_webhook = changed.clone();
    no_webhook.as_object_mut().unwrap().remove("webhook");
    let mut missing_key = changed.clone();
    missing_key["keys"][0]["kid"] = json!("key-missing");
    for refused in [unknown, no_webhook, missing_key, json!("not json")] {
        assert!(
            matches!(
                save(&fixture, &fixture.tenant, &refused).await,
                Err(SaveError::Invalid(_))
            ),
            "{refused}"
        );
    }
    assert_eq!(fixture.stored_settings().await, changed);
    assert!(matches!(
        save(
            &fixture,
            &Uuid::new_v4(),
            &json!({"webhook": changed["webhook"]})
        )
        .await,
        Err(SaveError::NoTenant)
    ));

    // They are read back with the public keys of their keys.
    let mut client = fixture.pool.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    let read = stored_settings(&transaction, &fixture.tenant)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(read.settings, changed);
    assert_eq!(read.keys, fixture.public_keys);
    // A key the secrets do not have is left out, and the others are read.
    let mut with_missing = changed.clone();
    let mut missing = changed["keys"][0].clone();
    missing["kid"] = json!("key-missing");
    with_missing["keys"].as_array_mut().unwrap().push(missing);
    fixture.store_settings(Some(with_missing.clone())).await;
    let read = stored_settings(&transaction, &fixture.tenant)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(read.settings, with_missing);
    assert_eq!(read.keys, fixture.public_keys);
    assert!(stored_settings(&transaction, &Uuid::new_v4())
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn settings_no_notification_could_be_sent_with_can_only_turn_them_off() {
    let fixture = Fixture::new("http://receiver.invalid/", one_key(), DAY).await;
    let stored = fixture.stored_settings().await;
    for (field, value) in [
        ("/webhook/endpoint", json!("ftp://receiver.invalid/")),
        ("/retry_window_secs", json!(MIN_RETRY_WINDOW_SECS - 1)),
    ] {
        let mut settings = stored.clone();
        *settings.pointer_mut(field).unwrap() = value;
        let refused = save(&fixture, &fixture.tenant, &settings).await;
        assert!(matches!(refused, Err(SaveError::Invalid(_))), "{refused:?}");

        // Stored since before it was refused, they are read with their keys.
        fixture.store_settings(Some(settings.clone())).await;
        let mut client = fixture.pool.get().await.unwrap();
        let transaction = client.transaction().await.unwrap();
        let read = stored_settings(&transaction, &fixture.tenant).await;
        assert_eq!(read.unwrap().unwrap().keys, fixture.public_keys, "{field}");
        settings["policy"] = json!("disabled");
        let saved = save(&fixture, &fixture.tenant, &settings).await.unwrap();
        assert_eq!(saved.settings, settings);
        assert!(!fixture.is_enabled(&fixture.tenant).await);
    }
}

/// As after the database is restored where the platform's secrets are others.
#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn a_stored_key_that_has_lost_its_secret_does_not_stop_a_save() {
    let fixture = Fixture::new("http://receiver.invalid/", one_key(), DAY).await;
    let mut stored = fixture.stored_settings().await;
    let mut lost = stored["keys"][0].clone();
    lost["kid"] = json!("key-lost");
    stored["keys"].as_array_mut().unwrap().push(lost);
    let mut disabled = stored.clone();
    disabled["policy"] = json!("disabled");

    // Also while the stored settings cannot be read in full.
    let mut unreadable = stored.clone();
    unreadable["extra"] = json!(1);
    for before in [stored, unreadable] {
        fixture.store_settings(Some(before)).await;
        let saved = save(&fixture, &fixture.tenant, &disabled).await.unwrap();
        assert_eq!(saved.settings, disabled);
        assert_eq!(saved.keys, fixture.public_keys);
        assert!(!fixture.is_enabled(&fixture.tenant).await);
    }

    // It is refused once it is changed.
    let mut changed = disabled.clone();
    changed["keys"][1]["active_from"] = json!("2100-01-01T00:00:00Z");
    let refused = save(&fixture, &fixture.tenant, &changed).await;
    assert!(matches!(refused, Err(SaveError::Invalid(_))), "{refused:?}");
    // So is a second entry with the ID of a key, changed or not.
    let (key, lost) = (&disabled["keys"][0], &disabled["keys"][1]);
    let mut changed = key.clone();
    changed["active_from"] = json!("2100-01-01T00:00:00Z");
    for keys in [[key, &changed], [key, key], [lost, lost]] {
        let mut twice = disabled.clone();
        twice["keys"] = json!(keys);
        let refused = save(&fixture, &fixture.tenant, &twice).await;
        assert!(matches!(refused, Err(SaveError::Invalid(_))), "{refused:?}");
    }
    assert_eq!(fixture.stored_settings().await, disabled);
}

/// They were in the tenant's other settings before they had a column.
#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn the_settings_move_to_their_column_and_back() {
    const UP: &str = include_str!("../../../../../hasura/migrations/backend-db/1798635600000_tenant_vote_notification_settings/up.sql");
    const DOWN: &str = include_str!("../../../../../hasura/migrations/backend-db/1798635600000_tenant_vote_notification_settings/down.sql");
    let fixture = Fixture::new("http://receiver.invalid/", one_key(), DAY).await;
    let stored = fixture.stored_settings().await;
    let mut client = fixture.pool.get().await.unwrap();
    // It is never committed.
    let transaction = client.transaction().await.unwrap();
    let others = async || -> Value {
        transaction
            .query_one(
                "SELECT settings FROM sequent_backend.tenant WHERE id = $1",
                &[&fixture.tenant],
            )
            .await
            .unwrap()
            .get(0)
    };
    transaction
        .execute(
            "UPDATE sequent_backend.tenant SET settings = $2 WHERE id = $1",
            &[&fixture.tenant, &json!({"other": "x"})],
        )
        .await
        .unwrap();

    transaction.batch_execute(DOWN).await.unwrap();
    assert_eq!(
        others().await,
        json!({"other": "x", "vote_notification": stored})
    );
    transaction.batch_execute(UP).await.unwrap();
    assert_eq!(others().await, json!({"other": "x"}));
    let read = stored_settings(&transaction, &fixture.tenant)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(read.settings, stored);
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn the_notifications_of_an_election_event_are_counted_by_status() {
    let fixture = Fixture::new("http://receiver.invalid/", one_key(), DAY).await;
    let other = fixture.another_event().await;
    let first = fixture.vote("voter-1", fixture.election).await;
    fixture.vote("voter-2", fixture.election).await;
    for (voter, status) in [
        ("voter-3", Status::Delivered),
        ("voter-4", Status::Failed),
        ("voter-5", Status::Expired),
        ("voter-6", Status::NotDue),
        ("voter-7", Status::NotDue),
    ] {
        let vote = fixture.vote(voter, fixture.election).await;
        fixture.set_state(vote, &State::settled(status, None)).await;
    }
    // Two were cast while notifications were off, and one of them was
    // discarded. The votes of another election event are not counted.
    for (voter, status) in [
        ("voter-8", CastVoteStatus::Valid),
        ("voter-9", CastVoteStatus::Discarded),
    ] {
        let vote = fixture.vote_as(voter, fixture.election, status).await;
        fixture.set_state(vote, &State::default()).await;
    }
    other.vote("voter-1", other.election).await;
    fixture.age(first, 600.0).await;

    let mut client = fixture.pool.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    let read = counts(&transaction, &fixture.tenant, &fixture.event)
        .await
        .unwrap();
    let oldest = read.oldest_pending.unwrap();
    assert!((chrono::Utc::now() - oldest).num_seconds() >= 600);
    assert_eq!(
        read,
        Counts {
            pending: 2,
            delivered: 1,
            failed: 1,
            expired: 1,
            not_due: 2,
            off: 1,
            oldest_pending: Some(oldest),
        }
    );
}
