// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The check before an election event import reads anything: a signed
//! configuration package is verified against the tenant's trust, its
//! revision must be newer than the last one imported, and only then is its
//! importable archive handed to the importer. An unsigned file is refused
//! where the tenant requires signatures.

use std::collections::BTreeMap;
use std::io::Write;

use anyhow::{anyhow, Context, Result};
use deadpool_postgres::Transaction;
use sequent_core::election_config::companion::{companion_of, CompanionEvent, CompanionRole};
use sequent_core::election_config::manifest::Manifest;
use sequent_core::election_config::package_verify::{
    already_imported, crls_from_pem, importable_member, Admission, ConfigurationSigning, Freshness,
    VerifiedPackage, CONFIGURATION_SIGNING_SETTING,
};
use sequent_core::election_config::problem::{Code, Problem};
use sequent_core::election_config::schedule_scope::{select_member, ScheduleTarget, SCOPED_PREFIX};
use sequent_core::election_config::Rejected;
use tempfile::NamedTempFile;
use tracing::{info, instrument};

use crate::postgres::configuration_packages;
use crate::postgres::tenant::get_tenant_by_id;
use crate::services::browser_package_policy::{admit_with_policy, freshness, BrowserPolicy};
use crate::services::electoral_log::{ElectoralLog, ElectoralLogAdminContext};
use crate::services::electoral_log_board::get_event_board;
use crate::services::import::rejection::reject;
use electoral_log::messages::newtypes::{
    ConfigurationDesignDigest, ConfigurationPackageAction, ConfigurationPackageDetails,
    ConfigurationPackageImportDetails,
};

const WHAT: &str = "configuration package";

/// Which event of a signed configuration an import creates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageMember {
    /// The package on its own, as every import before companion events. A
    /// package that declares companions is refused this way: its official
    /// event would be imported without them.
    Standalone,
    /// The configuration's own event, imported in the same transaction as
    /// every companion the package declares.
    Official,
    /// A companion the signed content declares, imported beside the official
    /// event from the same verified manifest.
    Companion(CompanionRole),
}

/// Whether the event-zip member `file_name` is the census of `member`.
///
/// The ERT companion's census is exactly the member its signed declaration
/// names (`declared_ert_census`), whose path and digest the verifiers bound
/// to the approved bytes; the official census is never its census. Every
/// other member's census is the official one, and never the ERT member.
pub fn is_census_for(
    member: PackageMember,
    file_name: &str,
    declared_ert_census: Option<&str>,
) -> bool {
    let is_ert = declared_ert_census.is_some_and(|declared| declared == file_name)
        || file_name.rsplit('/').next().is_some_and(|name| {
            name.starts_with(&format!(
                "{}-",
                sequent_core::election_config::companion::ERT_CENSUS_MEMBER_STEM
            ))
        });
    match member {
        PackageMember::Companion(CompanionRole::Rehearsal) => {
            declared_ert_census.is_some_and(|declared| declared == file_name)
        }
        PackageMember::Standalone
        | PackageMember::Official
        | PackageMember::Companion(CompanionRole::FinalTest) => {
            !is_ert && sequent_core::election_config::package_contract::is_census_member(file_name)
        }
    }
}

/// The display-name suffix `member`'s signed declaration carries: `ERT` for
/// the ERT companion, nothing for any other member.
pub fn display_name_suffix(member: PackageMember, manifest: &Manifest) -> Option<String> {
    match member {
        PackageMember::Companion(role) => companion_of(&manifest.content.companion_events, role)
            .and_then(|companion| companion.display_name_suffix.clone()),
        PackageMember::Standalone | PackageMember::Official => None,
    }
}

