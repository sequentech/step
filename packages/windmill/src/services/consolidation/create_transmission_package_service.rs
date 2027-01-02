// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use super::acm_json::get_acm_key_pair;
use super::acm_transaction::generate_transaction_id;
use super::eml_generator::{
    find_miru_annotation, prepend_miru_annotation, MiruAreaAnnotations, MiruElectionAnnotations,
    MiruElectionEventAnnotations, ValidateAnnotations, MIRU_AREA_CCS_SERVERS, MIRU_AREA_STATION_ID,
    MIRU_AREA_THRESHOLD, MIRU_PLUGIN_PREPEND, MIRU_TALLY_SESSION_DATA,
};
use super::logs::create_transmission_package_log;
use super::package_manifest::{
    eml_name, link_returns, package_requester, store_package_manifest, xz_name, StoredReturns,
    ALL_SERVERS_NAME,
};
use super::results_csv::csv_name;
use super::signed_transmission_package::{
    lock_transmission_data, transmission_zone, TallyAnnotations,
};
use super::transmission_package::{
    create_logs_package, create_transmission_package, generate_base_compressed_xml,
    GeneratedReturns,
};
use super::transmission_readiness::{package_problems, readiness_error, INCOMPLETE_CONFIGURATION};
use super::zip::compress_folder_to_zip;
use crate::postgres::area::get_area_by_id;
use crate::postgres::document::get_document;
use crate::postgres::election::get_election_by_id;
use crate::postgres::results_election::get_results_election_by_results_event_id;
use crate::postgres::results_event::get_results_event_by_id;
use crate::postgres::tally_session::{get_tally_session_by_id, update_tally_session_annotation};
use crate::postgres::tally_session_execution::get_last_tally_session_execution;
use crate::services::ceremonies::velvet_tally::generate_initial_state;
use crate::services::compress::extract_archive_to_temp_dir;
use crate::services::consolidation::eml_types::ACMTrustee;
use crate::services::database::get_hasura_pool;
use crate::services::documents::get_document_as_temp_file;
use crate::services::documents::{
    upload_and_return_document, upload_and_return_document_with_annotations,
};
use crate::services::folders::list_files;
use crate::services::reports::generation::ReportRequester;
use crate::services::reports::report_variables::configuration_stamp_without_template;
use crate::services::signing::actions::transmission::{
    guard_transmission_package, sha256_hex, PackageToSign,
};
use crate::services::signing::operational_policy::{
    signing_mode_for_event, OperationalSigningMode,
};
use crate::services::signing::SigningCaller;
use crate::types::miru_plugin::{
    MiruCcsServer, MiruDocument, MiruDocumentHashes, MiruDocumentIds, MiruSignature,
    MiruTransmissionPackageData,
};

/// The media type the results CSV is stored with.
pub const RESULTS_CSV_MEDIA_TYPE: &str = "text/csv";
use crate::{
    postgres::election_event::get_election_event_by_election_area,
    types::miru_plugin::MiruTallySessionData,
};
use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Utc};
use deadpool_postgres::{Client as DbClient, Transaction};
use sequent_core::ballot::Annotations;
use sequent_core::serialization::deserialize_with_path::{deserialize_str, deserialize_value};
use sequent_core::services::translations::Name;
use sequent_core::signatures::ecies_encrypt::generate_ecies_key_pair;
use sequent_core::types::ceremonies::Log;
use sequent_core::types::date_time::TimeZone;
use sequent_core::types::hasura::core::Document;
use sequent_core::types::results::{ResultDocumentType, ResultDocuments};
use sequent_core::util::temp_path::*;
use tempfile::{tempdir, NamedTempFile};
use tracing::{info, instrument, warn};
use uuid::Uuid;
use velvet::pipes::generate_reports::ReportData;

