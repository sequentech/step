// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Signing keys kept in the platform's secrets, against a real PostgreSQL.
//! Run with `NOTIFIER_TEST_DATABASE_URL=… cargo test -p notifier --test
//! secrets -- --include-ignored`.

use chrono::Utc;
use notifier::keys::{testing, KeyAlgorithm, KeyConfig, KeyRing, SecretRef};
use notifier::secrets::SecretStore;
use uuid::Uuid;

const IGNORED: &str = "requires PostgreSQL";
const MASTER_SECRET: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
/// The secret table without its foreign keys, for a database that has no
/// tenants or election events.
const SECRET_TABLE: &str = "CREATE SCHEMA IF NOT EXISTS sequent_backend; \
    CREATE TABLE IF NOT EXISTS sequent_backend.secret ( \
        id uuid NOT NULL DEFAULT gen_random_uuid(), tenant_id uuid NOT NULL, \
        election_event_id uuid, labels jsonb, annotations jsonb, key text NOT NULL UNIQUE, \
        value bytea NOT NULL, created_at timestamptz DEFAULT now(), \
        PRIMARY KEY (id, tenant_id, key))";

async fn pool() -> deadpool_postgres::Pool {
    let mut config = deadpool_postgres::Config::new();
    config.url = Some(std::env::var("NOTIFIER_TEST_DATABASE_URL").expect(IGNORED));
    let pool = config
        .create_pool(
            Some(deadpool_postgres::Runtime::Tokio1),
            tokio_postgres::NoTls,
        )
        .unwrap();
    pool.get()
        .await
        .unwrap()
        .batch_execute(SECRET_TABLE)
        .await
        .unwrap();
    pool
}

#[tokio::test]
#[ignore = "requires PostgreSQL"]
async fn a_key_is_stored_encrypted_and_signs_when_loaded_from_the_secrets() {
    std::env::set_var("SECRETS_BACKEND", "EnvVarMasterSecret");
    std::env::set_var("MASTER_SECRET", MASTER_SECRET);
    let pool = pool().await;
    let secrets = SecretStore::new(pool.clone());
    let secret = SecretRef::for_key(Uuid::new_v4(), Uuid::new_v4(), "test-plugin", "key-1");
    let private_key = testing::generate(KeyAlgorithm::ES256);

    secrets.save(&secret, &private_key).await.unwrap();

    let stored: Vec<u8> = pool
        .get()
        .await
        .unwrap()
        .query_one(
            "SELECT value FROM sequent_backend.secret WHERE key = $1",
            &[&secret.key],
        )
        .await
        .unwrap()
        .get(0);
    let marker = b"PRIVATE KEY";
    assert!(!stored.windows(marker.len()).any(|window| window == marker));

    let config: KeyConfig = serde_json::from_value(serde_json::json!({
        "kid": "key-1",
        "alg": "ES256",
        "active_from": Utc::now(),
        "private_key_secret": secret,
    }))
    .unwrap();
    let loaded = KeyRing::load(&[config.clone()], &secrets).await.unwrap();
    let mut expected = KeyRing::default();
    expected
        .add(
            "key-1",
            KeyAlgorithm::ES256,
            config.active_from,
            &private_key,
        )
        .unwrap();
    assert_eq!(loaded.public_keys(), expected.public_keys());
    loaded
        .jws_sign_at(r#"{"a": 1}"#, Some("JWT"), Utc::now())
        .unwrap();

    // A stored key is never replaced, and one that is missing is an error.
    assert!(secrets.save(&secret, &private_key).await.is_err());
    let missing = SecretRef::for_key(secret.tenant_id, Uuid::new_v4(), "test-plugin", "key-1");
    assert!(secrets.read(&missing).await.is_err());
}