/// The suffix, per interface language, the Admin Portal shows after a
/// companion event's alias, so that the final test (FTL) and the rehearsal
/// (ERT) are never shown with the official event's name. English and
/// Tagalog are given; any other language falls back to English.
///
/// Derived from the companion's role only, never read from the package: the
/// signed declaration of a final test carries no suffix (the verifier
/// refuses one) and the event's presentation, where its alias lives, is part
/// of the signed ballot design digest, so neither can carry it. The same
/// role always gives the same suffixes, so every import of a package stores
/// the same labels.
pub fn localized_display_name_suffixes(member: PackageMember) -> BTreeMap<String, String> {
    let pairs: &[(&str, &str)] = match member {
        PackageMember::Companion(CompanionRole::FinalTest) => {
            &[("en", "(Final Test)"), ("tl", "(Huling Pagsubok)")]
        }
        PackageMember::Companion(CompanionRole::Rehearsal) => &[("en", "(ERT)"), ("tl", "(ERT)")],
        PackageMember::Standalone | PackageMember::Official => &[],
    };
    pairs
        .iter()
        .map(|(language, suffix)| (language.to_string(), suffix.to_string()))
        .collect()
}

/// The SHA-256 the signed package declares for `member`'s census
/// `file_name`: the ERT companion's bound census digest for the ERT event,
/// and for any other member the signed file entry of that census (at any
/// depth of the package). `None` when the package declares none, which
/// readiness reports as an uncertified census rather than trusting the
/// bytes it was handed.
pub fn declared_census_sha256(
    member: PackageMember,
    manifest: &Manifest,
    file_name: &str,
) -> Option<String> {
    fn find<'a>(
        files: &'a [sequent_core::election_config::manifest::FileEntry],
        name: &str,
    ) -> Vec<&'a sequent_core::election_config::manifest::FileEntry> {
        let mut found = Vec::new();
        for file in files {
            if file.path == name {
                found.push(file);
            }
            found.extend(find(&file.members, name));
        }
        found
    }
    match member {
        PackageMember::Companion(CompanionRole::Rehearsal) => {
            companion_of(&manifest.content.companion_events, CompanionRole::Rehearsal)
                .and_then(|companion| companion.census.as_ref())
                .filter(|census| census.member == file_name)
                .map(|census| census.sha256.clone())
        }
        PackageMember::Standalone
        | PackageMember::Official
        | PackageMember::Companion(CompanionRole::FinalTest) => {
            match find(&manifest.content.files, file_name).as_slice() {
                [one] => Some(one.sha256.clone()),
                _ => None,
            }
        }
    }
}

/// The census member the ERT companion's signed declaration names.
pub fn declared_ert_census(manifest: &Manifest) -> Option<&str> {
    companion_of(&manifest.content.companion_events, CompanionRole::Rehearsal)
        .and_then(|companion| companion.census.as_ref())
        .map(|census| census.member.as_str())
}

/// Inline dates, before the event has been deserialized. A malformed non-null
/// value is not empty. The legacy document is parsed by its normal validator.
pub fn has_inline_schedule(document: &serde_json::Value) -> bool {
    match document.get("scheduled_events") {
        None | Some(serde_json::Value::Null) => false,
        Some(serde_json::Value::Array(rows)) => !rows.is_empty(),
        Some(_) => true,
    }
}

/// The same structured rejection in the desktop check-only and the worker.
pub fn schedule_rejection(reason: String) -> anyhow::Error {
    reject(
        "election event file",
        Problem::error(Code::InvalidValue, "scheduled events", reason),
    )
}

/// Scope is derived from the verified member in the receiver, never a UI
/// parameter. Leave legacy events byte-for-byte untouched without a JSON pass.
pub fn project_parameters(
    raw: String,
    entries: &[(String, Vec<u8>)],
    declared: Option<&[CompanionEvent]>,
    member: PackageMember,
) -> Result<String> {
    use sequent_core::election_config::parameter_scope;
    let refused = |reason: String| {
        reject(
            "election event file",
            Problem::error(Code::InvalidValue, parameter_scope::MEMBER, reason),
        )
    };
    let rows = parameter_scope::from_archive(
        entries
            .iter()
            .map(|(name, bytes)| (name.as_str(), bytes.as_slice())),
        declared,
    )
    .map_err(refused)?;
    if rows.is_empty() {
        return Ok(raw);
    }
    let mut document = serde_json::from_str(&raw).map_err(|err| {
        reject(
            "election event file",
            sequent_core::election_config::import_problems::not_json(&err),
        )
    })?;
    parameter_scope::apply(&mut document, &rows, member.event_target()).map_err(refused)?;
    Ok(serde_json::to_string(&document)?)
}