#[instrument(skip(hasura_transaction), err)]
pub async fn download_tally_tar_gz_to_file(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_id: &str,
) -> Result<NamedTempFile> {
    let tally_session_execution = get_last_tally_session_execution(
        hasura_transaction,
        tenant_id,
        election_event_id,
        tally_session_id,
    )
    .await
    .with_context(|| "Error fetching tally session executions")?
    .ok_or(anyhow!("No tally session execution found"))?;

    let results_event_id = tally_session_execution
        .results_event_id
        .clone()
        .ok_or_else(|| anyhow!("Missing results_event_id in tally session execution"))?;

    download_results_event_tar_gz_to_file(
        hasura_transaction,
        tenant_id,
        election_event_id,
        &results_event_id,
    )
    .await
}

/// The original tally archive (`tar_gz_original`) of results event
/// `results_event_id`, of `tenant_id` and `election_event_id`, as a temporary
/// file. It reads only `results_event` and `document` rows, never a tally
/// session's executions.
#[instrument(skip(hasura_transaction), err)]
pub async fn download_results_event_tar_gz_to_file(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    results_event_id: &str,
) -> Result<NamedTempFile> {
    let result_event = get_results_event_by_id(
        hasura_transaction,
        tenant_id,
        election_event_id,
        results_event_id,
    )
    .await
    .with_context(|| "Error fetching results event")?;

    let document_type = ResultDocumentType::TarGzOriginal;
    let document_id = result_event
        .documents
        .ok_or_else(|| anyhow!("Missing documents in results_event"))?
        .get_document_by_type(&document_type)
        .ok_or_else(|| anyhow!(format!("Missing {:?} in results_event", document_type)))?;

    let document = get_document(
        hasura_transaction,
        tenant_id,
        Some(election_event_id.to_string()),
        &document_id,
    )
    .await?
    .ok_or_else(|| anyhow!("Can't find document {}", document_id))?;

    get_document_as_temp_file(tenant_id, &document).await
}

#[instrument(skip(hasura_transaction), err)]
pub async fn update_transmission_package_annotations(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_id: &str,
    area_id: &str,
    election_id: &str,
    transmission_data: Vec<MiruTransmissionPackageData>,
    new_transmission_package_data: MiruTransmissionPackageData,
    tally_annotations: TallyAnnotations,
) -> Result<()> {
    let mut new_transmission_data: Vec<MiruTransmissionPackageData> = transmission_data
        .clone()
        .into_iter()
        .filter(|data| {
            data.area_id != area_id.to_string() || data.election_id != election_id.to_string()
        })
        .collect();
    new_transmission_data.push(new_transmission_package_data);
    let new_transmission_data_str = serde_json::to_string(&new_transmission_data)?;

    let mut new_tally_annotations = tally_annotations.clone();
    let annotation_key = prepend_miru_annotation(MIRU_TALLY_SESSION_DATA);
    new_tally_annotations.insert(
        annotation_key,
        serde_json::Value::String(new_transmission_data_str),
    );
    let new_tally_annotations_value = serde_json::Value::Object(new_tally_annotations);

    info!(
        "Updating tally session annotations: {}",
        new_tally_annotations_value
    );

    update_tally_session_annotation(
        &hasura_transaction,
        tenant_id,
        election_event_id,
        tally_session_id,
        new_tally_annotations_value,
    )
    .await?;

    Ok(())
}

/// The stored archive of every destination's package.
pub struct AllServersDocument {
    pub document: Document,
    /// Uppercase hex SHA-256 of the archive.
    pub sha256: String,
    /// The OVCS public key (PEM) the packages are signed with.
    pub ovcs_public_key: String,
}

/// Uppercase hex SHA-256, as a package's files are named on its page.
pub fn file_sha256(bytes: &[u8]) -> String {
    sha256_hex(bytes).to_uppercase()
}

