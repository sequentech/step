// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The check an election event import runs before reading anything, against
//! the migrated schema: a signed package verified with the tenant's trust,
//! anti-rollback against what the tenant imported, revocation lists it has
//! seen, and an unsigned file where the tenant requires signatures. The
//! certificates come from the signing tests' OpenSSL PKI: an RSA and an EC
//! approver, and an EC package signing key.

#[path = "support/browser_admission_fixture.rs"]
mod browser_admission_fixture;
#[path = "support/schema.rs"]
mod schema;
#[path = "support/signing_pki.rs"]
#[allow(dead_code)]
mod signing_pki;

use std::collections::BTreeMap;
use std::io::Write;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use deadpool_postgres::Transaction;
use openssl::x509::X509Crl;
use sequent_core::election_config::archive::{zip, Artifact};
use sequent_core::election_config::manifest::{
    approval_payload, file_entries, package, sha256_hex, Approval, ConfigurationRevision, Content,
    Manifest, ManifestFormat, Produced, ReportFormat, ReportSetting,
};
use sequent_core::signing::SignatureAlgorithm;
use serde_json::json;
use signing_pki::{crl, crl_number, crl_with, ec_key, issued, pki_now, Issued, Pki, Spec};
use std::time::Duration;
use tempfile::NamedTempFile;
use uuid::Uuid;
use windmill::postgres::configuration_packages;
use windmill::postgres::document::get_event_or_tenant_document_names;
use windmill::postgres::reports::ReportType;
use windmill::services::import::configuration_package::{admit_document, record};
use windmill::services::import::configuration_package_schedule::{
    verified_schedule, PackageScheduleError,
};
use windmill::services::import::rejection::problems_of;
use windmill::services::reports::report_variables::{
    configuration_stamp, configuration_stamp_without_template,
};

const SIGNING_KEY_SERIAL: u32 = 4001;

fn signing_key() -> &'static Issued {
    static KEY: std::sync::OnceLock<Issued> = std::sync::OnceLock::new();
    KEY.get_or_init(|| {
        issued(
            &Spec::signer(
                &[
                    ("O", "Election Commission"),
                    ("CN", "Configuration Signing Key"),
                ],
                SIGNING_KEY_SERIAL,
            ),
            ec_key(),
            Some(&Pki::get().individual_ca),
        )
    })
}

fn chain(leaf: &Issued) -> String {
    format!("{}{}", leaf.pem(), Pki::get().individual_ca.pem())
}

fn members() -> Vec<Artifact> {
    vec![
        Artifact {
            name: "official_election_setup.zip".to_string(),
            bytes: zip(&[Artifact {
                name: "export_election_event-1.json".to_string(),
                bytes: b"{}\n".to_vec(),
            }])
            .unwrap(),
        },
        Artifact {
            name: "blueprint.json".to_string(),
            bytes: b"{\"version\":4}".to_vec(),
        },
    ]
}

fn approval(
    manifest: &Manifest,
    who: &Issued,
    name: &str,
    algorithm: SignatureAlgorithm,
) -> Approval {
    let payload = approval_payload(
        &manifest.configuration.external_id,
        manifest.configuration.revision,
        &manifest.content_sha256,
    )
    .unwrap();
    Approval {
        name: name.to_string(),
        role: "approver".to_string(),
        signed_at: chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        algorithm,
        certificate_chain: chain(who),
        signature: STANDARD.encode(who.sign(payload.as_bytes())),
        signer_id: None,
    }
}

fn signed_package(revision: u64) -> Vec<u8> {
    signed_package_with_reports(revision, Vec::new())
}

fn signed_package_with_reports(revision: u64, reports: Vec<ReportSetting>) -> Vec<u8> {
    package_signed_by(revision, reports, signing_key(), Vec::new())
}

/// A package signed with `key`, whose manifest carries `revocation_lists`
/// (PEM).
fn package_signed_by(
    revision: u64,
    reports: Vec<ReportSetting>,
    key: &Issued,
    revocation_lists: Vec<String>,
) -> Vec<u8> {
    package_signed_with_design_algorithm(
        revision,
        reports,
        key,
        revocation_lists,
        Default::default(),
    )
}

fn package_signed_with_design_algorithm(
    revision: u64,
    reports: Vec<ReportSetting>,
    key: &Issued,
    revocation_lists: Vec<String>,
    ballot_design_digest_algorithm: sequent_core::election_config::design::DesignDigestAlgorithm,
) -> Vec<u8> {
    package_of_members(
        revision,
        reports,
        key,
        revocation_lists,
        ballot_design_digest_algorithm,
        &members(),
    )
}

/// A package signed with `key` that carries `members`.
fn package_of_members(
    revision: u64,
    reports: Vec<ReportSetting>,
    key: &Issued,
    revocation_lists: Vec<String>,
    ballot_design_digest_algorithm: sequent_core::election_config::design::DesignDigestAlgorithm,
    members: &[Artifact],
) -> Vec<u8> {
    let content = Content {
        files: file_entries(members).unwrap(),
        ballot_design_digest_algorithm,
        ballot_designs: Vec::new(),
        reports,
        companion_events: Vec::new(),
    };
    let mut manifest = Manifest {
        format: ManifestFormat::V1,
        configuration: ConfigurationRevision {
            external_id: "ov-2028".to_string(),
            name: "Overseas Voting 2028".to_string(),
            revision,
            previous: None,
        },
        content_sha256: content.sha256().unwrap(),
        content,
        approvals: Vec::new(),
        produced: Produced {
            at: chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
            custodian: "Key Custodian".to_string(),
            key_label: "configuration-signing".to_string(),
            producer: BTreeMap::new(),
        },
        revocation_lists,
        signing: None,
    };
    let pki = Pki::get();
    manifest.approvals = vec![
        approval(
            &manifest,
            &pki.maria,
            "Maria Santos",
            SignatureAlgorithm::RsaPkcs1Sha256,
        ),
        approval(
            &manifest,
            &pki.jose,
            "Jose Reyes",
            SignatureAlgorithm::EcdsaP256Sha256,
        ),
    ];
    let bytes = manifest.to_bytes().unwrap();
    package(
        "ov-2028.zip",
        members,
        &bytes,
        &key.sign(&bytes),
        &chain(key),
    )
    .unwrap()
    .bytes
}

fn file_of(bytes: &[u8]) -> NamedTempFile {
    let mut file = NamedTempFile::new().unwrap();
    file.write_all(bytes).unwrap();
    file
}

async fn tenant(tx: &Transaction<'_>, policy: &str) -> String {
    let id = Uuid::new_v4();
    // Only the setter's transaction may write configuration_signing.
    windmill::postgres::tenant::allow_configuration_signing_change(tx, &id.to_string())
        .await
        .unwrap();
    let root = Pki::get().root.pem();
    tx.execute(
        "INSERT INTO sequent_backend.tenant (id, slug, settings) VALUES ($1, $2, $3)",
        &[
            &id,
            &format!("tenant-{id}"),
            &json!({"configuration_signing": {
                "policy": policy,
                "package_roots": root,
                "staff_roots": root,
                "required_approvals": 2,
            }}),
        ],
    )
    .await
    .unwrap();
    id.to_string()
}

fn ids(error: &anyhow::Error) -> Vec<String> {
    problems_of(error)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|problem| problem.id)
        .collect()
}