impl PackageMember {
    pub fn event_target(self) -> ScheduleTarget {
        match self {
            Self::Standalone | Self::Official => ScheduleTarget::Live,
            Self::Companion(CompanionRole::Rehearsal) => ScheduleTarget::Ert,
            Self::Companion(CompanionRole::FinalTest) => ScheduleTarget::Ftl,
        }
    }

    /// Choose the schedule *once*, before any event or date is inserted. Only
    /// the importer supplies the role, from the verified package declaration;
    /// neither the event's display name nor an uploaded field selects it.
    pub fn schedule_member<'a>(
        self,
        names: impl IntoIterator<Item = &'a str>,
        signed: bool,
        has_inline_schedule: bool,
    ) -> Result<Option<&'a str>, String> {
        let name = select_member(names, self.event_target())?;
        if name.is_some_and(|name| name.starts_with(SCOPED_PREFIX)) {
            if !signed {
                return Err("Event-specific schedules require a signed configuration package; import the complete signed delivery, not its extracted event ZIP.".into());
            }
            if has_inline_schedule {
                return Err(
                    "Event-specific schedules cannot be mixed with inline event schedules.".into(),
                );
            }
        }
        Ok(name)
    }

    /// The external id this member's import is recorded under, and whose
    /// last imported revision it must be newer than: the configuration's own
    /// for its event, the declared companion's for a companion. The signed
    /// manifest is the same for both; only the record's key differs, so each
    /// event keeps a revision chain of its own.
    pub fn chain_key(self, manifest: &Manifest) -> Result<String, Problem> {
        let configuration = &manifest.configuration.external_id;
        let companions = &manifest.content.companion_events;
        match self {
            PackageMember::Standalone => {
                match super::configuration_package_sections::companion_admission_problem(
                    companions,
                    configuration,
                ) {
                    Some(problem) => Err(problem),
                    None => Ok(configuration.clone()),
                }
            }
            PackageMember::Official => Ok(configuration.clone()),
            PackageMember::Companion(role) => companion_of(companions, role)
                .map(|companion| companion.external_id.clone())
                .ok_or_else(|| {
                    Problem::error(
                        Code::InvalidValue,
                        "manifest.content.companion_events",
                        format!(
                            "configuration '{configuration}' declares no {} companion event",
                            role.as_str()
                        ),
                    )
                    .id("package.companion-not-declared")
                    .detail("role", role.as_str())
                }),
        }
    }

    /// The external id the imported event is stored with, where it differs
    /// from the one its document carries: a companion's own.
    pub fn stored_external_id(self, manifest: &Manifest) -> Result<Option<String>, Problem> {
        match self {
            PackageMember::Companion(_) => self.chain_key(manifest).map(Some),
            PackageMember::Standalone | PackageMember::Official => Ok(None),
        }
    }
}

/// The tenant's `configuration_signing` setting, if it has one.
pub async fn tenant_setting(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
) -> Result<Option<ConfigurationSigning>> {
    let tenant = get_tenant_by_id(hasura_transaction, tenant_id).await?;
    tenant
        .settings
        .as_ref()
        .and_then(|settings| settings.get(CONFIGURATION_SIGNING_SETTING))
        .map(|value| {
            serde_json::from_value(value.clone()).with_context(|| {
                format!("the tenant's {CONFIGURATION_SIGNING_SETTING} is malformed")
            })
        })
        .transpose()
}