/// The document of a package sealed again with `signatures`: the same
/// returns, EML and CSV as `previous`, and the new archive.
pub fn resealed_document(
    previous: &MiruDocument,
    all_servers: &AllServersDocument,
    eml_hash: &str,
    created_at: String,
    signatures: Vec<MiruSignature>,
) -> MiruDocument {
    MiruDocument {
        document_ids: MiruDocumentIds {
            all_servers: all_servers.document.id.clone(),
            ..previous.document_ids.clone()
        },
        transaction_id: previous.transaction_id.clone(),
        servers_sent_to: vec![],
        created_at,
        signatures,
        sha256: Some(MiruDocumentHashes {
            eml: eml_hash.to_string(),
            csv: previous
                .sha256
                .as_ref()
                .and_then(|hashes| hashes.csv.clone()),
            all_servers: all_servers.sha256.clone(),
        }),
    }
}

#[instrument(skip_all, err)]
pub async fn generate_all_servers_document(
    hasura_transaction: &Transaction<'_>,
    eml_hash: &str,
    eml: &str,
    compressed_xml_bytes: Vec<u8>,
    ccs_servers: &Vec<MiruCcsServer>,
    area_annotations: &MiruAreaAnnotations,
    election_event_annotations: &MiruElectionEventAnnotations,
    election_event_id: &str,
    tenant_id: &str,
    time_zone: TimeZone,
    now_utc: DateTime<Utc>,
    server_signatures: Vec<ACMTrustee>,
    logs: &Vec<Log>,
    election_annotations: &MiruElectionAnnotations,
    transaction_id: &str,
    requester: &ReportRequester,
) -> Result<AllServersDocument> {
    let acm_key_pair = get_acm_key_pair(hasura_transaction, tenant_id, election_event_id).await?;
    let temp_dir = tempdir().with_context(|| "Error generating temp directory")?;
    let temp_dir_path = temp_dir.path();

    for ccs_server in ccs_servers {
        let server_path = temp_dir_path.join(&ccs_server.tag);
        std::fs::create_dir(server_path.clone())
            .with_context(|| format!("Error generating directory {:?}", server_path.clone()))?;
        let zip_file_path = server_path.join(format!("er_{}.zip", area_annotations.station_id));
        create_transmission_package(
            eml_hash,
            eml,
            time_zone.clone(),
            now_utc.clone(),
            election_event_annotations,
            compressed_xml_bytes.clone(),
            &acm_key_pair,
            &ccs_server.public_key_pem,
            area_annotations,
            &zip_file_path,
            &server_signatures,
            &election_annotations,
        )
        .await?;
        let with_logs = ccs_server.send_logs.clone().unwrap_or_default();
        if with_logs {
            let zip_file_path = server_path.join(format!("al_{}.zip", area_annotations.station_id));
            create_logs_package(
                time_zone.clone(),
                now_utc.clone(),
                election_event_annotations,
                &election_annotations,
                &acm_key_pair,
                &ccs_server.public_key_pem,
                area_annotations,
                &zip_file_path,
                &server_signatures,
                logs,
            )
            .await?;
        }
    }

    let dst_file = generate_temp_file("all_servers", ".zip")?;
    let dst_file_path = dst_file.path();
    let dst_file_string = dst_file_path.to_string_lossy().to_string();

    compress_folder_to_zip(temp_dir_path, dst_file.path())?;
    let file_size =
        get_file_size(dst_file_string.as_str()).with_context(|| "Error obtaining file size")?;

    let archive =
        std::fs::read(dst_file_path).with_context(|| "Error reading the servers' archive")?;
    let manifest_link = store_package_manifest(
        hasura_transaction,
        tenant_id,
        election_event_id,
        &StoredReturns {
            transaction_id,
            eml: eml.as_bytes(),
            compressed: &compressed_xml_bytes,
        },
        &archive,
    )
    .await?;

    let document = match manifest_link {
        Some((annotations, manifest)) => {
            let document = upload_and_return_document_with_annotations(
                &hasura_transaction,
                &dst_file_string,
                file_size,
                "applization/zip",
                tenant_id,
                Some(election_event_id.to_string()),
                ALL_SERVERS_NAME,
                None,
                false,
                &annotations,
            )
            .await?;
            manifest.log(hasura_transaction, requester).await?;
            document
        }
        None => {
            upload_and_return_document(
                &hasura_transaction,
                &dst_file_string,
                file_size,
                "applization/zip",
                tenant_id,
                Some(election_event_id.to_string()),
                ALL_SERVERS_NAME,
                None,
                false,
            )
            .await?
        }
    };

    Ok(AllServersDocument {
        document,
        sha256: file_sha256(&archive),
        ovcs_public_key: acm_key_pair.public_key_pem,
    })
}