#[tokio::test]
async fn a_signed_package_is_replaced_by_its_importable_archive() {
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let tenant = tenant(&tx, "required").await;

    let (file, package) = admit_document(&tx, &tenant, file_of(&signed_package(1)))
        .await
        .unwrap();
    let package = package.expect("a verified package");
    assert_eq!(std::fs::read(file.path()).unwrap(), members()[0].bytes);
    assert_eq!(package.approvers.len(), 2);
    assert_eq!(package.manifest.configuration.revision, 1);
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn the_same_package_twice_and_an_older_revision_are_refused() {
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let tenant = tenant(&tx, "required").await;
    let event = Uuid::new_v4().to_string();

    // One package, offered twice: signatures and times differ between
    // packages built separately.
    let second_bytes = signed_package(2);
    let (_, second) = admit_document(&tx, &tenant, file_of(&second_bytes))
        .await
        .unwrap();
    record(&tx, &tenant, &event, &second.unwrap())
        .await
        .unwrap();

    let again = admit_document(&tx, &tenant, file_of(&second_bytes))
        .await
        .unwrap_err();
    assert_eq!(ids(&again), vec!["package.already-imported"]);
    let older = admit_document(&tx, &tenant, file_of(&signed_package(1)))
        .await
        .unwrap_err();
    assert_eq!(ids(&older), vec!["package.rollback"]);
    assert!(admit_document(&tx, &tenant, file_of(&signed_package(3)))
        .await
        .is_ok());

    let (manifest, digest) = configuration_packages::manifest_of_event(&tx, &tenant, &event)
        .await
        .unwrap()
        .expect("the event's package");
    assert_eq!(manifest.configuration.revision, 2);
    assert_eq!(digest.len(), 64);
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn a_revocation_list_the_tenant_has_seen_applies_to_later_imports() {
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let tenant = tenant(&tx, "required").await;
    let ca = &Pki::get().individual_ca;
    configuration_packages::remember_revocation_lists(
        &tx,
        &tenant,
        &[crl_with(
            ca,
            &ca.key,
            &[SIGNING_KEY_SERIAL],
            pki_now() - 86_400,
            Some(pki_now() + 6 * 86_400),
            &[crl_number(1)],
        )],
    )
    .await
    .unwrap();

    let refused = admit_document(&tx, &tenant, file_of(&signed_package(1)))
        .await
        .unwrap_err();
    assert_eq!(ids(&refused), vec!["package.revoked-signer"]);
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn a_revocation_arrives_in_the_next_package_and_the_revoked_keys_packages_are_refused() {
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    // The tenant starts with the root certificate and nothing else.
    let tenant = tenant(&tx, "required").await;
    let ca = &Pki::get().individual_ca;
    let replacement = issued(
        &Spec::signer(
            &[
                ("O", "Election Commission"),
                ("CN", "Configuration Signing Key 2"),
            ],
            SIGNING_KEY_SERIAL + 1,
        ),
        ec_key(),
        Some(ca),
    );

    let first = signed_package(1);
    let (_, admitted) = admit_document(&tx, &tenant, file_of(&first)).await.unwrap();
    record(
        &tx,
        &tenant,
        &Uuid::new_v4().to_string(),
        &admitted.unwrap(),
    )
    .await
    .unwrap();
    assert!(configuration_packages::revocation_lists(&tx, &tenant)
        .await
        .unwrap()
        .is_empty());

    // The next package is signed with the replacement key and carries the
    // list that revokes the first key's certificate.
    let list = crl_with(
        ca,
        &ca.key,
        &[SIGNING_KEY_SERIAL],
        pki_now() - 86_400,
        Some(pki_now() + 6 * 86_400),
        &[crl_number(1)],
    );
    let pem = String::from_utf8(X509Crl::from_der(&list).unwrap().to_pem().unwrap()).unwrap();
    let second = package_signed_by(2, Vec::new(), &replacement, vec![pem]);
    let (_, admitted) = admit_document(&tx, &tenant, file_of(&second))
        .await
        .unwrap();
    let admitted = admitted.expect("a verified package");
    assert_eq!(admitted.manifest.configuration.revision, 2);

    // Until that package is imported the tenant has not seen the list.
    assert!(admit_document(&tx, &tenant, file_of(&signed_package(3)))
        .await
        .is_ok());
    record(&tx, &tenant, &Uuid::new_v4().to_string(), &admitted)
        .await
        .unwrap();
    assert_eq!(
        configuration_packages::revocation_lists(&tx, &tenant)
            .await
            .unwrap(),
        vec![list]
    );

    let later = admit_document(&tx, &tenant, file_of(&signed_package(3)))
        .await
        .unwrap_err();
    assert_eq!(ids(&later), vec!["package.revoked-signer"]);
    let earlier = admit_document(&tx, &tenant, file_of(&first))
        .await
        .unwrap_err();
    assert_eq!(ids(&earlier), vec!["package.revoked-signer"]);

    // The replacement key keeps signing, and another tenant that has not
    // imported the list is not affected.
    let next = package_signed_by(3, Vec::new(), &replacement, Vec::new());
    assert!(admit_document(&tx, &tenant, file_of(&next)).await.is_ok());
    let elsewhere = self::tenant(&tx, "required").await;
    assert!(admit_document(&tx, &elsewhere, file_of(&first))
        .await
        .is_ok());
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn a_revocation_list_that_cannot_be_read_is_refused_not_skipped() {
    // Without a CRL number, which RFC 5280 requires: skipping it would let
    // a key it revokes keep signing without anyone being told.
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let tenant = tenant(&tx, "required").await;
    configuration_packages::remember_revocation_lists(
        &tx,
        &tenant,
        &[crl(&Pki::get().individual_ca, &[SIGNING_KEY_SERIAL])],
    )
    .await
    .unwrap();

    let refused = admit_document(&tx, &tenant, file_of(&signed_package(1)))
        .await
        .unwrap_err();
    assert_eq!(ids(&refused), vec!["package.unreadable-revocation-list"]);
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn an_unsigned_file_imports_only_where_signatures_are_optional() {
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let plain = zip(&members()).unwrap();

    let optional = tenant(&tx, "optional").await;
    let (file, package) = admit_document(&tx, &optional, file_of(&plain))
        .await
        .unwrap();
    assert!(package.is_none());
    assert_eq!(std::fs::read(file.path()).unwrap(), plain);

    let required = tenant(&tx, "required").await;
    let refused = admit_document(&tx, &required, file_of(&plain))
        .await
        .unwrap_err();
    assert_eq!(ids(&refused), vec!["package.unsigned"]);
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn a_tenant_without_the_setting_imports_unsigned_files_as_before() {
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let id = Uuid::new_v4();
    tx.execute(
        "INSERT INTO sequent_backend.tenant (id, slug) VALUES ($1, $2)",
        &[&id, &format!("tenant-{id}")],
    )
    .await
    .unwrap();
    let plain = zip(&members()).unwrap();
    let (_, package) = admit_document(&tx, &id.to_string(), file_of(&plain))
        .await
        .unwrap();
    assert!(package.is_none());

    // A signed package is still checked, and with no trust it is refused.
    let refused = admit_document(&tx, &id.to_string(), file_of(&signed_package(1)))
        .await
        .unwrap_err();
    assert_eq!(ids(&refused), vec!["package.untrusted-signer"]);
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn an_import_waits_for_the_tenants_import_in_progress() {
    // Two connections, as two import tasks have. The tenant is committed so
    // both see it.
    let pool = schema::pool().await;
    let mut setup = pool.get().await.unwrap();
    let setup_tx = setup.transaction().await.unwrap();
    let tenant = tenant(&setup_tx, "required").await;
    setup_tx.commit().await.unwrap();

    let mut first = pool.get().await.unwrap();
    let mut second = pool.get().await.unwrap();
    let first_tx = first.transaction().await.unwrap();
    let (_, newer) = admit_document(&first_tx, &tenant, file_of(&signed_package(2)))
        .await
        .unwrap();

    let second_tx = second.transaction().await.unwrap();
    let older = admit_document(&second_tx, &tenant, file_of(&signed_package(1)));
    tokio::pin!(older);
    assert!(
        tokio::time::timeout(Duration::from_millis(500), &mut older)
            .await
            .is_err(),
        "the second import was admitted while the first had not finished"
    );

    record(
        &first_tx,
        &tenant,
        &Uuid::new_v4().to_string(),
        &newer.unwrap(),
    )
    .await
    .unwrap();
    first_tx.commit().await.unwrap();

    let refused = older.await.unwrap_err();
    assert_eq!(ids(&refused), vec!["package.rollback"]);
}

/// An unsigned import takes the tenant's import lock too: it can't read the
/// signing policy while another import, or a change of the policy, is under
/// way, so it is judged by the policy in force once it runs.
#[tokio::test]
async fn an_unsigned_import_waits_for_the_import_before_it_and_reads_the_policy_after_it() {
    let pool = schema::pool().await;
    let mut setup = pool.get().await.unwrap();
    let setup_tx = setup.transaction().await.unwrap();
    let tenant = tenant(&setup_tx, "optional").await;
    setup_tx.commit().await.unwrap();

    let mut first = pool.get().await.unwrap();
    let first_tx = first.transaction().await.unwrap();
    admit_document(&first_tx, &tenant, file_of(&signed_package(1)))
        .await
        .unwrap();

    // Under the optional policy an unsigned file would import; it waits.
    let mut second = pool.get().await.unwrap();
    let waiting_tenant = tenant.clone();
    let waiting = tokio::spawn(async move {
        let tx = second.transaction().await.unwrap();
        let plain = zip(&members()).unwrap();
        admit_document(&tx, &waiting_tenant, file_of(&plain))
            .await
            .map(|(_, package)| package.is_some())
            .map_err(|error| ids(&error))
    });
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert!(!waiting.is_finished(), "the unsigned import did not wait");

    // Meanwhile the tenant's policy becomes required, through the setter's
    // own write, in the transaction that holds the lock.
    let required = json!({
        "policy": "required",
        "package_roots": Pki::get().root.pem(),
        "staff_roots": Pki::get().root.pem(),
        "required_approvals": 2,
    });
    windmill::postgres::tenant::write_configuration_signing(&first_tx, &tenant, &required)
        .await
        .unwrap();
    first_tx.commit().await.unwrap();

    let outcome = tokio::time::timeout(Duration::from_secs(10), waiting)
        .await
        .expect("the unsigned import ran once the lock was free")
        .unwrap();
    assert_eq!(outcome, Err(vec!["package.unsigned".to_string()]));
}

/// While an unsigned import runs, the tenant's policy can't change.
#[tokio::test]
async fn the_policy_does_not_change_under_a_running_unsigned_import() {
    use sequent_core::election_config::package_verify::{
        ConfigurationSigning, ConfigurationSigningPolicy,
    };
    use windmill::services::configuration_signing::{save, SaveOutcome};
    let pool = schema::pool().await;
    let mut setup = pool.get().await.unwrap();
    let setup_tx = setup.transaction().await.unwrap();
    let tenant = tenant(&setup_tx, "optional").await;
    setup_tx.commit().await.unwrap();

    let mut importer = pool.get().await.unwrap();
    let import_tx = importer.transaction().await.unwrap();
    let (_, package) = admit_document(&import_tx, &tenant, file_of(&zip(&members()).unwrap()))
        .await
        .unwrap();
    assert!(package.is_none());

    let mut admin = pool.get().await.unwrap();
    let admin_tx = admin.transaction().await.unwrap();
    let strict = ConfigurationSigning {
        policy: ConfigurationSigningPolicy::Required,
        package_roots: Pki::get().root.pem(),
        staff_roots: Pki::get().root.pem(),
        required_approvals: 2,
        ..ConfigurationSigning::default()
    };
    let outcome = save(&admin_tx, &tenant, &strict, chrono::Utc::now())
        .await
        .unwrap();
    assert!(matches!(outcome, SaveOutcome::Busy), "{outcome:?}");
    drop(admin_tx);
    import_tx.rollback().await.unwrap();
}

async fn event(tx: &Transaction<'_>, tenant: &str) -> String {
    let id = Uuid::new_v4();
    tx.execute(
        "INSERT INTO sequent_backend.election_event (id, tenant_id, encryption_protocol)
         VALUES ($1, $2, 'RSA256')",
        &[&id, &Uuid::parse_str(tenant).unwrap()],
    )
    .await
    .unwrap();
    id.to_string()
}

async fn document(tx: &Transaction<'_>, tenant: &str, event: Option<&str>, name: &str) -> String {
    let id = Uuid::new_v4();
    tx.execute(
        "INSERT INTO sequent_backend.document (id, tenant_id, election_event_id, name)
         VALUES ($1, $2, $3, $4)",
        &[
            &id,
            &Uuid::parse_str(tenant).unwrap(),
            &event.map(|event| Uuid::parse_str(event).unwrap()),
            &name,
        ],
    )
    .await
    .unwrap();
    id.to_string()
}

#[tokio::test]
async fn private_configuration_staging_is_withheld_without_affecting_ordinary_documents() {
    use windmill::postgres::document::get_document;
    use windmill::services::documents::{get_document_url, ordinary_document_url_allowed};

    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let tenant_id = tenant(&tx, "optional").await;
    let other_tenant = tenant(&tx, "optional").await;
    let staged = document(&tx, &tenant_id, None, "delivery.zip").await;
    let ordinary = document(&tx, &tenant_id, None, "delivery.zip").await;
    tx.execute(
        "INSERT INTO sequent_backend.configuration_package_staging (tenant_id, document_id)
         VALUES ($1, $2)",
        &[
            &Uuid::parse_str(&tenant_id).unwrap(),
            &Uuid::parse_str(&staged).unwrap(),
        ],
    )
    .await
    .unwrap();

    let ordinary = get_document(&tx, &tenant_id, None, &ordinary)
        .await
        .unwrap()
        .unwrap();
    assert!(ordinary_document_url_allowed(&tx, &tenant_id, &ordinary)
        .await
        .unwrap());
    // No S3 client is contacted for the protected row.
    assert!(get_document_url(&tx, &tenant_id, None, &staged)
        .await
        .unwrap()
        .is_none());
    assert!(get_document_url(&tx, &other_tenant, None, &staged)
        .await
        .unwrap()
        .is_none());
}

async fn staged_row(tx: &Transaction<'_>, tenant: &str, uploaded_by: Option<&str>) -> Uuid {
    let document = Uuid::parse_str(&document(tx, tenant, None, "delivery.zip").await).unwrap();
    tx.execute(
        "INSERT INTO sequent_backend.configuration_package_staging (tenant_id, document_id, uploaded_by)
         VALUES ($1, $2, $3)",
        &[&Uuid::parse_str(tenant).unwrap(), &document, &uploaded_by],
    )
    .await
    .unwrap();
    document
}

#[tokio::test]
async fn sealed_staging_keys_are_owner_bound_consumed_on_publish_and_never_downgrade() {
    use windmill::services::documents::publish_unwrapped_pointer;
    use windmill::services::import::configuration_package_credentials::{
        lock_staging, lock_staging_sealed, stage_unwrap_key, sweep_expired_unwrap_keys,
    };

    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let tenant_id = tenant(&tx, "optional").await;
    let tenant = Uuid::parse_str(&tenant_id).unwrap();
    let now = chrono::DateTime::from_timestamp(1_720_000_000, 0).unwrap();
    let expires_at = now + chrono::Duration::minutes(60);
    let legacy = staged_row(&tx, &tenant_id, Some("owner")).await;
    let owned = staged_row(&tx, &tenant_id, Some("owner")).await;
    let abandoned = staged_row(&tx, &tenant_id, Some("owner")).await;
    let dummy_ciphertext = b"unreadable encrypted recipient fixture";
    assert!(
        stage_unwrap_key(&tx, &tenant, &owned, "other", dummy_ciphertext, expires_at)
            .await
            .is_err()
    );
    for staged in [owned, abandoned] {
        stage_unwrap_key(&tx, &tenant, &staged, "owner", dummy_ciphertext, expires_at)
            .await
            .unwrap();
    }
    assert!(lock_staging(&tx, &tenant, &legacy, "owner").await.is_ok());
    assert!(lock_staging_sealed(&tx, &tenant, &legacy, "owner", now)
        .await
        .is_err());
    assert!(lock_staging(&tx, &tenant, &owned, "owner").await.is_err());
    let pending = tx.query_one(
        "SELECT uploaded_by, unwrap_owner FROM sequent_backend.configuration_package_staging WHERE document_id = $1",
        &[&owned],
    ).await.unwrap();
    // A pre-upgrade direct route sees no matching uploader either.
    assert_eq!(pending.get::<_, Option<String>>(0), None);
    assert_eq!(pending.get::<_, String>(1), "owner");
    assert!(lock_staging_sealed(&tx, &tenant, &owned, "other", now)
        .await
        .is_err());
    assert!(
        lock_staging_sealed(&tx, &Uuid::new_v4(), &owned, "owner", now)
            .await
            .is_err()
    );
    assert_eq!(
        lock_staging_sealed(&tx, &tenant, &owned, "owner", now)
            .await
            .unwrap(),
        (dummy_ciphertext.to_vec(), expires_at)
    );
    // A wrong password must not lose the active key; the shared unwrap
    // workflow only changes state when publication succeeds.
    assert!(lock_staging_sealed(&tx, &tenant, &owned, "owner", now)
        .await
        .is_ok());

    let sibling = Uuid::new_v4();
    publish_unwrapped_pointer(&tx, tenant, owned, sibling, expires_at)
        .await
        .unwrap();
    let on_disk = tx.query_one(
        "SELECT unwrapped_id, unwrap_key_ciphertext, uploaded_by FROM sequent_backend.configuration_package_staging WHERE document_id = $1",
        &[&owned],
    ).await.unwrap();
    assert_eq!(on_disk.get::<_, Option<Uuid>>(0), Some(sibling));
    assert_eq!(on_disk.get::<_, Option<Vec<u8>>>(1), None);
    assert_eq!(on_disk.get::<_, String>(2), "owner");
    assert!(lock_staging_sealed(&tx, &tenant, &owned, "owner", now)
        .await
        .is_err());

    assert_eq!(sweep_expired_unwrap_keys(&tx, now, 100).await.unwrap(), 0);
    assert!(
        lock_staging_sealed(&tx, &tenant, &abandoned, "owner", expires_at)
            .await
            .is_err()
    );
    assert_eq!(
        sweep_expired_unwrap_keys(&tx, expires_at, 100)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        sweep_expired_unwrap_keys(&tx, expires_at, 100)
            .await
            .unwrap(),
        0
    );
    // Expired and swept is still sealed-only, not an invitation to downgrade.
    assert!(lock_staging(&tx, &tenant, &abandoned, "owner")
        .await
        .is_err());
}

#[tokio::test]
async fn server_unwrap_is_bound_to_the_uploader_publishes_once_and_expires() {
    use windmill::services::documents::publish_unwrapped_pointer;
    use windmill::services::import::configuration_package_credentials::{
        lock_staging, sweep_expired, ALREADY_STAGED, NOT_STAGING, NOT_UPLOADER,
    };

    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let tenant_id = tenant(&tx, "optional").await;
    let tenant = Uuid::parse_str(&tenant_id).unwrap();
    let other_tenant = Uuid::parse_str(&self::tenant(&tx, "optional").await).unwrap();
    let staged = staged_row(&tx, &tenant_id, Some("subject-a")).await;
    let legacy = staged_row(&tx, &tenant_id, None).await;
    let refused = |error: anyhow::Error| error.to_string();

    // Actor binding: only the recorded uploader, never another admin or tenant.
    lock_staging(&tx, &tenant, &staged, "subject-a")
        .await
        .unwrap();
    assert_eq!(
        refused(
            lock_staging(&tx, &tenant, &staged, "subject-b")
                .await
                .unwrap_err()
        ),
        NOT_UPLOADER
    );
    assert_eq!(
        refused(
            lock_staging(&tx, &other_tenant, &staged, "subject-a")
                .await
                .unwrap_err()
        ),
        NOT_STAGING
    );
    // Rows staged before uploaders were recorded stay browser-only (V1).
    assert_eq!(
        refused(
            lock_staging(&tx, &tenant, &legacy, "subject-a")
                .await
                .unwrap_err()
        ),
        NOT_UPLOADER
    );

    // The sibling pointer publishes once; never for an uploader-less row.
    let now = chrono::Utc::now();
    let later = now + chrono::Duration::hours(12);
    let sibling = Uuid::new_v4();
    publish_unwrapped_pointer(&tx, tenant, staged, sibling, later)
        .await
        .unwrap();
    assert!(
        publish_unwrapped_pointer(&tx, tenant, staged, Uuid::new_v4(), later)
            .await
            .is_err()
    );
    assert!(
        publish_unwrapped_pointer(&tx, tenant, legacy, Uuid::new_v4(), later)
            .await
            .is_err()
    );
    assert!(
        publish_unwrapped_pointer(&tx, other_tenant, staged, Uuid::new_v4(), later)
            .await
            .is_err()
    );
    // Once unwrapped, even the uploader can't unwrap again.
    assert_eq!(
        refused(
            lock_staging(&tx, &tenant, &staged, "subject-a")
                .await
                .unwrap_err()
        ),
        ALREADY_STAGED
    );

    // TTL cleanup: nothing before expiry; this tenant's entry at expiry.
    assert_eq!(sweep_expired(&tx, &tenant, now).await.unwrap(), 0);
    assert_eq!(sweep_expired(&tx, &other_tenant, later).await.unwrap(), 0);
    assert_eq!(sweep_expired(&tx, &tenant, later).await.unwrap(), 1);
    let row = tx
        .query_one(
            "SELECT unwrapped_id, credentials_expires_at
             FROM sequent_backend.configuration_package_staging WHERE document_id = $1",
            &[&staged],
        )
        .await
        .unwrap();
    // The signed ZIP stays published; only the credentials expired.
    assert_eq!(row.get::<_, Option<Uuid>>(0), Some(sibling));
    assert_eq!(row.get::<_, Option<chrono::DateTime<chrono::Utc>>>(1), None);
    assert_eq!(sweep_expired(&tx, &tenant, later).await.unwrap(), 0);
}

#[tokio::test]
async fn an_imported_candidate_image_is_found_among_the_tenants_documents() {
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let tenant = tenant(&tx, "required").await;
    let other_tenant = self::tenant(&tx, "required").await;
    let event = event(&tx, &tenant).await;
    let other_event = self::event(&tx, &tenant).await;

    // The importer stores a candidate's image with no event.
    let imported = document(&tx, &tenant, None, "maria-santos.png").await;
    let uploaded = document(&tx, &tenant, Some(&event), "jose-reyes.png").await;
    let elsewhere = document(&tx, &tenant, Some(&other_event), "elsewhere.png").await;
    let foreign = document(&tx, &other_tenant, None, "foreign.png").await;
    let unknown = Uuid::new_v4().to_string();

    let names = get_event_or_tenant_document_names(
        &tx,
        &tenant,
        &event,
        &[
            imported.clone(),
            uploaded.clone(),
            elsewhere,
            foreign,
            unknown,
        ],
    )
    .await
    .unwrap();
    assert_eq!(names.len(), 2);
    assert_eq!(names[&imported], "maria-santos.png");
    assert_eq!(names[&uploaded], "jose-reyes.png");

    assert!(
        get_event_or_tenant_document_names(&tx, &tenant, &event, &[])
            .await
            .unwrap()
            .is_empty()
    );
    tx.rollback().await.unwrap();
}

const APPROVED_TEMPLATE: &str = "<h1>{{election_name}}</h1>";

#[tokio::test]
async fn a_report_is_stamped_only_with_the_template_its_configuration_approved() {
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let tenant = tenant(&tx, "required").await;
    let event = Uuid::new_v4().to_string();
    let reports = vec![
        ReportSetting {
            report_type: ReportType::ELECTORAL_RESULTS.to_string(),
            formats: vec![ReportFormat::Pdf],
            copies: 1,
            template: Some("results".to_string()),
            template_sha256: Some(sha256_hex(APPROVED_TEMPLATE.as_bytes())),
            election: None,
        },
        ReportSetting {
            report_type: ReportType::ACTIVITY_LOGS.to_string(),
            formats: vec![ReportFormat::Csv],
            copies: 1,
            template: None,
            template_sha256: None,
            election: None,
        },
    ];
    let (_, package) = admit_document(
        &tx,
        &tenant,
        file_of(&signed_package_with_reports(4, reports)),
    )
    .await
    .unwrap();
    let package = package.expect("a verified package");
    record(&tx, &tenant, &event, &package).await.unwrap();

    let stamp = configuration_stamp(
        &tx,
        &tenant,
        &event,
        None,
        &ReportType::ELECTORAL_RESULTS,
        APPROVED_TEMPLATE,
    )
    .await
    .unwrap()
    .expect("the event's stamp");
    assert_eq!(stamp.external_id, "ov-2028");
    assert_eq!(stamp.revision, 4);
    assert_eq!(stamp.manifest_sha256, package.manifest_sha256);
    assert_eq!(
        stamp.template_sha256,
        sha256_hex(APPROVED_TEMPLATE.as_bytes())
    );

    // The tally's results report with another template, or with none.
    for changed in ["<h1>Results</h1>", ""] {
        let refused = configuration_stamp(
            &tx,
            &tenant,
            &event,
            None,
            &ReportType::ELECTORAL_RESULTS,
            changed,
        )
        .await
        .unwrap_err();
        assert!(
            refused
                .to_string()
                .contains("not the one the signed configuration approved"),
            "{refused}"
        );
    }

    // A report the configuration sets no design for takes any template.
    for report_type in [ReportType::ACTIVITY_LOGS, ReportType::BALLOT_RECEIPT] {
        let stamp = configuration_stamp(&tx, &tenant, &event, None, &report_type, "<p>any</p>")
            .await
            .unwrap()
            .expect("the event's stamp");
        assert_eq!(stamp.revision, 4);
        assert_eq!(stamp.template_sha256, sha256_hex(b"<p>any</p>"));
    }

    let without = configuration_stamp_without_template(&tx, &tenant, &event)
        .await
        .unwrap()
        .expect("the event's stamp");
    assert_eq!(without.revision, 4);
    assert_eq!(without.manifest_sha256, package.manifest_sha256);
    assert_eq!(without.template_sha256, sha256_hex(b""));
    tx.rollback().await.unwrap();
}

/// A Template Studio design: the templates-file cell the configuration
/// signs, `{document, pdf_options, system_template}` as compact JSON with
/// sorted keys.
const STUDIO_CELL: &str = r##"{"document":"<h1>Initialization {{election_name}}</h1>\n<p>\"ok\"</p>","pdf_options":{"landscape":false,"margin_top":0.4,"paper_height":11.69,"paper_width":8.27,"print_background":true,"scale":1},"system_template":"<html><body class=\"wrap\">{{{content}}}</body></html>"}"##;

/// meta#15656: a design signed as a JSON cell is stored with its inner
/// document only; the tally's report, drawn with that document, is stamped,
/// and refused once the stored template is edited.
#[tokio::test]
async fn an_init_report_drawn_with_a_design_signed_as_a_json_cell_is_stamped() {
    use sequent_core::election_config::{manifest::template_sha256, package_templates};
    use windmill::services::import::configuration_package_templates::apply;

    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let tenant = tenant(&tx, "required").await;
    let event = Uuid::new_v4().to_string();
    let reports = vec![ReportSetting {
        report_type: ReportType::INITIALIZATION_REPORT.to_string(),
        formats: vec![ReportFormat::Pdf],
        copies: 1,
        template: Some("studio-init".to_string()),
        template_sha256: Some(template_sha256(STUDIO_CELL)),
        election: None,
    }];
    let (_, package) = admit_document(
        &tx,
        &tenant,
        file_of(&signed_package_with_reports(5, reports)),
    )
    .await
    .unwrap();
    record(&tx, &tenant, &event, &package.expect("a verified package"))
        .await
        .unwrap();

    let mut writer = csv::Writer::from_writer(vec![]);
    writer.write_record(package_templates::COLUMNS).unwrap();
    writer
        .write_record([
            "studio-init",
            "",
            "INITIALIZATION_REPORT",
            "",
            STUDIO_CELL,
            "",
        ])
        .unwrap();
    let templates = package_templates::read(&writer.into_inner().unwrap()).unwrap();
    apply(
        &tx,
        &Uuid::parse_str(&tenant).unwrap(),
        &templates,
        &[],
        None,
    )
    .await
    .unwrap();
    let document: String = tx
        .query_one(
            "SELECT template->>'document' FROM sequent_backend.template
             WHERE tenant_id = $1 AND alias = 'studio-init'",
            &[&Uuid::parse_str(&tenant).unwrap()],
        )
        .await
        .unwrap()
        .get(0);
    assert!(
        !document.starts_with('{'),
        "the row keeps the inner document"
    );

    let stamp = configuration_stamp(
        &tx,
        &tenant,
        &event,
        None,
        &ReportType::INITIALIZATION_REPORT,
        &document,
    )
    .await
    .unwrap()
    .expect("the event's stamp");
    assert_eq!(stamp.template_sha256, template_sha256(STUDIO_CELL));

    tx.execute(
        "UPDATE sequent_backend.template
         SET template = jsonb_set(template, '{document}', '\"<h1>Edited</h1>\"')
         WHERE tenant_id = $1 AND alias = 'studio-init'",
        &[&Uuid::parse_str(&tenant).unwrap()],
    )
    .await
    .unwrap();
    for drawn in [document.as_str(), "<h1>Edited</h1>"] {
        let refused = configuration_stamp(
            &tx,
            &tenant,
            &event,
            None,
            &ReportType::INITIALIZATION_REPORT,
            drawn,
        )
        .await
        .unwrap_err();
        assert!(
            refused
                .to_string()
                .contains("not the one the signed configuration approved"),
            "{refused}"
        );
    }
    tx.rollback().await.unwrap();
}

/// Inserts an executed configuration approval of `post` (`None`: the
/// event) whose signed subject covers `templates`.
async fn executed_approval(
    tx: &Transaction<'_>,
    tenant: &str,
    event: &str,
    post: Option<&str>,
    templates: Option<&BTreeMap<String, String>>,
) {
    use windmill::services::signing::actions::configuration::target_scope_key;
    let mut subject = json!({
        "ballot_publication_id": Uuid::new_v4().to_string(),
        "digest": "ab".repeat(32),
        "signing_rules": [],
        "scheduled_events": 0,
        "ballots_and_contests": "no-changes",
    });
    if let Some(templates) = templates {
        subject["report_templates"] = json!(templates);
    }
    // The event and Post rows aren't what this test is about.
    tx.batch_execute("SET LOCAL session_replication_role = replica")
        .await
        .unwrap();
    tx.execute(
        "INSERT INTO sequent_backend.signing_request
             (tenant_id, election_event_id, action, election_id, scope_key, subject,
              canonical_payload, payload_sha256, code, rule_revision, rule_snapshot,
              required, status, requested_by, requested_by_username, completed_at,
              executed_at)
         VALUES ($1, $2, 'approve-configuration', $3, $4, $5, '{}', $6, $7, 1, '{}',
                 1, 'executed', 'admin', 'admin', clock_timestamp(), clock_timestamp())",
        &[
            &Uuid::parse_str(tenant).unwrap(),
            &Uuid::parse_str(event).unwrap(),
            &post.map(|post| Uuid::parse_str(post).unwrap()),
            &target_scope_key(post),
            &subject,
            &"cd".repeat(32),
            &format!("CODE-{}", Uuid::new_v4()),
        ],
    )
    .await
    .unwrap();
    tx.batch_execute("SET LOCAL session_replication_role = origin")
        .await
        .unwrap();
}

/// meta#15657: a report template edited after the package passes once the
/// newest executed configuration approval covering the report signed it.
#[tokio::test]
async fn a_template_edited_after_the_package_passes_under_a_signed_approval() {
    use sequent_core::election_config::manifest::ConfigurationStamp;
    use sequent_core::election_config::{manifest::template_sha256, package_templates};
    use windmill::services::import::configuration_package_templates::apply;
    use windmill::services::signing::actions::configuration::report_template_digests;

    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let tenant = tenant(&tx, "required").await;
    let event = Uuid::new_v4().to_string();
    let reports = vec![ReportSetting {
        report_type: ReportType::INITIALIZATION_REPORT.to_string(),
        formats: vec![ReportFormat::Pdf],
        copies: 1,
        template: Some("studio-init".to_string()),
        template_sha256: Some(template_sha256(STUDIO_CELL)),
        election: None,
    }];
    let (_, package) = admit_document(
        &tx,
        &tenant,
        file_of(&signed_package_with_reports(5, reports)),
    )
    .await
    .unwrap();
    record(&tx, &tenant, &event, &package.expect("a verified package"))
        .await
        .unwrap();
    let mut writer = csv::Writer::from_writer(vec![]);
    writer.write_record(package_templates::COLUMNS).unwrap();
    writer
        .write_record([
            "studio-init",
            "",
            "INITIALIZATION_REPORT",
            "",
            STUDIO_CELL,
            "",
        ])
        .unwrap();
    let templates = package_templates::read(&writer.into_inner().unwrap()).unwrap();
    let tenant_uuid = Uuid::parse_str(&tenant).unwrap();
    let event_uuid = Uuid::parse_str(&event).unwrap();
    apply(&tx, &tenant_uuid, &templates, &[], None)
        .await
        .unwrap();

    let edit = |document: &'static str| {
        let tx = &tx;
        async move {
            tx.execute(
                "UPDATE sequent_backend.template
                 SET template = jsonb_set(template, '{document}', to_jsonb($2::text))
                 WHERE tenant_id = $1 AND alias = 'studio-init'",
                &[&tenant_uuid, &document],
            )
            .await
            .unwrap();
        }
    };
    let stamp = |post: Option<String>, drawn: &'static str| {
        let (tx, tenant, event) = (&tx, &tenant, &event);
        async move {
            configuration_stamp(
                tx,
                tenant,
                event,
                post.as_deref(),
                &ReportType::INITIALIZATION_REPORT,
                drawn,
            )
            .await
        }
    };
    let refused = |result: anyhow::Result<Option<ConfigurationStamp>>| {
        let error = result.expect_err("refused");
        assert!(
            error
                .to_string()
                .contains("not the one the signed configuration approved"),
            "{error}"
        );
    };

    edit("<h1>Edited</h1>").await;
    let approved = report_template_digests(&tx, tenant_uuid, event_uuid)
        .await
        .unwrap()
        .expect("an event imported from a package");
    assert_eq!(approved.keys().collect::<Vec<_>>(), vec!["studio-init"]);
    let digest = approved["studio-init"].clone();
    // No approval covers it yet.
    refused(stamp(None, "<h1>Edited</h1>").await);

    // Post A's approval covers Post A's report only.
    let post_a = Uuid::new_v4().to_string();
    let post_b = Uuid::new_v4().to_string();
    executed_approval(&tx, &tenant, &event, Some(&post_a), Some(&approved)).await;
    let stamped = stamp(Some(post_a.clone()), "<h1>Edited</h1>")
        .await
        .unwrap()
        .expect("the event's stamp");
    assert_eq!(stamped.template_sha256, digest);
    refused(stamp(Some(post_b.clone()), "<h1>Edited</h1>").await);
    refused(stamp(None, "<h1>Edited</h1>").await);

    // An event approval covers the event's reports and every Post's.
    executed_approval(&tx, &tenant, &event, None, Some(&approved)).await;
    for post in [None, Some(post_b.clone())] {
        assert_eq!(
            stamp(post, "<h1>Edited</h1>")
                .await
                .unwrap()
                .unwrap()
                .template_sha256,
            digest
        );
    }

    // Edited again after the approvals: refused until a new one signs it.
    edit("<h1>Edited again</h1>").await;
    refused(stamp(None, "<h1>Edited again</h1>").await);
    refused(stamp(Some(post_a.clone()), "<h1>Edited again</h1>").await);
    assert_ne!(
        report_template_digests(&tx, tenant_uuid, event_uuid)
            .await
            .unwrap()
            .unwrap()["studio-init"],
        digest
    );

    // The newest event approval naming no templates (one from before the
    // field) leaves the package alone to decide.
    edit("<h1>Edited</h1>").await;
    executed_approval(&tx, &tenant, &event, None, None).await;
    refused(stamp(None, "<h1>Edited</h1>").await);
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn an_event_without_a_package_has_no_stamp() {
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let tenant = tenant(&tx, "optional").await;
    let event = Uuid::new_v4().to_string();

    assert!(configuration_stamp(
        &tx,
        &tenant,
        &event,
        None,
        &ReportType::ELECTORAL_RESULTS,
        "<h1>Results</h1>",
    )
    .await
    .unwrap()
    .is_none());
    assert!(configuration_stamp_without_template(&tx, &tenant, &event)
        .await
        .unwrap()
        .is_none());
    tx.rollback().await.unwrap();
}

/// Paired producer/receiver contract, using the exact bytes downloaded from
/// Architect's synthetic WebAuthn route test. Run alone against a disposable
/// migrated database with the independently provisioned WINDMILL_WEBAUTHN_*
/// policy environment and ARCHITECT_SYNTHETIC_PACKAGE_FIXTURE_DIR.
/// No package member supplies trust, and no test changes process-wide policy.
#[tokio::test]
#[ignore = "requires the paired synthetic producer fixture and isolated database"]
async fn browser_producer_package_uses_real_admission_and_persisted_chain() {
    use sequent_core::election_config::package_verify::VerificationScheme;
    use windmill::services::browser_package_policy::{BrowserPolicy, SWITCH_VALUE};
    let directory = std::path::PathBuf::from(
        std::env::var_os("ARCHITECT_SYNTHETIC_PACKAGE_FIXTURE_DIR")
            .expect("synthetic fixture directory"),
    );
    let policy: serde_json::Value =
        serde_json::from_slice(&std::fs::read(directory.join("policy.json")).unwrap()).unwrap();
    let tenant = policy["tenant"].as_str().unwrap();
    let tenant_uuid = Uuid::parse_str(tenant).unwrap();
    assert_eq!(tenant_uuid.hyphenated().to_string(), tenant);
    assert_eq!(
        std::env::var("WINDMILL_WEBAUTHN_PACKAGES_PREVIEW").unwrap(),
        SWITCH_VALUE
    );
    assert!(matches!(
        BrowserPolicy::load(tenant),
        BrowserPolicy::BrowserOnly(_)
    ));
    let first = std::fs::read(directory.join("package.zip")).unwrap();
    let second = std::fs::read(directory.join("package-r2.zip")).unwrap();
    let expected = std::fs::read(directory.join("expected-importable.zip")).unwrap();
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    tx.execute(
        "INSERT INTO sequent_backend.tenant (id, slug) VALUES ($1, $2)",
        &[&tenant_uuid, &format!("synthetic-browser-{tenant}")],
    )
    .await
    .unwrap();

    // Unknown predecessor, unsigned downgrade and certificate downgrade fail
    // before importing any document, even with no tenant signing setting.
    let error = admit_document(&tx, tenant, file_of(&second))
        .await
        .unwrap_err();
    assert!(ids(&error).contains(&"package.webauthn-not-next".into()));
    assert!(admit_document(&tx, tenant, file_of(b"legacy unsigned"))
        .await
        .is_err());
    assert!(admit_document(&tx, tenant, file_of(&signed_package(1)))
        .await
        .is_err());

    // UUID aliases are the same policy and the same tenant lock.
    let alias = tenant_uuid.simple().to_string().to_uppercase();
    let (file, admitted) = admit_document(&tx, &alias, file_of(&first)).await.unwrap();
    let admitted = admitted.unwrap();
    assert!(matches!(
        admitted.scheme,
        VerificationScheme::Browser { .. }
    ));
    assert_eq!(
        admitted.manifest_sha256,
        policy["manifest_sha256"].as_str().unwrap()
    );
    assert_eq!(std::fs::read(file.path()).unwrap(), expected);
    record(&tx, tenant, &Uuid::new_v4().to_string(), &admitted)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    // Fresh transaction: history is persisted, not just an in-memory result.
    let tx = client.transaction().await.unwrap();
    let replay = admit_document(&tx, tenant, file_of(&first))
        .await
        .unwrap_err();
    assert!(ids(&replay).contains(&"package.already-imported".into()));
    let (_, admitted_second) = admit_document(&tx, tenant, file_of(&second)).await.unwrap();
    let admitted_second = admitted_second.unwrap();
    let previous = admitted_second
        .manifest
        .configuration
        .previous
        .as_ref()
        .unwrap();
    assert_eq!(previous.revision, 1);
    assert_eq!(previous.manifest_sha256, admitted.manifest_sha256);
    record(&tx, tenant, &Uuid::new_v4().to_string(), &admitted_second)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let tx = client.transaction().await.unwrap();
    assert!(admit_document(&tx, tenant, file_of(&first)).await.is_err());
    let replay = admit_document(&tx, tenant, file_of(&second))
        .await
        .unwrap_err();
    assert!(ids(&replay).contains(&"package.already-imported".into()));
    tx.rollback().await.unwrap();
}

/// Run the real section readmission against an owned migrated database. The
/// child has an independent policy environment and cannot inherit site trust.
#[tokio::test]
async fn managed_section_readmits_its_sealed_package_but_stops_after_replay_or_rotation() {
    const CHILD: &str = "STEP_RECEIVER_READMISSION_FIXTURE";
    const ACTOR: &str = "synthetic-independent-operator";
    let host = std::env::var("HASURA_DB__HOST").expect("disposable test PostgreSQL host");
    assert!(matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1"));
    assert_eq!(std::env::var("HASURA_DB__USER").unwrap(), "test");
    if let Some(directory) = std::env::var_os(CHILD) {
        use sequent_core::election_config::package_contract::Section;
        use sequent_core::election_config::package_verify::VerificationScheme;
        use std::sync::{atomic::AtomicBool, Arc};
        use windmill::services::{
            browser_package_policy::BrowserPolicy,
            database::get_hasura_pool,
            import::{
                configuration_package_apply::PackageTarget,
                configuration_package_target::{derived_event_id, ApplyContext, PlatformTarget},
            },
            managed_webauthn_roster,
        };

        let dir = std::path::PathBuf::from(directory);
        let expected_db = std::fs::read_to_string(dir.join("database")).unwrap();
        assert!(expected_db.starts_with("windmill_schema_"));
        assert_eq!(std::env::var("HASURA_DB__DBNAME").unwrap(), expected_db);
        let tenant = std::fs::read_to_string(dir.join("tenant")).unwrap();
        let roster = std::fs::read_to_string(dir.join("roster.json")).unwrap();
        let bytes = std::fs::read(dir.join("package.zip")).unwrap();
        let config = managed_webauthn_roster::config(&tenant).unwrap().unwrap();
        let pool = get_hasura_pool().await;
        let mut client = pool.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        let refused = admit_document(&tx, &tenant, file_of(&bytes))
            .await
            .unwrap_err();
        assert!(ids(&refused).contains(&"package.webauthn-policy-unusable".into()));
        tx.rollback().await.unwrap();

        let tx = client.transaction().await.unwrap();
        assert!(configuration_packages::try_lock_package_work(&tx, &tenant)
            .await
            .unwrap());
        let active = managed_webauthn_roster::install(
            &tx,
            &config,
            &config.candidate(roster.as_bytes()).unwrap(),
            0,
            ACTOR,
        )
        .await
        .unwrap()
        .unwrap();
        tx.commit().await.unwrap();

        let tx = client.transaction().await.unwrap();
        let unsealed = zip(&members()).unwrap();
        let refused = admit_document(&tx, &tenant, file_of(&unsealed))
            .await
            .unwrap_err();
        assert!(ids(&refused).contains(&"package.webauthn-required".into()));
        let (_, verified) = admit_document(&tx, &tenant, file_of(&bytes)).await.unwrap();
        let verified = verified.unwrap();
        assert!(matches!(
            verified.scheme,
            VerificationScheme::Browser { .. }
        ));
        let policy = BrowserPolicy::load_with_db(&tx, &tenant).await;
        let binding = policy.managed_binding().cloned().unwrap();
        assert_eq!(binding.generation, active.generation);
        tx.rollback().await.unwrap();

        let package_sha256 = sha256_hex(&bytes);
        let event_id = derived_event_id(&tenant, &package_sha256);
        let target = PlatformTarget {
            context: ApplyContext {
                tenant_id: tenant.clone(),
                executed_by: ACTOR.into(),
                audit_actor: None,
                event_import: serde_json::from_value(json!({
                    "tenant_id": tenant, "document_id": Uuid::new_v4().to_string(),
                }))
                .unwrap(),
                package_sha256,
                signed_package: Some(bytes),
                protected_document_id: None,
                managed_roster_binding: Some(binding),
                managed_preview_operator_binding: None,
                package_groups: Default::default(),
                package_trustees: Default::default(),
                demo_login: None,
                package_messaging: None,
                verified: Some(Arc::new(*verified)),
                projects: Default::default(),
                projects_operator: None,
                projects_timezone: None,
                projects_confirmed: None,
                selection: None,
            },
            event_imported_by_this_run: AtomicBool::new(false),
        };
        let section = [Artifact {
            name: "tenant-configuration.json".into(),
            bytes: b"{}".to_vec(),
        }];
        let admission_lock = target.hold_imports().await.unwrap();
        let preview = target
            .preview(Section::TenantConfiguration, &section)
            .await
            .unwrap();
        assert!(preview.blockers.is_empty(), "{:?}", preview.blockers);
        drop(admission_lock);

        let tx = client.transaction().await.unwrap();
        configuration_packages::lock_imports(&tx, &tenant)
            .await
            .unwrap();
        record(
            &tx,
            &tenant,
            &event_id,
            target.context.verified.as_deref().unwrap(),
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();

        let admission_lock = target.hold_imports().await.unwrap();
        let blocked = target
            .preview(Section::TenantConfiguration, &section)
            .await
            .unwrap();
        assert!(blocked
            .blockers
            .iter()
            .any(|b| b.contains("may not be replayed")));
        // Only this run's verified successful event import may converge.
        target
            .event_imported_by_this_run
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let converged = target
            .preview(Section::TenantConfiguration, &section)
            .await
            .unwrap();
        assert!(converged.blockers.is_empty(), "{:?}", converged.blockers);
        drop(admission_lock);

        let tx = client.transaction().await.unwrap();
        // The previous hold closes its connection asynchronously. Retry
        // briefly instead of racing PostgreSQL's release of that test lock.
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if configuration_packages::try_lock_package_work(&tx, &tenant)
                    .await
                    .unwrap()
                {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("the previous test hold released its lock");
        // Same officials with a new independently approved byte-exact roster.
        let rotated = config.candidate(format!("{roster}\n").as_bytes()).unwrap();
        assert!(
            managed_webauthn_roster::install(&tx, &config, &rotated, active.generation, ACTOR)
                .await
                .unwrap()
                .is_some()
        );
        tx.commit().await.unwrap();

        let _admission_lock = target.hold_imports().await.unwrap();
        let blocked = target
            .preview(Section::TenantConfiguration, &section)
            .await
            .unwrap();
        assert!(blocked
            .blockers
            .iter()
            .any(|b| b.contains("roster changed")));
        return;
    }

    let mut client = schema::pool().await.get().await.unwrap();
    let database: String = client
        .query_one("SELECT current_database()", &[])
        .await
        .unwrap()
        .get(0);
    assert!(database.starts_with("windmill_schema_"));
    let tenant = Uuid::new_v4();
    let tx = client.transaction().await.unwrap();
    tx.execute(
        "INSERT INTO sequent_backend.tenant (id, slug) VALUES ($1, $2)",
        &[&tenant, &format!("synthetic-managed-{tenant}")],
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let directory = tempfile::tempdir().unwrap();
    let fixture = browser_admission_fixture::fixture(&tenant.to_string());
    std::fs::write(directory.path().join("database"), &database).unwrap();
    std::fs::write(directory.path().join("tenant"), tenant.to_string()).unwrap();
    std::fs::write(directory.path().join("roster.json"), fixture.roster).unwrap();
    std::fs::write(directory.path().join("package.zip"), fixture.package).unwrap();
    let mut command = tokio::process::Command::new(std::env::current_exe().unwrap());
    command
        .kill_on_drop(true)
        .env_clear()
        .args([
            "--exact",
            "managed_section_readmits_its_sealed_package_but_stops_after_replay_or_rotation",
            "--nocapture",
        ])
        .env(CHILD, directory.path())
        .env("HASURA_DB__DBNAME", database)
        .env("WINDMILL_WEBAUTHN_PACKAGES", "portal-managed")
        .env("WINDMILL_WEBAUTHN_PACKAGES_TENANT_ID", tenant.to_string())
        .env(
            "WINDMILL_WEBAUTHN_PACKAGES_EXPECTED_RP_ID",
            browser_admission_fixture::RP,
        )
        .env(
            "WINDMILL_WEBAUTHN_PACKAGES_EXPECTED_ORIGIN",
            browser_admission_fixture::ORIGIN,
        );
    for key in [
        "HASURA_DB__HOST",
        "HASURA_DB__PORT",
        "HASURA_DB__USER",
        "HASURA_DB__PASSWORD",
        "KEYCLOAK_DB__HOST",
        "KEYCLOAK_DB__PORT",
        "KEYCLOAK_DB__USER",
        "KEYCLOAK_DB__PASSWORD",
        "KEYCLOAK_DB__DBNAME",
        "LOW_SQL_LIMIT",
        "DEFAULT_SQL_LIMIT",
        "DEFAULT_SQL_BATCH_SIZE",
        "LLVM_PROFILE_FILE",
        "LD_LIBRARY_PATH",
    ] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    let output = tokio::time::timeout(Duration::from_secs(30), command.output())
        .await
        .expect("isolated section readmission timed out")
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success()
            && stdout.contains("running 1 test")
            && stdout.contains("test result: ok. 1 passed; 0 failed;"),
        "isolated readmission did not run exactly one successful test:\n{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[tokio::test]
async fn v2_design_algorithm_survives_verified_import_provenance() {
    use sequent_core::election_config::design::DesignDigestAlgorithm;

    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let tenant = tenant(&tx, "required").await;
    let event = Uuid::new_v4().to_string();
    let bytes = package_signed_with_design_algorithm(
        1,
        Vec::new(),
        signing_key(),
        Vec::new(),
        DesignDigestAlgorithm::V2,
    );
    let (file, admitted) = admit_document(&tx, &tenant, file_of(&bytes)).await.unwrap();
    assert_eq!(std::fs::read(file.path()).unwrap(), members()[0].bytes);
    let admitted = admitted.unwrap();
    assert_eq!(
        admitted.manifest.content.ballot_design_digest_algorithm,
        DesignDigestAlgorithm::V2
    );
    record(&tx, &tenant, &event, &admitted).await.unwrap();
    let (stored, hash) = configuration_packages::manifest_of_event(&tx, &tenant, &event)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored, admitted.manifest);
    assert_eq!(hash, admitted.manifest_sha256);
    tx.rollback().await.unwrap();
}

/// A signed package whose event archive carries `schedule` as its
/// scheduled-events member, as Architect writes it.
fn scheduled_package(revision: u64, schedule: &str) -> Vec<u8> {
    scheduled_package_with_tasks(revision, schedule, None)
}

fn scheduled_package_with_tasks(
    revision: u64,
    schedule: &str,
    tasks: Option<serde_json::Value>,
) -> Vec<u8> {
    let event = zip(&[
        Artifact {
            name: "export_election_event-1.json".to_string(),
            bytes: b"{\"elections\": []}\n".to_vec(),
        },
        Artifact {
            name: "export_scheduled_events-1.csv".to_string(),
            bytes: schedule.as_bytes().to_vec(),
        },
    ])
    .unwrap();
    let mut artifacts = vec![
        Artifact {
            name: "official_election_setup.zip".to_string(),
            bytes: event,
        },
        Artifact {
            name: "blueprint.json".to_string(),
            bytes: b"{\"version\":4}".to_vec(),
        },
    ];
    if let Some(tasks) = tasks {
        artifacts.push(Artifact {
            name: "projects_tasks.json".to_string(),
            bytes: serde_json::to_vec(&json!({"version": 1, "tasks": tasks})).unwrap(),
        });
    }
    package_of_members(
        revision,
        Vec::new(),
        signing_key(),
        Vec::new(),
        Default::default(),
        &artifacts,
    )
}

fn refused<T: std::fmt::Debug>(result: Result<T, PackageScheduleError>) -> String {
    match result {
        Err(PackageScheduleError::Refused(message)) => message,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

/// A package application's task row, as the apply task leaves it.
async fn application(
    tx: &Transaction<'_>,
    tenant: &str,
    status: &str,
    at: &str,
    annotations: serde_json::Value,
) -> String {
    let at: chrono::DateTime<chrono::Utc> = at.parse().unwrap();
    let id: Uuid = tx
        .query_one(
            "INSERT INTO sequent_backend.tasks_execution
                 (tenant_id, name, type, execution_status, executed_by_user, annotations, created_at)
             VALUES ($1, 'apply', 'APPLY_CONFIGURATION_PACKAGE', $2, 'admin', $3, $4)
             RETURNING id",
            &[&Uuid::parse_str(tenant).unwrap(), &status, &annotations, &at],
        )
        .await
        .unwrap()
        .get(0);
    id.to_string()
}

/// What a run recorded: the package's digest, the document and the outcome.
fn applied(document: &str, digest: char, outcome: &str) -> serde_json::Value {
    json!({
        "packageSha256": digest.to_string().repeat(64),
        "documentId": document,
        "application": {"outcome": outcome},
    })
}

/// A plan binds a document to the package a successful Settings application
/// read from it, the newest one; previews, failures, other documents and
/// other tenants don't bind it (meta#15513).
#[tokio::test]
async fn a_plan_binds_a_document_to_the_package_settings_applied_from_it() {
    use windmill::services::import::configuration_package_schedule::applied_digest;
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let other = tenant(&tx, "required").await;
    let owner = tenant(&tx, "required").await;
    let document = Uuid::new_v4().to_string();

    // Nothing applied yet: the document is verified as an upload. A failed
    // run and a preview don't bind it either.
    let found = applied_digest(&tx, &owner, &document).await.unwrap();
    assert_eq!(found, None);
    for (status, at, digest, outcome) in [
        ("FAILED", "2028-01-01T00:00:00Z", 'a', "failed"),
        ("SUCCESS", "2028-01-02T00:00:00Z", 'b', "previewed"),
    ] {
        let annotations = applied(&document, digest, outcome);
        application(&tx, &owner, status, at, annotations).await;
    }
    let found = applied_digest(&tx, &owner, &document).await.unwrap();
    assert_eq!(found, None);

    // The newest successful application of the document binds it.
    for (at, digest) in [("2028-01-03T00:00:00Z", 'c'), ("2028-01-04T00:00:00Z", 'd')] {
        let annotations = applied(&document, digest, "applied");
        application(&tx, &owner, "SUCCESS", at, annotations).await;
    }
    let found = applied_digest(&tx, &owner, &document).await.unwrap();
    assert_eq!(found, Some("d".repeat(64)));

    // Not another document, nor the same document id in another tenant.
    let elsewhere = Uuid::new_v4().to_string();
    let found = applied_digest(&tx, &owner, &elsewhere).await.unwrap();
    assert_eq!(found, None);
    let found = applied_digest(&tx, &other, &document).await.unwrap();
    assert_eq!(found, None);
    tx.rollback().await.unwrap();
}

/// The applied-package mode names a receipt, never a document: the server
/// takes the document and the package digest from the tenant's own successful
/// Apply, however many runs came after it, and refuses any other task
/// (meta#15513).
#[tokio::test]
async fn an_applied_receipt_resolves_its_own_document_and_digest() {
    use windmill::services::import::configuration_package_schedule::{
        applied_package_schedule, applied_receipt, AppliedReceipt,
    };
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let other = tenant(&tx, "required").await;
    let owner = tenant(&tx, "required").await;
    let document = Uuid::new_v4().to_string();
    let at = "2028-01-03T00:00:00Z";
    let annotations = applied(&document, 'c', "applied");
    let receipt = application(&tx, &owner, "SUCCESS", at, annotations).await;
    // More than ten newer runs, failed or previews, as Settings' history shows.
    for day in 4..16 {
        let at = format!("2028-01-{day:02}T00:00:00Z");
        let failed = applied(&Uuid::new_v4().to_string(), 'f', "failed");
        application(&tx, &owner, "FAILED", &at, failed).await;
    }
    let found = applied_receipt(&tx, &owner, &receipt).await.unwrap();
    let expected = AppliedReceipt {
        document_id: document.clone(),
        package_sha256: "c".repeat(64),
    };
    assert_eq!(found, Some(expected));

    // Receipts that don't bind: a failed run, a preview, another tenant's
    // receipt, an unknown or malformed id.
    let at = "2028-02-01T00:00:00Z";
    let failed = applied(&document, 'a', "failed");
    let failed = application(&tx, &owner, "FAILED", at, failed).await;
    let preview = applied(&document, 'b', "previewed");
    let preview = application(&tx, &owner, "SUCCESS", at, preview).await;
    let foreign = applied(&document, 'e', "applied");
    let foreign = application(&tx, &other, "SUCCESS", at, foreign).await;
    for (tenant_id, task) in [
        (&owner, failed),
        (&owner, preview),
        (&owner, foreign.clone()),
        (&other, receipt.clone()),
        (&owner, Uuid::new_v4().to_string()),
        (&owner, "not-a-task".to_string()),
    ] {
        let found = applied_receipt(&tx, tenant_id, &task).await.unwrap();
        assert_eq!(found, None, "{task}");
        let outcome = applied_package_schedule(&tx, tenant_id, &task).await;
        assert!(
            matches!(outcome, Err(PackageScheduleError::Refused(_))),
            "{task}: {outcome:?}"
        );
    }
    // The receipt's own tenant reads it.
    let found = applied_receipt(&tx, &other, &foreign).await.unwrap();
    assert_eq!(found.unwrap().package_sha256, "e".repeat(64));
    tx.rollback().await.unwrap();
}

/// An ordinary upload never reaches a package staged in Settings: the
/// protected staging object is planned only through the receipt of its
/// successful application, and is refused before it is read (meta#15513).
#[tokio::test]
async fn an_upload_request_cannot_name_a_package_staged_in_settings() {
    use windmill::services::import::configuration_package_schedule::{
        package_schedule, staged_in_settings,
    };
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let other = tenant(&tx, "required").await;
    let owner = tenant(&tx, "required").await;
    let staged = Uuid::new_v4();
    let owner_id = Uuid::parse_str(&owner).unwrap();
    tx.execute(
        "INSERT INTO sequent_backend.document (id, tenant_id, name)
         VALUES ($1, $2, 'delivery.ezip')",
        &[&staged, &owner_id],
    )
    .await
    .unwrap();
    tx.execute(
        "INSERT INTO sequent_backend.configuration_package_staging
             (tenant_id, document_id)
         VALUES ($1, $2)",
        &[&owner_id, &staged],
    )
    .await
    .unwrap();
    let staged = staged.to_string();

    assert!(staged_in_settings(&tx, &owner, &staged).await.unwrap());
    let outcome = package_schedule(&tx, &owner, &staged).await;
    assert!(refused(outcome).contains("uploaded in Settings"));
    // The same id is no staging object of another tenant.
    assert!(!staged_in_settings(&tx, &other, &staged).await.unwrap());
    tx.rollback().await.unwrap();
}

/// The plan's schedule comes from the signed bytes the tenant trusts, within
/// its import chain. An encrypted delivery staged in Settings is read as its
/// server-unwrapped signed ZIP once published, and refused before.
#[tokio::test]
async fn a_planned_schedule_is_bound_to_verified_bytes_and_the_tenant_chain() {
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let tenant = tenant(&tx, "required").await;
    let header = "id,tenant_id,election_event_id,created_at,stopped_at,archived_at,labels,annotations,event_processor,cron_config,event_payload,task_id\n";
    let schedule = format!(
        "{header}\"\"\"e1\"\"\",null,null,null,null,null,null,null,\"\"\"START_VOTING_PERIOD\"\"\",\"{{\"\"cron\"\":null,\"\"scheduled_date\"\":\"\"2028-04-10T08:00:00+08:00\"\"}}\",null,null\n"
    );
    let second = scheduled_package(2, &schedule);

    // The handoff: what the reader returns for a staged delivery.
    let storage = Uuid::new_v4();
    let unwrapped = Uuid::new_v4();
    let tenant_uuid = Uuid::parse_str(&tenant).unwrap();
    assert_eq!(
        windmill::services::documents::staged_object_key(tenant_uuid, storage, Some(unwrapped)),
        windmill::services::documents::unwrapped_configuration_package_key(
            tenant_uuid,
            storage,
            unwrapped
        ),
    );
    // Before the server unwraps it, the reader returns the encrypted
    // original, which is refused; afterwards, the signed ZIP it holds.
    let encrypted = sequent_core::election_config::encrypted_delivery::encrypt_signed_delivery(
        &second,
        "correct horse battery staple",
    )
    .unwrap();
    assert!(refused(verified_schedule(&tx, &tenant, &encrypted).await).contains(".ezip"));
    let read = verified_schedule(&tx, &tenant, &second).await.unwrap();
    assert_eq!(read.external_id, "ov-2028");
    assert_eq!(read.revision, 2);
    let windmill::services::import::configuration_package_schedule::ScheduleMember::Carried(
        imported,
    ) = &read.schedule
    else {
        panic!("the verified package must carry its schedule")
    };
    assert_eq!(imported.schedule, schedule);
    assert_eq!(read.manifest_sha256.len(), 64);

    // The established unlock paths for an encrypted delivery (meta#15513),
    // with synthetic data only. An ordinary .ezip is unlocked in the browser
    // by this same function (sequent-core's WASM build), which uploads only
    // the signed ZIP: it plans exactly as the signed delivery does, and a
    // wrong password unlocks nothing.
    use sequent_core::election_config::encrypted_delivery::{
        decrypt_signed_delivery, encrypt_signed_delivery_with_credentials,
    };
    use sequent_core::election_config::messaging_credentials::{
        CredentialSidecar, SidecarEntry, SidecarFormat,
    };
    use windmill::services::import::configuration_package_credentials::unwrap_delivery;
    let password = "correct horse battery staple";
    let unlocked = decrypt_signed_delivery(&encrypted, password).unwrap();
    assert_eq!(unlocked, second);
    assert_eq!(
        verified_schedule(&tx, &tenant, &unlocked).await.unwrap(),
        read
    );
    let wrong = decrypt_signed_delivery(&encrypted, "not the password");
    assert!(wrong.is_err());
    // An .ezip that carries messaging credentials is unwrapped by the server,
    // which keeps the signed ZIP the staged document then reads as. The
    // envelope itself is refused; the unwrapped ZIP plans as the delivery.
    let sidecar = CredentialSidecar {
        format: SidecarFormat::V1,
        tenant_id: tenant_uuid.to_string(),
        accounts: vec![SidecarEntry {
            reference: "email".into(),
            nonce: "07".repeat(32),
            aws_access_key_id: "AKIASYNTHETICEXAMPLE".into(),
            aws_secret_access_key: "SyntheticSecretValueForTestsOnly00000000".into(),
            infobip_api_key: None,
        }],
    };
    let credentials = sidecar.to_bytes().unwrap();
    let wire = encrypt_signed_delivery_with_credentials(&second, &credentials, password);
    let wire = wire.unwrap();
    assert!(refused(verified_schedule(&tx, &tenant, &wire).await).contains(".ezip"));
    let unwrapped = unwrap_delivery(&tenant_uuid, &wire, password).unwrap();
    assert_eq!(unwrapped.signed_zip, second);
    let planned = verified_schedule(&tx, &tenant, &unwrapped.signed_zip)
        .await
        .unwrap();
    assert_eq!(planned, read);

    // Reading is not importing: nothing is recorded.
    assert!(configuration_packages::last_import(&tx, &tenant, "ov-2028")
        .await
        .unwrap()
        .is_none());

    // Once revision 2 is imported, it can be planned again, a later revision
    // may follow it, and an older one is refused as an import refuses it.
    let (_, verified) = admit_document(&tx, &tenant, file_of(&second))
        .await
        .unwrap();
    let event = Uuid::new_v4().to_string();
    record(&tx, &tenant, &event, &verified.unwrap())
        .await
        .unwrap();
    assert_eq!(
        verified_schedule(&tx, &tenant, &second)
            .await
            .unwrap()
            .manifest_sha256,
        read.manifest_sha256
    );
    assert_eq!(
        verified_schedule(&tx, &tenant, &scheduled_package(3, &schedule))
            .await
            .unwrap()
            .revision,
        3
    );
    assert!(matches!(
        verified_schedule(&tx, &tenant, &scheduled_package(1, &schedule)).await,
        Err(PackageScheduleError::Refused(_))
    ));

    // A delivery without a signature is refused even though it is a ZIP.
    let unsigned = zip(&[Artifact {
        name: "official_election_setup.zip".to_string(),
        bytes: b"PK".to_vec(),
    }])
    .unwrap();
    assert!(matches!(
        verified_schedule(&tx, &tenant, &unsigned).await,
        Err(PackageScheduleError::Refused(_))
    ));
    tx.rollback().await.unwrap();
}

async fn projects_fixture_snapshot(
    client: &deadpool_postgres::Client,
    tenant: Uuid,
) -> serde_json::Value {
    client
        .query_one(
            "SELECT jsonb_build_array(
                ARRAY(SELECT to_jsonb(t) FROM sequent_backend.plugin_tenant t
                      WHERE tenant_id=$1 AND plugin_id='projects' ORDER BY plugin_id),
                ARRAY(SELECT to_jsonb(r) FROM sequent_backend.plugin_record r
                      WHERE tenant_id=$1 AND plugin_id='projects' ORDER BY id),
                ARRAY(SELECT to_jsonb(e) FROM sequent_backend.plugin_record_event e
                      WHERE tenant_id=$1 AND plugin_id='projects' ORDER BY id))",
            &[&tenant],
        )
        .await
        .unwrap()
        .get(0)
}

#[tokio::test]
async fn a_signed_schedule_previews_then_applies_once_and_preserves_the_plan() {
    use windmill::services::import::configuration_package_projects::{
        apply_in, availability, classify_plan, preview_in, registry, Availability,
        ConfirmedProjects, ProjectsOperator, ProjectsStatus,
    };
    use windmill::services::import::configuration_package_schedule::plan_input;

    // Private migrated database. Commit actual plugin writes; a rolled-back
    // preview must leave nothing visible to another database transaction.
    let mut client = schema::isolated_pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let owner = tenant(&tx, "required").await;
    let other = tenant(&tx, "required").await;
    let owner_id = Uuid::parse_str(&owner).unwrap();
    let other_id = Uuid::parse_str(&other).unwrap();
    let header = "id,tenant_id,election_event_id,created_at,stopped_at,archived_at,labels,annotations,event_processor,cron_config,event_payload,task_id\n";
    let row = |id, processor, at| {
        let quoted =
            |value: serde_json::Value| format!("\"{}\"", value.to_string().replace('"', "\"\""));
        format!(
            "{},null,null,null,null,null,null,null,{},{},null,null\n",
            quoted(json!(id)),
            quoted(json!(processor)),
            quoted(json!({"cron": null, "scheduled_date": at, "timezone": "Asia/Manila"})),
        )
    };
    let csv = format!(
        "{header}{}{}",
        row("begin", "START_VOTING_PERIOD", "2028-04-10T08:00:00+08:00"),
        row("end", "END_VOTING_PERIOD", "2028-05-09T18:00:00+08:00")
    );
    let tasks = json!([{
        "id": "print-pack",
        "kind": "task",
        "title": "Print training pack",
        "start": "2028-05-05T09:00:00+08:00",
        "end": "2028-05-05T14:00:00+08:00"
    }]);
    let delivery = scheduled_package_with_tasks(1, &csv, Some(tasks));
    let (_, verified) = admit_document(&tx, &owner, file_of(&delivery))
        .await
        .unwrap();
    let verified = verified.expect("the test delivery must be signed and admitted");
    let schedule = verified_schedule(&tx, &owner, &delivery).await.unwrap();
    // The signed schedule names its zone (Asia/Manila): no operator choice.
    let Availability::Ready(input) = availability(Some(&verified), true, None) else {
        panic!("the verified delivery must offer a Projects schedule");
    };
    assert_eq!(input["schedule"], json!(csv));
    let source = json!({"key": "ov-2028", "revision": 1, "sha256": schedule.manifest_sha256});
    assert_eq!(input["source"], source);
    tx.commit().await.unwrap();

    let operator = ProjectsOperator {
        tenant_id: owner.clone(),
        user_id: "fixture-admin".into(),
        username: "fixture.admin".into(),
        roles: [
            "admin-user",
            "tenant-write",
            "projects-read",
            "projects-write",
            "projects-manage",
        ]
        .map(str::to_owned)
        .to_vec(),
    };
    let identity = operator.identity(&owner).unwrap();
    assert!(operator.identity(&other).is_err());
    let registry = registry().unwrap();
    let empty = json!([[], [], []]);

    let mut unauthorized = operator.clone();
    unauthorized.tenant_id = other.clone();
    unauthorized.roles.retain(|role| role != "projects-manage");
    let tx = client.transaction().await.unwrap();
    let (status, _) = preview_in(
        &tx,
        &registry,
        &unauthorized.identity(&other).unwrap(),
        input.clone(),
    )
    .await
    .unwrap();
    assert!(matches!(status, ProjectsStatus::Blocked { .. }));
    tx.rollback().await.unwrap();
    assert_eq!(projects_fixture_snapshot(&client, other_id).await, empty);

    let tx = client.transaction().await.unwrap();
    let (status, _) = preview_in(&tx, &registry, &identity, input.clone())
        .await
        .unwrap();
    let ProjectsStatus::Previewed { preview } = status else {
        panic!("expected a Projects preview, got {status:?}");
    };
    assert!(preview.enables_plugin());
    assert_eq!(preview.counts["create"], json!(2));
    assert_eq!(preview.source, source);
    tx.rollback().await.unwrap();
    assert_eq!(projects_fixture_snapshot(&client, owner_id).await, empty);
    assert_eq!(projects_fixture_snapshot(&client, other_id).await, empty);

    // The Apply is bound to the lifecycle its Preview saw (never enabled,
    // version 0); the tenant has no row yet, and the import locks it anyway.
    let confirmed = ConfirmedProjects::Planned(preview.plugin());
    let tx = client.transaction().await.unwrap();
    let status = apply_in(&tx, &registry, &identity, input.clone(), &confirmed)
        .await
        .unwrap();
    let ProjectsStatus::Applied { result } = status else {
        panic!("expected a Projects import, got {status:?}");
    };
    assert!(result.enabled_plugin);
    assert_eq!(result.project_id, preview.project_id);
    assert_eq!(result.source, source);
    assert_eq!(result.counts["create"], json!(2));
    tx.commit().await.unwrap();

    // Make an operator edit through the normal Projects API and compare full
    // row snapshots (including versions and history) across the retry.
    let project_id = Uuid::parse_str(&result.project_id).unwrap();
    let rows = client
        .query(
            "SELECT id, version, data FROM sequent_backend.plugin_record
             WHERE tenant_id=$1 AND plugin_id='projects' AND kind='task' AND parent_id=$2",
            &[&owner_id, &project_id],
        )
        .await
        .unwrap();
    assert_eq!(rows.len(), 2);
    let tx = client.transaction().await.unwrap();
    for row in rows {
        let task_id: Uuid = row.get(0);
        let version: i32 = row.get(1);
        let mut task: serde_json::Value = row.get(2);
        task["title"] = json!(format!("Edited: {}", task["title"].as_str().unwrap()));
        task["end"] = json!("2028-05-10T22:00:00+08:00");
        task["status"] = json!("in_progress");
        task["notes"] = json!("Operator booked the venue");
        task.as_object_mut().unwrap().remove("source");
        registry
            .execute(
                &tx,
                &identity,
                "projects",
                "save-task",
                json!({"project_id": project_id, "id": task_id, "expected_version": version, "task": task}),
            )
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let before = projects_fixture_snapshot(&client, owner_id).await;
    assert!(before[1]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["data"]["notes"] == "Operator booked the venue"));

    // A redelivery bound to the same, now stale, Preview (the import turned
    // the plugin on since): the plan already matches, so nothing is written
    // and the plugin's state is not judged or changed.
    let tx = client.transaction().await.unwrap();
    let status = apply_in(&tx, &registry, &identity, input.clone(), &confirmed)
        .await
        .unwrap();
    let ProjectsStatus::Unchanged { preview } = status else {
        panic!("expected the unchanged Projects receipt, got {status:?}");
    };
    assert!(preview.identical);
    assert_eq!(preview.project_id, result.project_id);
    assert_eq!(preview.source, source);
    tx.rollback().await.unwrap();
    assert_eq!(projects_fixture_snapshot(&client, owner_id).await, before);
    assert_eq!(projects_fixture_snapshot(&client, other_id).await, empty);

    // Replay the same cryptographically verified bytes through the standalone
    // host operation, which always runs the Projects plugin's commit path.
    let tx = client.transaction().await.unwrap();
    let source_plan = verified_schedule(&tx, &owner, &delivery).await.unwrap();
    let input = plan_input(&source_plan, true, "Overseas voting", None);
    let preview = registry
        .execute_host(
            &tx,
            &identity,
            "projects",
            "preview-schedule-import",
            input.clone(),
        )
        .await
        .unwrap();
    assert_eq!(preview["counts"]["update"], 0);
    registry
        .execute_host(&tx, &identity, "projects", "import-schedule", input)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(projects_fixture_snapshot(&client, owner_id).await, before);

    // Both orders give the same semantics for a newer workbook revision
    // with zero schedule rows: preserve the operator's schedule, update
    // workbook rows on the first import, and make the second a no-op.
    for (revision, standalone_first) in [(2, false), (3, true)] {
        let title = format!("Training pack revision {revision}");
        let delivery = scheduled_package_with_tasks(
            revision,
            header,
            Some(json!([{
                "id": "print-pack",
                "kind": "task",
                "title": title,
                "start": "2028-05-05T09:00:00+08:00",
                "end": "2028-05-05T14:00:00+08:00"
            }])),
        );
        let tx = client.transaction().await.unwrap();
        let signed = verified_schedule(&tx, &owner, &delivery).await.unwrap();
        let Availability::Ready(input) = classify_plan(Ok(signed), "Overseas voting", None) else {
            panic!("verified mixed package must offer workbook tasks")
        };
        // The same classifier is used by the standalone mixed-package path.
        assert!(input.get("schedule").is_none());
        tx.rollback().await.unwrap();
        let mut first_snapshot = None;
        for standalone in [standalone_first, !standalone_first] {
            let tx = client.transaction().await.unwrap();
            if standalone {
                registry
                    .execute_host(&tx, &identity, "projects", "import-schedule", input.clone())
                    .await
                    .unwrap();
                tx.commit().await.unwrap();
            } else {
                let (status, _) = preview_in(&tx, &registry, &identity, input.clone())
                    .await
                    .unwrap();
                let ProjectsStatus::Previewed { preview } = status else {
                    panic!("expected a Projects preview, got {status:?}")
                };
                let confirmed = ConfirmedProjects::Planned(preview.plugin());
                let status = apply_in(&tx, &registry, &identity, input.clone(), &confirmed)
                    .await
                    .unwrap();
                if first_snapshot.is_none() {
                    assert!(
                        matches!(status, ProjectsStatus::Applied { .. }),
                        "{status:?}"
                    );
                    tx.commit().await.unwrap();
                } else {
                    assert!(
                        matches!(status, ProjectsStatus::Unchanged { .. }),
                        "{status:?}"
                    );
                    tx.rollback().await.unwrap();
                }
            }
            let snapshot = projects_fixture_snapshot(&client, owner_id).await;
            if let Some(first) = &first_snapshot {
                assert_eq!(
                    &snapshot, first,
                    "replay must not touch records, versions or history"
                );
            } else {
                let tasks = snapshot[1].as_array().unwrap();
                assert_eq!(tasks.iter().filter(|row| row["kind"] == "task").count(), 2);
                assert!(tasks.iter().any(|row| row["data"]["title"] == title));
                assert!(tasks.iter().any(|row| {
                    row["data"]["source"] == "voting-period/event"
                        && row["data"]["end"] == "2028-05-10T22:00:00+08:00"
                }));
                first_snapshot = Some(snapshot);
            }
        }
    }
}

/// The Projects lifecycle is locked even before its row exists, and shared
/// with the host's explicit enable/disable: an explicit change waits for the
/// import's transaction, and an Apply whose Preview saw another lifecycle
/// never re-enables the plugin.
#[tokio::test]
async fn the_projects_lifecycle_lock_covers_an_absent_row_and_a_later_disable() {
    use windmill::services::import::configuration_package_projects::{
        apply_in, availability, lock_plugin, registry, Availability, ConfirmedProjects,
        PluginSnapshot, ProjectsOperator, ProjectsStatus,
    };
    let data_version = sequent_plugin_projects::application::MANIFEST.data_version;
    let pool = schema::isolated_pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let owner = tenant(&tx, "required").await;
    let owner_id = Uuid::parse_str(&owner).unwrap();
    // A real signed schedule (one zone), so the Apply reaches its lifecycle
    // check rather than stopping at an unplannable input.
    let header = "id,tenant_id,election_event_id,created_at,stopped_at,archived_at,labels,annotations,event_processor,cron_config,event_payload,task_id\n";
    let quoted =
        |value: serde_json::Value| format!("\"{}\"", value.to_string().replace('"', "\"\""));
    let csv = format!(
        "{header}{},null,null,null,null,null,null,null,{},{},null,null\n",
        quoted(json!("begin")),
        quoted(json!("START_VOTING_PERIOD")),
        quoted(
            json!({"cron": null, "scheduled_date": "2028-04-10T08:00:00+08:00", "timezone": "Asia/Manila"})
        ),
    );
    let delivery = scheduled_package(1, &csv);
    let (_, verified) = admit_document(&tx, &owner, file_of(&delivery))
        .await
        .unwrap();
    let verified = verified.expect("the test delivery must be signed and admitted");
    let Availability::Ready(input) = availability(Some(&verified), true, None) else {
        panic!("the verified delivery must offer a Projects schedule");
    };
    tx.commit().await.unwrap();
    let identity = ProjectsOperator {
        tenant_id: owner.clone(),
        user_id: "fixture-admin".into(),
        username: "fixture.admin".into(),
        roles: [
            "admin-user",
            "tenant-write",
            "projects-read",
            "projects-write",
            "projects-manage",
        ]
        .map(str::to_owned)
        .to_vec(),
    }
    .identity(&owner)
    .unwrap();

    // No row: the lock still holds a key another transaction must wait on.
    let tx = client.transaction().await.unwrap();
    let locked = lock_plugin(&tx, &identity).await.unwrap();
    assert_eq!(
        locked,
        PluginSnapshot {
            enabled: false,
            version: 0
        }
    );
    let mut other = pool.get().await.unwrap();
    let other_tx = other.transaction().await.unwrap();
    other_tx
        .execute("SET LOCAL lock_timeout = '200ms'", &[])
        .await
        .unwrap();
    // What the host's set_state does first: it cannot get past the import.
    assert!(other_tx
        .execute(
            "INSERT INTO sequent_backend.plugin_tenant (tenant_id, plugin_id, data_version, updated_by) \
             VALUES ($1, 'projects', $2, 'someone') ON CONFLICT DO NOTHING",
            &[&owner_id, &data_version],
        )
        .await
        .is_err());
    other_tx.rollback().await.ok();
    // Rolled back with the import's transaction: absence is restored.
    tx.rollback().await.unwrap();
    assert!(client
        .query_opt(
            "SELECT 1 FROM sequent_backend.plugin_tenant WHERE tenant_id=$1 AND plugin_id='projects'",
            &[&owner_id],
        )
        .await
        .unwrap()
        .is_none());

    // Enabled then explicitly disabled after the Preview: the Apply bound to
    // the never-used lifecycle is refused and nothing is turned back on.
    client
        .execute(
            "INSERT INTO sequent_backend.plugin_tenant (tenant_id, plugin_id, state, data_version, version, updated_by) \
             VALUES ($1, 'projects', 'disabled', $2, 2, 'someone')",
            &[&owner_id, &data_version],
        )
        .await
        .unwrap();
    let tx = client.transaction().await.unwrap();
    let status = apply_in(
        &tx,
        &registry().unwrap(),
        &identity,
        input,
        &ConfirmedProjects::Planned(PluginSnapshot {
            enabled: false,
            version: 0,
        }),
    )
    .await
    .unwrap();
    tx.rollback().await.unwrap();
    let ProjectsStatus::Blocked { errors } = &status else {
        panic!("expected the lifecycle refusal, got {status:?}");
    };
    assert!(errors[0].contains("turned on or off"), "{errors:?}");
    assert!(client
        .query_opt(
            "SELECT 1 FROM sequent_backend.plugin_record WHERE tenant_id=$1 AND plugin_id='projects'",
            &[&owner_id],
        )
        .await
        .unwrap()
        .is_none());
    let state: String = client
        .query_one(
            "SELECT state FROM sequent_backend.plugin_tenant WHERE tenant_id=$1 AND plugin_id='projects'",
            &[&owner_id],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(state, "disabled");
}