/// Admits the file at `temp_file`: returns the file the importer reads (the
/// package's importable archive, for a package) and the verified package.
pub async fn admit_document(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    temp_file: NamedTempFile,
) -> Result<(NamedTempFile, Option<Box<VerifiedPackage>>)> {
    admit_document_as(
        hasura_transaction,
        tenant_id,
        temp_file,
        PackageMember::Standalone,
    )
    .await
}

/// Admits the file at `temp_file` as `member` of its package, like
/// [`admit_document`].
#[instrument(skip(hasura_transaction, temp_file), err)]
pub async fn admit_document_as(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    temp_file: NamedTempFile,
    member: PackageMember,
) -> Result<(NamedTempFile, Option<Box<VerifiedPackage>>)> {
    let bytes = std::fs::read(temp_file.path()).context("could not read the uploaded file")?;
    // One import per tenant at a time, from here until the importer records
    // it: a concurrent package would not see this one's revision or the
    // revocation lists it brings, and the tenant's signing setting can't
    // change under any import, signed or not, while it runs (the setter
    // takes the same lock).
    configuration_packages::lock_imports(hasura_transaction, tenant_id).await?;
    let setting = tenant_setting(hasura_transaction, tenant_id).await?;
    let lists = configuration_packages::revocation_lists(hasura_transaction, tenant_id).await?;

    // Format 2 is bound to this tenant and its current policy digest.
    let policy = BrowserPolicy::load_with_db(hasura_transaction, tenant_id).await;
    let verified = match admit_with_policy(
        &bytes,
        setting.as_ref(),
        tenant_id,
        lists,
        chrono::Utc::now(),
        &policy,
    ) {
        Ok(Admission::Unsigned) if member == PackageMember::Standalone => {
            return Ok((temp_file, None))
        }
        Ok(Admission::Unsigned) => {
            return Err(anyhow!(
                "an event paired with others is imported only from a signed configuration package"
            ))
        }
        Ok(Admission::Verified(verified)) => verified,
        Err(report) => return Err(anyhow::Error::new(Rejected::new(WHAT, report))),
    };

    let configuration = &verified.manifest.configuration;
    // Before anything is read under its chain key: a package that also
    // creates a companion event is never imported as its official event alone.
    let chain_key = member
        .chain_key(&verified.manifest)
        .map_err(|problem| reject(WHAT, problem))?;
    let last =
        configuration_packages::last_import(hasura_transaction, tenant_id, &chain_key).await?;
    match freshness(&verified, last.as_ref()) {
        Ok(Freshness::New) => {}
        Ok(Freshness::AlreadyImported) => {
            return Err(reject(WHAT, already_imported(configuration.revision)));
        }
        Err(problem) => return Err(reject(WHAT, problem)),
    }

    let archive = importable_member(&verified).map_err(|problem| reject(WHAT, problem))?;
    let mut importable = NamedTempFile::new().context("could not create a temporary file")?;
    importable.write_all(archive)?;
    importable.flush()?;
    info!(
        external_id = %configuration.external_id,
        chain_key = %chain_key,
        revision = configuration.revision,
        manifest_sha256 = %verified.manifest_sha256,
        "verified configuration package"
    );
    Ok((importable, Some(verified)))
}

/// The electoral log entry of an import, posted to the new event's board.
pub async fn log_import(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    package: &VerifiedPackage,
    initiator: Option<&ElectoralLogAdminContext>,
) -> Result<()> {
    let slug = std::env::var("ENV_SLUG").context("missing env var ENV_SLUG")?;
    let board_name = get_event_board(tenant_id, election_event_id, &slug);
    let electoral_log = ElectoralLog::new(
        hasura_transaction,
        tenant_id,
        Some(election_event_id),
        board_name.as_str(),
    )
    .await?;
    electoral_log
        .post_configuration_package(
            election_event_id.to_string(),
            import_log_details(package),
            initiator.map(|initiator| initiator.user_id.clone()),
            initiator.and_then(|initiator| initiator.username.clone()),
        )
        .await
}