#[instrument(err)]
pub async fn create_transmission_package_service(
    tenant_id: &str,
    election_id: &str,
    area_id: &str,
    tally_session_id: &str,
    force: bool,
    requester: Option<SigningCaller>,
) -> Result<()> {
    let mut hasura_db_client: DbClient = get_hasura_pool()
        .await
        .get()
        .await
        .with_context(|| "Error acquiring hasura connection pool")?;
    let hasura_transaction = hasura_db_client
        .transaction()
        .await
        .with_context(|| "Error acquiring hasura transaction")?;
    let election_event =
        get_election_event_by_election_area(&hasura_transaction, tenant_id, election_id, area_id)
            .await
            .with_context(|| "Error fetching election event")?;

    let tally_session = get_tally_session_by_id(
        &hasura_transaction,
        tenant_id,
        &election_event.id,
        tally_session_id,
    )
    .await
    .with_context(|| "Error fetching tally session")?;

    let transmission_data: MiruTallySessionData = tally_session.get_annotations().unwrap_or(vec![]);

    let found_package = transmission_data.clone().into_iter().find(|data| {
        data.area_id == area_id.to_string() && data.election_id == election_id.to_string()
    });

    if found_package.is_some() && !force {
        info!("transmission package already found, skipping");
        return Ok(());
    }

    let Some(election) = get_election_by_id(
        &hasura_transaction,
        tenant_id,
        &election_event.id,
        election_id,
    )
    .await?
    else {
        info!("Election not found");
        return Ok(());
    };
    let area = get_area_by_id(&hasura_transaction, tenant_id, &area_id)
        .await
        .with_context(|| format!("Error fetching area {}", area_id))?
        .ok_or_else(|| anyhow!("Can't find area {}", area_id))?;

    let tar_gz_file = download_tally_tar_gz_to_file(
        &hasura_transaction,
        tenant_id,
        &election_event.id,
        tally_session_id,
    )
    .await?;

    let tally_path = extract_archive_to_temp_dir(tar_gz_file.path(), false)?;

    let tally_path_path = tally_path.into_path();

    list_files(&tally_path_path)?;

    let state = generate_initial_state(&tally_path_path, "decode-ballots")?;

    let results = state.get_results(true)?;

    let tally_id = tally_session_id;
    let transaction_id = generate_transaction_id().to_string();
    let now_utc = Utc::now();
    // The package is dated in the event's primary zone.
    let zone =
        transmission_zone(&hasura_transaction, tenant_id, &election_event.id, now_utc).await?;
    let time_zone = zone.offset;
    let now_local = now_utc.with_timezone(&zone.zone);

    let Some(result) = results
        .into_iter()
        .find(|result| result.election_id == election_id)
    else {
        info!("Can't find election report for election {}", election_id);
        return Ok(());
    };
    let reports: Vec<ReportData> = result
        .reports
        .into_iter()
        .filter(|result| {
            let Some(basic_area) = result.area.clone() else {
                return false;
            };
            return basic_area.id == area_id;
        })
        .map(|report_computed| report_computed.into())
        .collect();
    // Every MIRU field the package reads, from the live records and the
    // completed tally, before any is used: all problems at once.
    let problems = package_problems(&election_event, &election, &area, &reports);
    if let Some(message) = readiness_error(&problems) {
        // The task log is the tenant's: the details, identifiers and field
        // names only, go to the server log.
        warn!("{message}");
        return Err(anyhow!(INCOMPLETE_CONFIGURATION));
    }
    let election_event_annotations = election_event.get_annotations()?;
    let election_annotations = election.get_annotations()?;
    let area_annotations = area.get_annotations()?;
    let area_station_id = area_annotations.station_id.clone();
    let threshold = area_annotations.threshold.clone();
    let ccs_servers = area_annotations.ccs_servers.clone();
    let stamp =
        configuration_stamp_without_template(&hasura_transaction, tenant_id, &election_event.id)
            .await?;
    let GeneratedReturns {
        compressed_xml: base_compressed_xml,
        eml,
        eml_hash,
        csv,
    } = generate_base_compressed_xml(
        tally_id,
        &transaction_id,
        time_zone.clone(),
        now_utc.clone(),
        &election_event_annotations,
        &election_annotations,
        &area_annotations,
        &reports,
        stamp.as_ref(),
    )
    .await?;

    // With the transmit-results rule, the package waits for its signatures:
    // its request starts before anything is stored, and takes the event's
    // signing lock before the tally session's row lock below.
    let parse = |value: &str, what: &str| {
        Uuid::parse_str(value).with_context(|| format!("Error parsing the {what}"))
    };
    let eml_document_id = Uuid::new_v4();
    let signing_request = guard_transmission_package(
        &hasura_transaction,
        requester.as_ref(),
        &PackageToSign {
            tenant_id: parse(tenant_id, "tenant id")?,
            election_event_id: parse(&election_event.id, "election event id")?,
            election_id: parse(election_id, "election id")?,
            area_id: parse(area_id, "area id")?,
            tally_session_id,
            eml_document_id,
            eml: eml.as_bytes(),
            package: &base_compressed_xml,
            servers: &ccs_servers,
        },
    )
    .await
    .map_err(|error| anyhow!("Error starting the package's signing request: {error}"))?;
    // The package keeps the Post's 2025 threshold: a signed package's count
    // is its request's (the send checks it); a package whose request ended
    // without running goes back to the Post's minimum.

    // The packages as they stand under the tally session's row lock: no
    // other writer's change is lost.
    let locked = lock_transmission_data(
        &hasura_transaction,
        tenant_id,
        &election_event.id,
        tally_session_id,
    )
    .await?;
    let found_package = locked
        .packages
        .iter()
        .find(|data| data.area_id == area_id && data.election_id == election_id)
        .cloned();
    if found_package.is_some() && !force {
        info!("transmission package created meanwhile, skipping");
        return Ok(());
    }

    // upload .xz
    let xz_name = xz_name(&transaction_id);
    let (temp_path, temp_path_string, file_size) =
        write_into_named_temp_file(&base_compressed_xml, &xz_name, ".xz")?;
    let xz_document = upload_and_return_document(
        &hasura_transaction,
        &temp_path_string,
        file_size,
        "applization/xml",
        tenant_id,
        Some(election_event.id.to_string()),
        &xz_name,
        None,
        false,
    )
    .await?;

    // upload eml
    let eml_name = eml_name(&transaction_id);
    let (temp_path, temp_path_string, file_size) =
        write_into_named_temp_file(&eml.as_bytes().to_vec(), &eml_name, ".eml")?;
    let eml_document = upload_and_return_document(
        &hasura_transaction,
        &temp_path_string,
        file_size,
        "applization/xml",
        tenant_id,
        Some(election_event.id.to_string()),
        &eml_name,
        Some(eml_document_id.to_string()),
        false,
    )
    .await?;

    // upload the results csv
    let csv_name = csv_name(&transaction_id);
    let (_csv_temp_path, csv_temp_path_string, csv_file_size) =
        write_into_named_temp_file(&csv.as_bytes().to_vec(), &csv_name, ".csv")?;
    let csv_document = upload_and_return_document(
        &hasura_transaction,
        &csv_temp_path_string,
        csv_file_size,
        RESULTS_CSV_MEDIA_TYPE,
        tenant_id,
        Some(election_event.id.to_string()),
        &csv_name,
        None,
        false,
    )
    .await?;

    let area_name = area.name.clone().unwrap_or("".into());
    let mut logs = if let Some(package) = found_package {
        package.logs.clone()
    } else {
        vec![]
    };

    let election_name = election.get_name(&election.get_default_language());
    logs.push(create_transmission_package_log(
        &now_local,
        election_id,
        &election_name,
        area_id,
        &area_name,
    ));

    let all_servers_document = generate_all_servers_document(
        &hasura_transaction,
        &eml_hash,
        &eml,
        base_compressed_xml.clone(),
        &ccs_servers,
        &area_annotations,
        &election_event_annotations,
        &election_event.id,
        tenant_id,
        time_zone.clone(),
        now_utc.clone(),
        vec![],
        &logs,
        &election_annotations,
        &transaction_id,
        &package_requester(requester.as_ref()),
    )
    .await?;
    link_returns(
        &hasura_transaction,
        tenant_id,
        &election_event.id,
        &all_servers_document.document,
        [&eml_document.id, &xz_document.id],
    )
    .await?;

    // Register all generated objects as operational before their document
    // rows are visible. In hard mode the provisional archive and loose
    // EML/XZ/CSV never become generic-download or export candidates.
    let scoped_tenant = parse(tenant_id, "tenant id")?;
    let event = parse(&election_event.id, "event id")?;
    if signing_mode_for_event(&hasura_transaction, scoped_tenant, event).await?
        == OperationalSigningMode::HsmRequired
    {
        let tally = parse(tally_session_id, "tally session id")?;
        let election = parse(election_id, "election id")?;
        let country = parse(area_id, "area id")?;
        let revision = parse(
            &all_servers_document.document.id,
            "provisional archive document id",
        )?;
        for (kind, id, hash) in [
            (
                "archive",
                all_servers_document.document.id.as_str(),
                all_servers_document.sha256.to_ascii_lowercase(),
            ),
            ("eml", eml_document.id.as_str(), sha256_hex(eml.as_bytes())),
            (
                "xz",
                xz_document.id.as_str(),
                sha256_hex(&base_compressed_xml),
            ),
            ("csv", csv_document.id.as_str(), sha256_hex(csv.as_bytes())),
        ] {
            let document_id = parse(id, "operational artifact document id")?;
            let registered: bool = hasura_transaction.query_one(
                "SELECT sequent_backend.operational_miru_register_artifact($1,$2,$3,$4,$5,$6,$7,$8,$9,NULL)",
                &[&scoped_tenant,&event,&tally,&election,&country,&revision,&document_id,&kind,&hash],
            ).await?.try_get(0)?;
            if !registered {
                return Err(anyhow!("Cannot classify new operational MIRU output"));
            }
        }
    }

    let new_transmission_package_data = MiruTransmissionPackageData {
        election_id: election_id.to_string(),
        area_id: area_id.to_string(),
        servers: ccs_servers.clone(),
        documents: vec![MiruDocument {
            document_ids: MiruDocumentIds {
                eml: eml_document.id.clone(),
                xz: xz_document.id.clone(),
                all_servers: all_servers_document.document.id.clone(),
                csv: Some(csv_document.id.clone()),
            },
            transaction_id: transaction_id.clone(),
            servers_sent_to: vec![],
            created_at: now_local.to_rfc3339(),
            signatures: vec![],
            sha256: Some(MiruDocumentHashes {
                eml: eml_hash.clone(),
                csv: Some(file_sha256(csv.as_bytes())),
                all_servers: all_servers_document.sha256.clone(),
            }),
        }],
        logs,
        threshold: threshold,
        signing_request,
        ovcs_public_key: Some(all_servers_document.ovcs_public_key.clone()),
    };
    update_transmission_package_annotations(
        &hasura_transaction,
        tenant_id,
        &election_event.id,
        tally_session_id,
        area_id,
        election_id,
        locked.packages,
        new_transmission_package_data,
        locked.annotations,
    )
    .await?;

    hasura_transaction
        .commit()
        .await
        .with_context(|| "error comitting transaction")?;
    crate::tasks::audit_log_outbox::kick_audit_log_outbox();
    Ok(())
}