fn import_log_details(package: &VerifiedPackage) -> ConfigurationPackageImportDetails {
    ConfigurationPackageImportDetails {
        package: ConfigurationPackageDetails {
            action: ConfigurationPackageAction::Imported,
            external_id: package.manifest.configuration.external_id.clone(),
            revision: package.manifest.configuration.revision,
            manifest_sha256: package.manifest_sha256.clone(),
            design_digests: package
                .manifest
                .content
                .ballot_designs
                .iter()
                .map(|design| ConfigurationDesignDigest {
                    area: design.area.clone(),
                    election: design.election.clone(),
                    sha256: design.sha256.clone(),
                })
                .collect(),
        },
        content_hash: package.manifest.content_sha256.clone(),
    }
}

/// Records an imported package and keeps the revocation lists it carried,
/// so a revoked key's packages are refused from now on.
pub async fn record(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    package: &VerifiedPackage,
) -> Result<()> {
    record_as(
        hasura_transaction,
        tenant_id,
        election_event_id,
        package,
        PackageMember::Standalone,
    )
    .await
}

/// Records an imported package as `member` of it, under that member's chain
/// key, like [`record`].
pub async fn record_as(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    package: &VerifiedPackage,
    member: PackageMember,
) -> Result<()> {
    let chain_key = member
        .chain_key(&package.manifest)
        .map_err(|problem| reject(WHAT, problem))?;
    configuration_packages::record_import(
        hasura_transaction,
        tenant_id,
        election_event_id,
        package,
        &chain_key,
    )
    .await?;
    let mut lists = Vec::new();
    for pem in &package.manifest.revocation_lists {
        lists.extend(crls_from_pem(pem).map_err(|error| anyhow!(error))?);
    }
    configuration_packages::remember_revocation_lists(hasura_transaction, tenant_id, &lists).await
}

/// The checksum typed with an upload, where it still has something to check.
///
/// A verified package was checked file by file against its signed manifest,
/// so a hand-typed checksum of the upload has nothing to add.
pub fn typed_checksum<P>(typed: Option<String>, package: Option<&P>) -> Option<String> {
    match package {
        Some(_) => None,
        None => typed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_import_logs_the_verified_content_hash_separately_from_the_manifest_hash() {
        let package = VerifiedPackage {
            scheme: sequent_core::election_config::package_verify::VerificationScheme::Certificate,
            manifest: serde_json::from_value(serde_json::json!({
                "format": "sequent.configuration-manifest/1",
                "configuration": {"external_id": "approved-configuration", "name": "Election", "revision": 9, "previous": null},
                "content_sha256": "cd".repeat(32),
                "content": {"files": [], "ballot_designs": [], "reports": []},
                "approvals": [],
                "produced": {"at": "2026-10-17T00:00:00Z", "custodian": "Custodian", "key_label": "configuration", "producer": {}}
            })).unwrap(),
            manifest_sha256: "ab".repeat(32),
            signer: sequent_core::election_config::package_verify::CertificateIdentity {
                subject: "Signer".into(), issuer: "Issuer".into(), serial: "1".into(), fingerprint_sha256: "ef".repeat(32),
                spki_sha256: "12".repeat(32),
            },
            approvers: vec![],
            members: vec![],
            signer_id: None,
            approver_ids: vec![],
        };
        let details = import_log_details(&package);
        assert_eq!(details.content_hash, "cd".repeat(32));
        assert_eq!(details.package.manifest_sha256, "ab".repeat(32));
        assert_eq!(details.package.external_id, "approved-configuration");
        assert_eq!(details.package.revision, 9);
    }

    fn manifest(companions: serde_json::Value) -> Manifest {
        serde_json::from_value(serde_json::json!({
            "format": "sequent.configuration-manifest/1",
            "configuration": {"external_id": "ov-2028", "name": "Election", "revision": 3, "previous": null},
            "content_sha256": "cd".repeat(32),
            "content": {"files": [], "ballot_designs": [], "reports": [], "companion_events": companions},
            "approvals": [],
            "produced": {"at": "2026-10-17T00:00:00Z", "custodian": "Custodian", "key_label": "configuration", "producer": {}}
        }))
        .unwrap()
    }

    #[test]
    fn each_member_of_a_paired_package_is_recorded_under_its_own_external_id() {
        let paired = manifest(serde_json::json!([
            {"role": "final-test", "external_id": "ov-2028-tfl"}
        ]));
        assert_eq!(
            PackageMember::Official.chain_key(&paired).unwrap(),
            "ov-2028"
        );
        assert_eq!(
            PackageMember::Companion(CompanionRole::FinalTest)
                .chain_key(&paired)
                .unwrap(),
            "ov-2028-tfl"
        );
        assert_eq!(
            PackageMember::Companion(CompanionRole::FinalTest)
                .stored_external_id(&paired)
                .unwrap()
                .as_deref(),
            Some("ov-2028-tfl")
        );
        assert_eq!(
            PackageMember::Official.stored_external_id(&paired).unwrap(),
            None
        );
        assert_eq!(
            crate::postgres::configuration_packages::companion_role(&paired, "ov-2028-tfl"),
            Some(CompanionRole::FinalTest)
        );
        assert_eq!(
            crate::postgres::configuration_packages::companion_role(&paired, "ov-2028"),
            None
        );
    }

    #[test]
    fn each_member_of_an_ert_package_is_recorded_under_its_own_external_id() {
        let with_ert = manifest(serde_json::json!([
            {"role": "final-test", "external_id": "ov-2028-tfl"},
            {
                "role": "ert",
                "external_id": "ov-2028-ert",
                "display_name_suffix": "ERT",
                "census": {"member": "ert_census-e1.csv", "sha256": "ab".repeat(32)}
            }
        ]));
        assert_eq!(
            PackageMember::Official.chain_key(&with_ert).unwrap(),
            "ov-2028"
        );
        assert_eq!(
            PackageMember::Companion(CompanionRole::FinalTest)
                .chain_key(&with_ert)
                .unwrap(),
            "ov-2028-tfl"
        );
        let ert = PackageMember::Companion(CompanionRole::Rehearsal);
        assert_eq!(ert.chain_key(&with_ert).unwrap(), "ov-2028-ert");
        assert_eq!(
            ert.stored_external_id(&with_ert).unwrap().as_deref(),
            Some("ov-2028-ert")
        );
        assert_eq!(
            crate::postgres::configuration_packages::companion_role(&with_ert, "ov-2028-ert"),
            Some(CompanionRole::Rehearsal)
        );
        // Never imported as its official event alone.
        assert_eq!(
            PackageMember::Standalone
                .chain_key(&with_ert)
                .unwrap_err()
                .id
                .as_deref(),
            Some("package.companions-unsupported")
        );
    }

    #[test]
    fn only_the_ert_companion_takes_its_signed_display_suffix() {
        let with_ert = manifest(serde_json::json!([
            {"role": "final-test", "external_id": "ov-2028-tfl"},
            {
                "role": "ert",
                "external_id": "ov-2028-ert",
                "display_name_suffix": "ERT",
                "census": {"member": "ert_census-e1.csv", "sha256": "ab".repeat(32)}
            }
        ]));
        assert_eq!(
            display_name_suffix(
                PackageMember::Companion(CompanionRole::Rehearsal),
                &with_ert
            ),
            Some("ERT".to_string())
        );
        for member in [
            PackageMember::Official,
            PackageMember::Standalone,
            PackageMember::Companion(CompanionRole::FinalTest),
        ] {
            assert_eq!(display_name_suffix(member, &with_ert), None);
        }
        let labels = super::super::import_election_event::labeled_with_display_suffix(
            Some(serde_json::json!({"kept": "yes"})),
            "ERT",
        );
        assert_eq!(
            labels,
            serde_json::json!({"kept": "yes", "display_name_suffix": "ERT"})
        );
        assert_eq!(
            super::super::import_election_event::labeled_with_display_suffix(
                Some(serde_json::json!("not an object")),
                "ERT"
            ),
            serde_json::json!({"display_name_suffix": "ERT"})
        );
    }

    #[test]
    fn the_final_test_and_ert_take_their_own_alias_suffix_in_english_and_tagalog() {
        use super::super::import_election_event::{
            labeled_with_localized_display_suffixes, LOCALIZED_DISPLAY_NAME_SUFFIX_LABEL,
        };
        let final_test =
            localized_display_name_suffixes(PackageMember::Companion(CompanionRole::FinalTest));
        let ert =
            localized_display_name_suffixes(PackageMember::Companion(CompanionRole::Rehearsal));
        assert_eq!(
            final_test.get("en").map(String::as_str),
            Some("(Final Test)")
        );
        assert_eq!(
            final_test.get("tl").map(String::as_str),
            Some("(Huling Pagsubok)")
        );
        assert_eq!(ert.get("en").map(String::as_str), Some("(ERT)"));
        assert_eq!(ert.get("tl").map(String::as_str), Some("(ERT)"));
        // The official event keeps its alias as signed.
        for member in [PackageMember::Official, PackageMember::Standalone] {
            assert!(localized_display_name_suffixes(member).is_empty());
        }
        // Distinct from each other in every language, so the three events
        // never share a name.
        for language in ["en", "tl"] {
            assert_ne!(final_test.get(language), ert.get(language));
        }

        // A reimport stores the same labels: derived, never accumulated.
        let official_labels = serde_json::json!({"kept": "yes"});
        let once =
            labeled_with_localized_display_suffixes(Some(official_labels.clone()), &final_test);
        let again = labeled_with_localized_display_suffixes(
            Some(once.clone()),
            &localized_display_name_suffixes(PackageMember::Companion(CompanionRole::FinalTest)),
        );
        assert_eq!(once, again);
        assert_eq!(
            once,
            serde_json::json!({
                "kept": "yes",
                LOCALIZED_DISPLAY_NAME_SUFFIX_LABEL: {"en": "(Final Test)", "tl": "(Huling Pagsubok)"}
            })
        );
        assert_ne!(once, official_labels);
    }

    #[test]
    fn each_members_census_is_certified_only_by_the_digest_its_package_signs() {
        let mut with_ert = manifest(serde_json::json!([
            {
                "role": "ert",
                "external_id": "ov-2028-ert",
                "display_name_suffix": "ERT",
                "census": {"member": "ert_census-e1.csv", "sha256": "0b".repeat(32)}
            }
        ]));
        with_ert.content.files = serde_json::from_value(serde_json::json!([{
            "path": "event.zip", "size": 1, "sha256": "cd".repeat(32),
            "members": [
                {"path": "export_voters-e1.csv", "size": 1, "sha256": "0a".repeat(32)},
                {"path": "ert_census-e1.csv", "size": 1, "sha256": "0b".repeat(32)}
            ]
        }]))
        .unwrap();
        let ert = PackageMember::Companion(CompanionRole::Rehearsal);
        assert_eq!(
            declared_census_sha256(ert, &with_ert, "ert_census-e1.csv"),
            Some("0b".repeat(32))
        );
        // Never another member's digest for the ERT event.
        assert_eq!(
            declared_census_sha256(ert, &with_ert, "export_voters-e1.csv"),
            None
        );
        for member in [
            PackageMember::Official,
            PackageMember::Companion(CompanionRole::FinalTest),
        ] {
            assert_eq!(
                declared_census_sha256(member, &with_ert, "export_voters-e1.csv"),
                Some("0a".repeat(32))
            );
            assert_eq!(
                declared_census_sha256(member, &with_ert, "missing.csv"),
                None
            );
        }
        // A census name the package signs twice certifies nothing.
        let signed_twice = with_ert.content.files[0].members[0].clone();
        with_ert.content.files[0].members.push(signed_twice);
        assert_eq!(
            declared_census_sha256(PackageMember::Official, &with_ert, "export_voters-e1.csv"),
            None
        );
    }

    #[test]
    fn each_member_reads_only_its_own_census() {
        let declared = Some("ert_census-e1.csv");
        let ert = PackageMember::Companion(CompanionRole::Rehearsal);
        // The ERT event: exactly the declared member, never the official census.
        assert!(is_census_for(ert, "ert_census-e1.csv", declared));
        assert!(!is_census_for(ert, "export_voters-e1.csv", declared));
        assert!(!is_census_for(ert, "ert_census-e2.csv", declared));
        assert!(!is_census_for(ert, "ert_census-e1.csv", None));
        // The official event and its final test: the official census alone.
        for member in [
            PackageMember::Standalone,
            PackageMember::Official,
            PackageMember::Companion(CompanionRole::FinalTest),
        ] {
            assert!(is_census_for(member, "export_voters-e1.csv", declared));
            assert!(!is_census_for(member, "ert_census-e1.csv", declared));
            assert!(!is_census_for(member, "ert_census-e1.csv", None));
            assert!(!is_census_for(
                member,
                "export_election_event-e1.json",
                declared
            ));
        }
    }

    #[test]
    fn the_declared_ert_census_is_read_from_the_signed_companion() {
        let with_ert = manifest(serde_json::json!([
            {
                "role": "ert",
                "external_id": "ov-2028-ert",
                "display_name_suffix": "ERT",
                "census": {"member": "ert_census-e1.csv", "sha256": "ab".repeat(32)}
            }
        ]));
        assert_eq!(declared_ert_census(&with_ert), Some("ert_census-e1.csv"));
        let final_test = manifest(serde_json::json!([
            {"role": "final-test", "external_id": "ov-2028-tfl"}
        ]));
        assert_eq!(declared_ert_census(&final_test), None);
    }

    #[test]
    fn a_paired_package_is_never_imported_as_its_official_event_alone() {
        let paired = manifest(serde_json::json!([
            {"role": "final-test", "external_id": "ov-2028-tfl"}
        ]));
        let refused = PackageMember::Standalone.chain_key(&paired).unwrap_err();
        assert_eq!(
            refused.id.as_deref(),
            Some("package.companions-unsupported")
        );
    }

    #[test]
    fn a_companion_the_package_does_not_declare_is_refused() {
        let single = manifest(serde_json::json!([]));
        assert_eq!(
            PackageMember::Standalone.chain_key(&single).unwrap(),
            "ov-2028"
        );
        assert_eq!(
            PackageMember::Standalone
                .stored_external_id(&single)
                .unwrap(),
            None
        );
        let refused = PackageMember::Companion(CompanionRole::FinalTest)
            .chain_key(&single)
            .unwrap_err();
        assert_eq!(
            refused.id.as_deref(),
            Some("package.companion-not-declared")
        );
        assert!(PackageMember::Companion(CompanionRole::FinalTest)
            .stored_external_id(&single)
            .is_err());
        assert_eq!(
            crate::postgres::configuration_packages::companion_role(&single, "ov-2028"),
            None
        );
    }

    #[test]
    fn a_plain_upload_keeps_the_checksum_typed_with_it() {
        assert_eq!(
            typed_checksum::<()>(Some("abc".to_string()), None),
            Some("abc".to_string())
        );
        assert_eq!(typed_checksum::<()>(None, None), None);
    }

    #[test]
    fn a_verified_package_needs_no_typed_checksum() {
        assert_eq!(typed_checksum(Some("abc".to_string()), Some(&())), None);
        assert_eq!(typed_checksum(None, Some(&())), None);
    }
}
