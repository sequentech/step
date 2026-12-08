// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What a bundle becomes as files, and the zip the Admin Portal accepts.
//!
//! Pure, like the rest of the module: this returns named byte blobs and never
//! touches a filesystem. `step-cli` writes them to a directory; a browser offers
//! them as downloads. Which is the whole reason the split exists — a bundle with a
//! dangling reference leaves no half-written output behind either way, because
//! nothing is written until everything is built.
//!
//! Two groups, and the line between them matters. The **importable** members go
//! inside the zip. The **auxiliary** files go beside it: administrators, roles and
//! communication templates are tenant- or portal-scoped, and putting them in the
//! zip would mean importing an election event could silently create administrator
//! accounts.

use crate::election_config::build::{
    Bundle, CommunicationTemplate, PlainTable,
};
use crate::election_config::emit::{json_csv, member, plain_csv};
use serde_json::{json, Map, Value};

/// One file a bundle becomes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artifact {
    /// Path relative to the output directory. May contain `/`.
    pub name: String,
    pub bytes: Vec<u8>,
}

impl Artifact {
    fn text(name: impl Into<String>, text: String) -> Self {
        Artifact {
            name: name.into(),
            bytes: text.into_bytes(),
        }
    }

    /// A JSON file, pretty-printed with a trailing newline.
    ///
    /// Two-space indentation throughout, which is `serde_json`'s and differs from
    /// the one-space the Python used for the event document. Cosmetic — the
    /// importer parses it — but it does mean the first regeneration of an existing
    /// event reindents the whole file once.
    fn json(name: impl Into<String>, value: &Value) -> Self {
        let mut text = super::canonical::pretty(value)
            .unwrap_or_else(|_| "null".to_string());
        text.push('\n');
        Artifact::text(name, text)
    }

    fn csv(name: impl Into<String>, table: &PlainTable) -> Self {
        let columns: Vec<&str> =
            table.columns.iter().map(String::as_str).collect();
        Artifact::text(name, plain_csv(&columns, &table.rows))
    }
}

/// Everything a bundle is written as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    /// The members of the importable zip.
    pub importable: Vec<Artifact>,

    /// What the zip should be called.
    pub archive_name: String,

    /// Files that belong beside the zip, never inside it.
    pub auxiliary: Vec<Artifact>,
}

/// Turn a built bundle into the files it is written as.
pub fn layout(bundle: &Bundle) -> Layout {
    let suffix = &bundle.event_id;

    let mut importable = vec![Artifact::json(
        member::file_name(member::ELECTION_EVENT, suffix, "json"),
        &bundle.export,
    )];

    if !bundle.scoped_parameters.is_empty() {
        importable.push(Artifact::json(
            super::parameter_scope::MEMBER,
            &serde_json::json!(bundle.scoped_parameters),
        ));
    }

    // The census, only when there is one — same rule as `reports` below, and for a
    // sharper reason. A plan may carry the shape of an election long before anybody
    // has the membership list, and with no Voters sheet `build_voters` returns a
    // table with no columns *and* no rows, so this member came out as a single
    // newline: no header, no data. The platform's importer still reads it as a
    // census and refuses the import, which made an election with no voters yet
    // impossible to import at all.
    if !bundle.voters.is_empty() {
        importable.push(Artifact::csv(
            member::file_name(member::VOTERS, suffix, "csv"),
            &bundle.voters,
        ));
    }

    // The ERT event's own census, beside the official one and named apart from
    // it: the census rule (`package_contract::is_census_member`) never matches
    // it, so the official import never reads it, and the importer gives it to
    // the ERT event alone.
    if let Some(ert) = bundle.ert_voters.as_ref().filter(|ert| !ert.is_empty())
    {
        importable.push(Artifact::csv(
            member::file_name(
                super::companion::ERT_CENSUS_MEMBER_STEM,
                suffix,
                "csv",
            ),
            ert,
        ));
    }

    // Keep the legacy member byte-identical unless a row is scoped. New
    // members deliberately do not match an old receiver's global schedule.
    let mut schedule = |name: String, table: &super::build::JsonTable| {
        let columns: Vec<_> =
            table.columns.iter().map(String::as_str).collect();
        importable.push(Artifact::text(name, json_csv(&columns, &table.rows)));
    };
    if let Some(companions) = &bundle.companion_schedules {
        use super::schedule_scope::ScheduleTarget;
        for (target, table) in [
            (ScheduleTarget::Live, &bundle.scheduled_events),
            (ScheduleTarget::Ert, &companions.ert),
            (ScheduleTarget::Ftl, &companions.ftl),
        ] {
            schedule(target.member_name(suffix), table);
        }
    } else {
        schedule(
            member::file_name(member::SCHEDULED_EVENTS, suffix, "csv"),
            &bundle.scheduled_events,
        );
    }

    if let Some(reports) = &bundle.reports {
        importable.push(Artifact::csv(
            member::file_name(member::REPORTS, suffix, "csv"),
            reports,
        ));
    }

    // Photographs, inside the zip. `images/document_<uuid>_<file>` is what the
    // importer's own `images/` branch looks for: it pulls the identifier back out of
    // the entry name and resolves it through the same map that renamed every
    // identifier in the JSON, so the file and the two references to it stay
    // together. Uploaded as public, which is what lets `PUBLIC_BUCKET_URL` serve it.
    //
    // Not sorted or deduplicated here: `plan_images` walks the plan in ballot order
    // and derives each identifier from the candidate's `external_id`, which
    // `check_unique_ids` has already refused duplicates of.
    for image in &bundle.images {
        importable.push(Artifact {
            name: image.entry_name(),
            bytes: image.bytes.clone(),
        });
    }

    // The private counterpart, under `export_S3_files/`. Same mechanism, different
    // folder, and the folder is the whole difference: the importer uploads one with
    // `is_public = true` and the other against the election event with
    // `is_public = false`.
    for material in &bundle.materials {
        importable.push(Artifact {
            name: material.entry_name(),
            bytes: material.bytes.clone(),
        });
    }

    Layout {
        importable,
        archive_name: format!("{}.zip", bundle.slug),
        auxiliary: auxiliary(bundle),
    }
}

/// Files the source describes that are not part of the event import.
fn auxiliary(bundle: &Bundle) -> Vec<Artifact> {
    let mut written = Vec::new();
    #[cfg(feature = "election_config_archive")]
    written.extend(bundle.workbook_tenant_artifacts.iter().cloned());

    if let Some(admin_users) = &bundle.admin_users {
        written.push(Artifact::csv("admin_users.csv", admin_users));
    }

    if let Some(role_permissions) = &bundle.role_permissions {
        // Named after the tenant because nothing rewrites this file's name on the
        // way in — which is the one place the tenant id actually matters.
        written.push(Artifact::csv(
            format!("export_permissions-{}.csv", bundle.tenant_id),
            role_permissions,
        ));
    }

    if !bundle.templates.is_empty() {
        let mut manifest = Vec::new();
        for template in &bundle.templates {
            let file_name = template.file_name();
            written.push(Artifact::text(
                format!("templates/{file_name}"),
                template.document.clone(),
            ));
            manifest.push(template_entry(template, &file_name));
        }
        written.push(Artifact::json(
            "templates/templates.json",
            &Value::Array(manifest),
        ));
        written.push(Artifact::text(
            format!("export_templates-{}.csv", bundle.tenant_id),
            templates_csv(&bundle.templates),
        ));
    }

    if !bundle.admin_realm_patch.is_empty() {
        written.push(Artifact::json(
            "keycloak_admin_realm_patch.json",
            &Value::Object(bundle.admin_realm_patch.clone()),
        ));
    }

    if !bundle.realm_patch.patch.is_empty() {
        written.push(Artifact::json(
            "keycloak_event_realm_patch.json",
            &realm_patch_document(bundle),
        ));
    }

    // The delivery project plan, loose at the delivery root: not in the
    // event zip (the importer must never see it) and not in the Admin Portal
    // zip (nothing there loads it). Written whenever the source stated one,
    // an empty list included, so the signed manifest authenticates "no
    // tasks" as distinctly as it authenticates a list; never written when it
    // did not. The manifest digests every root member, so this is signed
    // with no change to the manifest format.
    if let Some(tasks) = &bundle.project_tasks {
        written.push(Artifact {
            name: super::project_tasks::MEMBER.to_string(),
            bytes: super::project_tasks::member_bytes(tasks),
        });
    }

    written
}

/// The templates sheet, written back out.
///
/// **The same columns [`build_templates`](super::build_tables) reads**, in the same
/// order, so a file written here can be handed straight back to the janitor or to
/// the Admin Portal's own importer — which is the whole claim being made by putting
/// it in [`ADMIN_PORTAL_MEMBER`]. Nothing here invents a format: the column names
/// are the ones the reader looks up by, and a round trip is asserted rather than
/// assumed.
///
/// The `.hbs` files and `templates.json` beside it are **not** replaced. That pair
/// is what the Portal loads today; this is the sheet the wizard authors, and the
/// two are different views of one thing rather than a migration from one to the
/// other. Dropping the pair would be a guess about a loader in another repository.
fn templates_csv(templates: &[CommunicationTemplate]) -> String {
    let columns = [
        "alias",
        "name",
        "type",
        "communication_method",
        "template.document",
        "template.selected_methods",
    ];
    let rows: Vec<Vec<String>> = templates
        .iter()
        .map(|template| {
            vec![
                template.alias.clone(),
                template.name.clone(),
                template.template_type.clone().unwrap_or_default(),
                template.communication_method.clone().unwrap_or_default(),
                template.document.clone(),
                template
                    .selected_methods
                    .as_ref()
                    .map(|value| match value {
                        // A string column: the reader takes whatever is in the
                        // cell, and a JSON string quoted again would arrive with
                        // its quotes.
                        Value::String(text) => text.clone(),
                        other => other.to_string(),
                    })
                    .unwrap_or_default(),
            ]
        })
        .collect();
    plain_csv(&columns, &rows)
}

/// The platform's tenant record: what the tenant shows and offers (labels,
/// annotations, voting channels, settings). Named so the generic tenant CSV
/// import never mistakes it for its own file.
pub const TENANT_CONFIGURATION_PREFIX: &str = "tenant_platform-";

/// Tenant settings: a Keycloak admin-realm representation of which the
/// tenant-configuration importer applies the display name and localization
/// only. Named after the tenant like the permissions file.
pub const TENANT_SETTINGS_PREFIX: &str = "keycloak_admin-";

/// Native trustees' public material: names with signing and share-encryption
/// public keys. Never private keys.
pub const TRUSTEES_MEMBER: &str = "trustees_public.json";

/// Whether an auxiliary member is something the **Admin Portal imports**.
///
/// The split [`delivery`] nests on, and it is a split by *who acts on the file*
/// rather than by what is in it. Administrators, roles and templates are loaded
/// into the Portal through its own settings import. The two Keycloak realm patches
/// are applied to a realm by hand, by somebody with realm access, and are not an
/// import of anything — so they stay loose in the delivery where they are visible.
///
/// Written as one predicate rather than as a flag on [`Artifact`] because the names
/// are minted a few lines above and the two must not drift; `every_admin_portal_file_is_claimed`
/// asserts they have not.
fn admin_portal_member(name: &str) -> bool {
    name == "admin_users.csv"
        || name == TRUSTEES_MEMBER
        || name == super::portable_messaging::MEMBER
        || name.starts_with(TENANT_SETTINGS_PREFIX)
        || name.starts_with(TENANT_CONFIGURATION_PREFIX)
        || name.starts_with("export_permissions-")
        || name.starts_with("export_templates-")
        || name.starts_with("templates/")
}

fn template_entry(template: &CommunicationTemplate, file_name: &str) -> Value {
    json!({
        "name": template.name,
        "alias": template.alias,
        "file": file_name,
        "type": template.template_type,
        "communication_method": template.communication_method,
        "selected_methods": template.selected_methods,
    })
}

/// The realm patch as a file someone can read and apply.
///
/// Written even when it was already applied to a base export's realm: it is the
/// readable statement of what the source asked of the realm, and it is what you
/// apply by hand when there was no realm here to apply it to. The comment says
/// which of those happened, because the two need opposite things done next.
fn realm_patch_document(bundle: &Bundle) -> Value {
    let applied = bundle
        .export
        .get("keycloak_event_realm")
        .is_some_and(|realm| !realm.is_null());

    let comment = if applied {
        match bundle.auth_preset {
            Some(preset) => format!(
                "Realm changes this source asks for. Already applied to the realm \
                 in the event zip, via the '{preset}' preset."
            ),
            None => "Realm changes this source asks for. Already applied to the \
                     realm in the event zip."
                .to_string(),
        }
    } else {
        "Realm changes this source asks for. NOT applied: no base export was \
         given, so the event zip carries no realm and the platform will load its \
         own default. Apply this to that realm."
            .to_string()
    };

    let mut document = Map::new();
    document.insert("_comment".to_string(), json!(comment));
    document.insert("auth_preset".to_string(), json!(bundle.auth_preset));
    document.insert(
        "patch".to_string(),
        Value::Object(bundle.realm_patch.patch.clone()),
    );

    // The two directives are separate fields on RealmPatch rather than keys inside
    // the patch, so there is nothing to strip out here — but they are worth stating
    // for whoever has to apply the patch by hand, since neither is a plain merge.
    if let Some((authenticator, config_alias)) =
        &bundle.realm_patch.bind_authenticator_config
    {
        document.insert(
            "bind_authenticator_config".to_string(),
            json!({
                "_comment": "Not a merge: point every execution of this \
                             authenticator at this config alias.",
                "authenticator": authenticator,
                "config_alias": config_alias,
            }),
        );
    }
    if let Some(user_profile) = &bundle.realm_patch.user_profile {
        document.insert(
            "user_profile".to_string(),
            json!({
                "_comment": "Not a merge: the user profile is a stringified JSON \
                             blob inside the \
                             org.keycloak.userprofile.UserProfileProvider \
                             component. Parse it, apply these changes to the \
                             matching entries of its `attributes` list, and write \
                             it back as a string.",
                "attributes": user_profile,
            }),
        );
    }

    Value::Object(document)
}

/// Zip the members at the archive root, reproducibly and deflated.
#[cfg(feature = "election_config_archive")]
pub fn zip(
    members: &[Artifact],
) -> Result<Vec<u8>, crate::election_config::Problem> {
    zip_with(members, zip::CompressionMethod::Deflated)
}

/// Zip the members without compressing them.
///
/// For a zip that is itself a member of a delivery: its bytes are hashed in
/// the manifest, and deflate gives different bytes on different builds (the
/// native one and the browser's), while stored members are the same
/// everywhere. The delivery around it is deflated, so little is lost.
#[cfg(feature = "election_config_archive")]
pub fn zip_stored(
    members: &[Artifact],
) -> Result<Vec<u8>, crate::election_config::Problem> {
    zip_with(members, zip::CompressionMethod::Stored)
}

/// Zip the members at the archive root, reproducibly.
///
/// A fixed timestamp and a fixed mode on every entry: without them the archive's
/// bytes change on every run, and "regenerating produced no diff" stops being
/// something anyone can check.
#[cfg(feature = "election_config_archive")]
fn zip_with(
    members: &[Artifact],
    method: zip::CompressionMethod,
) -> Result<Vec<u8>, crate::election_config::Problem> {
    use crate::election_config::problem::Code;
    use std::io::{Cursor, Write};
    use zip::write::SimpleFileOptions;

    /// 2026-01-01T00:00:00, matching what the Python wrote.
    fn fixed_time() -> zip::DateTime {
        zip::DateTime::from_date_and_time(2026, 1, 1, 0, 0, 0)
            .unwrap_or_default()
    }

    let failed = |error: zip::result::ZipError| {
        crate::election_config::Problem::error(
            Code::InvalidValue,
            "archive",
            format!("could not be written: {error}"),
        )
    };

    let mut buffer = Vec::new();
    {
        let mut writer = zip::ZipWriter::new(Cursor::new(&mut buffer));
        let options = SimpleFileOptions::default()
            .compression_method(method)
            .last_modified_time(fixed_time())
            // 0o644, the mode a normal export has.
            .unix_permissions(0o644);

        for artifact in members {
            writer
                .start_file(artifact.name.clone(), options)
                .map_err(failed)?;
            writer.write_all(&artifact.bytes).map_err(|error| {
                crate::election_config::Problem::error(
                    Code::InvalidValue,
                    format!("archive.{}", artifact.name),
                    format!("could not be written: {error}"),
                )
            })?;
        }
        writer.finish().map_err(failed)?;
    }
    Ok(buffer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::election_config::build::{build, BuildOptions};
    use crate::election_config::paths::Cell;
    use crate::election_config::render::TemplateSet;
    use crate::election_config::sheet::{Sheet, Workbook};
    use crate::election_config::sources::Sources;

    fn text(value: &str) -> Cell {
        Cell::text(value)
    }

    /// The smallest document that builds, plus whatever a test needs.
    fn bundle(extra: Vec<(&str, Vec<Vec<Cell>>)>) -> Bundle {
        let mut sheets = vec![
            (
                "ElectionEvent",
                vec![
                    vec![
                        text("external_id"),
                        text("presentation.i18n.en.name"),
                    ],
                    vec![text("union-2027"), text("Union Election 2027")],
                ],
            ),
            (
                "Elections",
                vec![vec![text("external_id")], vec![text("statewide")]],
            ),
            (
                "Contests",
                vec![
                    vec![text("external_id"), text("election.external_id")],
                    vec![text("president"), text("statewide")],
                ],
            ),
            (
                "Areas",
                vec![
                    vec![text("external_id"), text("name")],
                    vec![text("area-north"), text("North")],
                ],
            ),
            (
                "AreaContests",
                vec![
                    vec![text("area.external_id"), text("contest.external_id")],
                    vec![text("area-north"), text("president")],
                ],
            ),
        ];
        sheets.extend(extra);

        let workbook = Workbook::new(
            sheets
                .into_iter()
                .map(|(name, grid)| Sheet::from_grid(name, &grid).unwrap())
                .collect(),
        )
        .unwrap();

        let templates = TemplateSet::builtin().unwrap();
        build(
            &workbook,
            &templates,
            &BuildOptions::default(),
            &Sources::default(),
        )
        .expect("a clean build")
    }

    fn names(artifacts: &[Artifact]) -> Vec<&str> {
        artifacts.iter().map(|a| a.name.as_str()).collect()
    }

    /// One voter, so the census member is written.
    fn with_a_voter() -> Vec<(&'static str, Vec<Vec<Cell>>)> {
        vec![(
            "Voters",
            vec![
                vec![text("username"), text("area.external_id")],
                vec![text("m-1001"), text("area-north")],
            ],
        )]
    }

    #[test]
    fn the_zip_holds_the_members_the_importer_dispatches_on() {
        // Anything named otherwise is silently ignored rather than rejected.
        let bundle = bundle(with_a_voter());
        let layout = layout(&bundle);
        assert_eq!(
            names(&layout.importable),
            [
                format!("export_election_event-{}.json", bundle.event_id),
                format!("export_voters-{}.csv", bundle.event_id),
                format!("export_scheduled_events-{}.csv", bundle.event_id),
            ]
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
        );
        assert_eq!(layout.archive_name, "union-2027.zip");
    }

    #[test]
    fn the_census_member_appears_only_when_there_are_voters() {
        // An empty census is not a census, and the importer refuses the whole zip
        // over it — so a plan whose membership list has not arrived yet has to be
        // importable without one.
        let census = |bundle: &Bundle| -> bool {
            names(&layout(bundle).importable)
                .iter()
                .any(|name| name.starts_with("export_voters"))
        };
        assert!(!census(&bundle(vec![])));
        assert!(census(&bundle(with_a_voter())));
    }

    #[test]
    fn an_empty_census_member_is_the_blank_line_that_motivated_omitting_it() {
        // What the member used to hold with no Voters sheet: not a header row, one
        // newline. Pinned so the reason is a fact rather than a recollection.
        let bundle = bundle(vec![]);
        assert!(bundle.voters.columns.is_empty());
        assert!(bundle.voters.rows.is_empty());
        assert_eq!(
            String::from_utf8(
                Artifact::csv("x.csv", &bundle.voters).bytes.clone()
            )
            .unwrap(),
            "\n"
        );
    }

    #[test]
    fn the_reports_member_appears_only_when_there_are_reports() {
        // An empty reports CSV is not a valid one.
        assert!(!names(&layout(&bundle(vec![])).importable)
            .iter()
            .any(|name| name.starts_with("export_reports")));

        let with_reports = bundle(vec![(
            "Reports",
            vec![vec![text("report_type")], vec![text("tally")]],
        )]);
        assert!(names(&layout(&with_reports).importable)
            .iter()
            .any(|name| name.starts_with("export_reports")));
    }

    #[test]
    fn the_scheduled_events_member_is_written_even_when_empty() {
        // The voting window lives in it, so whether the file exists must not
        // depend on whether the source had a sheet.
        let layout = layout(&bundle(vec![]));
        let schedule = layout
            .importable
            .iter()
            .find(|artifact| {
                artifact.name.starts_with("export_scheduled_events")
            })
            .expect("the schedule member");
        let text = String::from_utf8(schedule.bytes.clone()).unwrap();
        assert_eq!(text, "id,tenant_id,election_event_id,created_at,stopped_at,archived_at,labels,annotations,event_processor,cron_config,event_payload,task_id\n");
    }

    #[test]
    fn administrators_are_written_beside_the_zip_and_never_inside_it() {
        // Importing an election event must not be able to create administrator
        // accounts.
        let bundle = bundle(vec![(
            "Admin Users",
            vec![
                vec![text("username"), text("permission_labels")],
                vec![text("admin1"), text("statewide-officers")],
            ],
        )]);
        let layout = layout(&bundle);
        assert!(names(&layout.auxiliary).contains(&"admin_users.csv"));
        assert!(!names(&layout.importable).contains(&"admin_users.csv"));
    }

    #[test]
    fn the_permissions_file_is_named_after_the_tenant() {
        // Nothing rewrites this file's name on the way in, which is the one place
        // the tenant id actually matters.
        let bundle = bundle(vec![(
            "Permissions",
            vec![
                vec![text("permission"), text("admin")],
                vec![text("election:read"), text("x")],
            ],
        )]);
        let layout = layout(&bundle);
        assert!(names(&layout.auxiliary).contains(
            &format!("export_permissions-{}.csv", bundle.tenant_id).as_str()
        ));
    }

    #[test]
    fn each_template_becomes_a_file_and_a_manifest_entry() {
        let bundle = bundle(vec![(
            "Templates",
            vec![
                vec![
                    text("name"),
                    text("alias"),
                    text("type"),
                    text("template.document"),
                ],
                vec![
                    text("Voter Credentials"),
                    text("voter_credentials"),
                    text("VOTER_CREDENTIALS"),
                    text("Hello {{name}}"),
                ],
            ],
        )]);
        let layout = layout(&bundle);

        let document = layout
            .auxiliary
            .iter()
            .find(|a| a.name == "templates/voter_credentials.hbs")
            .expect("the template file");
        assert_eq!(document.bytes, b"Hello {{name}}");

        let manifest = layout
            .auxiliary
            .iter()
            .find(|a| a.name == "templates/templates.json")
            .expect("the manifest");
        let parsed: Value =
            serde_json::from_slice(&manifest.bytes).expect("valid JSON");
        assert_eq!(parsed[0]["alias"], json!("voter_credentials"));
        assert_eq!(parsed[0]["file"], json!("voter_credentials.hbs"));
        assert_eq!(parsed[0]["type"], json!("VOTER_CREDENTIALS"));
    }

    #[test]
    fn the_realm_patch_says_it_was_not_applied_when_there_was_no_realm() {
        // Whoever reads it has to know whether to apply it by hand.
        let bundle = bundle(vec![]);
        let layout = layout(&bundle);
        let patch = layout
            .auxiliary
            .iter()
            .find(|a| a.name == "keycloak_event_realm_patch.json")
            .expect("the realm patch");
        let parsed: Value = serde_json::from_slice(&patch.bytes).unwrap();
        assert!(parsed["_comment"].as_str().unwrap().contains("NOT applied"));
        assert_eq!(
            parsed["patch"]["displayName"],
            json!("Union Election 2027")
        );
    }

    #[test]
    fn the_realm_patch_states_the_directives_that_are_not_merges() {
        // A reader applying it by hand cannot deduce either from the patch itself.
        let bundle = bundle(vec![(
            "Parameters",
            vec![
                vec![text("type"), text("key"), text("value")],
                vec![
                    text("settings"),
                    text("auth_type"),
                    text("voter_link_plus_dob"),
                ],
            ],
        )]);
        let layout = layout(&bundle);
        let patch = layout
            .auxiliary
            .iter()
            .find(|a| a.name == "keycloak_event_realm_patch.json")
            .expect("the realm patch");
        let parsed: Value = serde_json::from_slice(&patch.bytes).unwrap();

        assert_eq!(parsed["auth_preset"], json!("voter_link_plus_dob"));
        assert_eq!(
            parsed["bind_authenticator_config"]["authenticator"],
            json!("message-otp-authenticator")
        );
        assert!(parsed["user_profile"]["attributes"]["dateOfBirth"].is_object());
        // And nothing internal leaked into the mergeable part.
        for key in parsed["patch"].as_object().unwrap().keys() {
            assert!(!key.starts_with('_'), "{key} leaked into the patch");
        }
    }

    #[test]
    fn a_bundle_with_nothing_extra_writes_no_auxiliary_files_but_the_realm_patch(
    ) {
        let layout = layout(&bundle(vec![]));
        assert_eq!(
            names(&layout.auxiliary),
            ["keycloak_event_realm_patch.json"]
        );
    }

    #[test]
    fn every_json_artifact_parses_and_ends_in_a_newline() {
        // A file without one is a nuisance in every diff it appears in.
        let bundle = bundle(vec![(
            "Templates",
            vec![
                vec![text("alias"), text("template.document")],
                vec![text("otp"), text("hello")],
            ],
        )]);
        let layout = layout(&bundle);
        for artifact in layout.importable.iter().chain(layout.auxiliary.iter())
        {
            if artifact.name.ends_with(".json") {
                serde_json::from_slice::<Value>(&artifact.bytes)
                    .unwrap_or_else(|error| {
                        panic!("{}: {error}", artifact.name)
                    });
                assert_eq!(
                    artifact.bytes.last(),
                    Some(&b'\n'),
                    "{}",
                    artifact.name
                );
            }
        }
    }

    #[cfg(feature = "election_config_archive")]
    #[test]
    fn the_archive_holds_exactly_the_importable_members_at_its_root() {
        use std::io::Cursor;

        let bundle = bundle(vec![(
            "Admin Users",
            vec![vec![text("username")], vec![text("admin1")]],
        )]);
        let layout = layout(&bundle);
        let bytes = zip(&layout.importable).expect("a zip");

        let mut archive =
            ::zip::ZipArchive::new(Cursor::new(bytes)).expect("readable");
        let mut inside: Vec<String> = (0..archive.len())
            .map(|index| {
                archive.by_index(index).unwrap().name().unwrap().to_string()
            })
            .collect();
        inside.sort();
        let mut expected: Vec<String> =
            layout.importable.iter().map(|a| a.name.clone()).collect();
        expected.sort();
        assert_eq!(inside, expected);

        // No directories, and the administrators are not in there.
        assert!(inside.iter().all(|name| !name.contains('/')));
    }

    #[cfg(feature = "election_config_archive")]
    #[test]
    fn zipping_the_same_bundle_twice_gives_the_same_bytes() {
        // The point of the fixed timestamp and mode: without them "regenerating
        // produced no diff" is not something anyone can check.
        let layout = layout(&bundle(vec![]));
        assert_eq!(
            zip(&layout.importable).unwrap(),
            zip(&layout.importable).unwrap()
        );
    }

    #[cfg(feature = "election_config_archive")]
    #[test]
    fn a_zip_nested_in_a_delivery_holds_its_members_uncompressed() {
        // Deflate differs between the native build and the browser's, and
        // the manifest hashes this zip: stored members are the same bytes
        // on both.
        let layout = layout(&bundle(vec![]));
        let nested = zip_stored(&layout.importable).unwrap();
        let mut archive =
            ::zip::ZipArchive::new(std::io::Cursor::new(nested.clone()))
                .unwrap();
        for index in 0..archive.len() {
            let member = archive.by_index(index).unwrap();
            assert_eq!(member.compression(), ::zip::CompressionMethod::Stored);
            assert_eq!(member.compressed_size(), member.size());
        }
        for expected in &layout.importable {
            assert!(nested
                .windows(expected.bytes.len())
                .any(|window| window == expected.bytes.as_slice()));
        }

        let delivered = delivery(&layout).unwrap();
        let mut outer =
            ::zip::ZipArchive::new(std::io::Cursor::new(delivered.bytes))
                .unwrap();
        let mut inside = Vec::new();
        std::io::Read::read_to_end(
            &mut outer.by_name(IMPORTABLE_MEMBER).unwrap(),
            &mut inside,
        )
        .unwrap();
        assert_eq!(inside, nested);
    }

    #[cfg(feature = "election_config_archive")]
    #[test]
    fn a_member_survives_the_round_trip_byte_for_byte() {
        use std::io::Read;

        let layout = layout(&bundle(vec![]));
        let bytes = zip(&layout.importable).unwrap();
        let mut archive =
            ::zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();

        for expected in &layout.importable {
            let mut member = archive.by_name(&expected.name).unwrap();
            let mut got = Vec::new();
            member.read_to_end(&mut got).unwrap();
            assert_eq!(got, expected.bytes, "{}", expected.name);
        }
    }

    /// A bundle carrying everything the Admin Portal takes.
    fn portal_bundle() -> Bundle {
        bundle(vec![
            (
                "AdminUsers",
                vec![
                    vec![
                        text("username"),
                        text("email"),
                        text("configured_password"),
                    ],
                    vec![
                        text("returning-officer"),
                        text("dana@example.org"),
                        text("hunter2"),
                    ],
                ],
            ),
            (
                "Permissions",
                vec![
                    vec![text("permission"), text("observer")],
                    vec![text("election-event-read"), text("TRUE")],
                ],
            ),
            (
                "Templates",
                vec![
                    vec![
                        text("alias"),
                        text("name"),
                        text("type"),
                        text("communication_method"),
                        text("template.document"),
                    ],
                    vec![
                        text("vote-receipt"),
                        text("Vote Receipt"),
                        text("VOTE_RECEIPT"),
                        text("EMAIL"),
                        text("<p>Thank you, {{name}}.</p>"),
                    ],
                ],
            ),
        ])
    }

    #[test]
    fn every_admin_portal_file_is_claimed_and_no_realm_patch_is() {
        // **The guard on the split.** `admin_portal_member` matches by name, and
        // the names are minted thirty lines above it — so the one way this goes
        // wrong is a file renamed on one side only, which would silently move it
        // out of the nested zip and back into the loose pile. Asserted as a
        // partition of a bundle that carries all four rather than as a list of
        // strings retyped here.
        let source = portal_bundle();
        let tenant = source.tenant_id.clone();
        let layout = layout(&source);
        let (portal, loose): (Vec<&str>, Vec<&str>) = names(&layout.auxiliary)
            .into_iter()
            .partition(|name| admin_portal_member(name));

        let mut portal = portal;
        portal.sort_unstable();
        assert_eq!(
            portal,
            [
                "admin_users.csv",
                // Named after the tenant, which is derived rather than typed —
                // hence read off the bundle here instead of pinned.
                format!("export_permissions-{tenant}.csv").as_str(),
                format!("export_templates-{tenant}.csv").as_str(),
                "templates/templates.json",
                "templates/vote-receipt.hbs",
            ]
        );
        // Applied by hand against a realm, not imported into anything.
        assert_eq!(loose, ["keycloak_event_realm_patch.json"]);
    }

    /// A `ProjectTasks` tab becomes `projects_tasks.json`, loose at the
    /// delivery root: not imported, not an Admin Portal setting. A
    /// header-only tab is still the member (an explicit empty list); no tab
    /// is no member.
    #[test]
    fn a_project_tasks_tab_is_a_loose_member_and_no_tab_is_none() {
        use crate::election_config::project_tasks::{member_bytes, MEMBER};
        let header: Vec<Cell> = ["id", "kind", "title", "start", "end"]
            .into_iter()
            .map(text)
            .collect();
        let without = layout(&bundle(vec![]));
        assert!(!names(&without.auxiliary).contains(&MEMBER));

        let empty =
            layout(&bundle(vec![("ProjectTasks", vec![header.clone()])]));
        let member = empty.auxiliary.iter().find(|a| a.name == MEMBER).unwrap();
        assert_eq!(member.bytes, member_bytes(&[]));
        assert!(!admin_portal_member(MEMBER));
        assert!(!names(&empty.importable).contains(&MEMBER));

        let filled = layout(&bundle(vec![(
            "ProjectTasks",
            vec![
                header,
                vec![
                    text("go-live"),
                    text("milestone"),
                    text("Go live"),
                    text("2027-03-01T00:00:00Z"),
                    Cell::Blank,
                ],
            ],
        )]));
        let member =
            filled.auxiliary.iter().find(|a| a.name == MEMBER).unwrap();
        let document =
            crate::election_config::project_tasks::parse_member(&member.bytes)
                .unwrap();
        assert_eq!(document.tasks.len(), 1);
        assert_eq!(document.tasks[0].id, "go-live");
    }

    #[test]
    fn every_member_a_delivery_writes_has_a_known_disposition() {
        // **The guard on the shared consumer table.** A member this module
        // writes and `package_contract` does not know would be shown to the
        // operator as unknown and never applied. Built from a real bundle,
        // with a tenant package, through `delivery` and the manifest reader.
        use crate::election_config::package_contract::{
            coverage, CensusRequirement, Disposition, Requirements, Section,
        };
        use crate::election_config::tenant_package;
        let mut source = portal_bundle();
        source.export["messaging_config"] = serde_json::json!({
            "version":1, "channels":[{"channel":"SMS","account_id":"package:sms"}]
        });
        let mut layout = layout(&source);
        // The bundle already writes administrators and roles from its sheets;
        // the package adds the three sections no sheet carries.
        let package = tenant_package::read(&serde_json::json!({
            "format": "sequent.tenant-package/1",
            "tenantConfiguration": {"votingChannels": {"online": true}},
            "tenantSettings": {"displayName": "Example"},
             "messagingAccounts": {"format":"sequent.tenant-messaging-accounts/1","accounts":[{"reference":"sms","name":"Example SMS","sender":{"provider":"AWS_SNS"}}]},
            "trustees": [{"name": "t", "signingPublicKey": "AAAA", "shareEncryptionPublicKey": "AAAA"}]
        }))
        .unwrap();
        tenant_package::add_to_layout(&mut layout, &package, &source.tenant_id)
            .unwrap();
        let delivered = delivery(&layout).unwrap();
        let members = crate::election_config::manifest::read_zip(
            &delivered.bytes,
            "delivery",
        )
        .unwrap();
        let entries =
            crate::election_config::manifest::file_entries(&members).unwrap();
        let covered = coverage(
            &entries,
            &Requirements {
                sections: Section::APPLY_ORDER.to_vec(),
                census: CensusRequirement::Optional,
            },
        );
        let unknown: Vec<_> = covered
            .members
            .iter()
            .filter(|m| m.disposition == Disposition::Unknown)
            .collect();
        assert!(unknown.is_empty(), "unclassified members: {unknown:?}");
        assert!(covered.missing().is_empty(), "{:?}", covered.missing());
    }

    #[test]
    fn the_templates_csv_is_the_sheet_it_was_read_from() {
        // **The claim the CSV makes**, and the only way to check it: read the file
        // back through the reader that produced the templates in the first place.
        // A column renamed on either side stops round-tripping here rather than in
        // somebody's Admin Portal.
        let built = portal_bundle();
        let layout = layout(&built);
        let wanted = format!("export_templates-{}.csv", built.tenant_id);
        let csv = layout
            .auxiliary
            .iter()
            .find(|a| a.name == wanted)
            .expect("the templates CSV");
        let text_out = String::from_utf8(csv.bytes.clone()).unwrap();

        // Header first, so a reordering is a failure here and not a mystery later.
        assert!(
            text_out.starts_with(
                "alias,name,type,communication_method,template.document,template.selected_methods\n"
            ),
            "{text_out}"
        );

        // And back in, through the reader, over a sheet whose **headers are the
        // ones this file just wrote**. That is the half worth testing: the values
        // are carried by `plain_csv`, which quotes a field holding a comma or a
        // newline and is tested where it lives, while the column *names* are the
        // keys `build_templates` looks up and the one thing that can silently
        // drift between the two sides.
        let source = &built.templates[0];
        let header = text_out.lines().next().unwrap().to_string();
        let columns: Vec<Cell> = header.split(',').map(text).collect();
        let grid = vec![
            columns,
            vec![
                text(&source.alias),
                text(&source.name),
                text(source.template_type.as_deref().unwrap_or_default()),
                text(
                    source.communication_method.as_deref().unwrap_or_default(),
                ),
                text(&source.document),
                text(""),
            ],
        ];

        let again = bundle(vec![("Templates", grid)]);
        assert_eq!(again.templates.len(), 1);
        assert_eq!(again.templates[0].alias, source.alias);
        assert_eq!(again.templates[0].name, source.name);
        assert_eq!(again.templates[0].document, source.document);
        assert_eq!(again.templates[0].template_type, source.template_type);
        assert_eq!(
            again.templates[0].communication_method,
            source.communication_method
        );
    }

    /// What is actually inside a delivery zip, by name and by nesting depth.
    #[cfg(feature = "election_config_archive")]
    fn delivered(bundle: &Bundle) -> (Vec<String>, Vec<String>, Vec<String>) {
        use std::io::Read;

        let read = |bytes: &[u8]| -> Vec<String> {
            let mut archive =
                ::zip::ZipArchive::new(std::io::Cursor::new(bytes.to_vec()))
                    .unwrap();
            let mut found: Vec<String> = (0..archive.len())
                .map(|at| {
                    archive.by_index(at).unwrap().name().unwrap().to_string()
                })
                .collect();
            found.sort();
            found
        };
        let inner = |bytes: &[u8], name: &str| -> Vec<u8> {
            let mut archive =
                ::zip::ZipArchive::new(std::io::Cursor::new(bytes.to_vec()))
                    .unwrap();
            let mut got = Vec::new();
            archive
                .by_name(name)
                .unwrap()
                .read_to_end(&mut got)
                .unwrap();
            got
        };

        let outer = delivery(&layout(bundle)).unwrap().bytes;
        let top = read(&outer);
        let event = read(&inner(&outer, IMPORTABLE_MEMBER));
        let portal = if top.iter().any(|name| name == ADMIN_PORTAL_MEMBER) {
            read(&inner(&outer, ADMIN_PORTAL_MEMBER))
        } else {
            Vec::new()
        };
        (top, event, portal)
    }

    #[test]
    #[cfg(feature = "election_config_archive")]
    fn the_delivery_nests_the_portal_settings_and_keeps_them_out_of_the_import()
    {
        /// **The invariant this module is arranged around, at the depth that
        /// matters now.** It was asserted of the flat layout — administrators
        /// beside the zip, never inside it — and nesting them adds a second place
        /// to get it wrong: a file in the wrong nested zip is one an election-event
        /// import would create administrator accounts from.
        let (top, event, portal) = delivered(&portal_bundle());

        assert!(top.contains(&ADMIN_PORTAL_MEMBER.to_string()), "{top:?}");
        assert!(
            portal.contains(&"admin_users.csv".to_string()),
            "{portal:?}"
        );
        // Not in the election-event import, at any depth.
        assert!(
            !event.iter().any(|name| name.contains("admin_users")),
            "{event:?}"
        );
        assert!(
            !top.iter().any(|name| name == "admin_users.csv"),
            "it is inside the settings zip, not loose beside it: {top:?}"
        );
        // Applied by hand rather than imported, so still where it can be seen.
        assert!(
            top.contains(&"keycloak_event_realm_patch.json".to_string()),
            "{top:?}"
        );
    }

    #[test]
    #[cfg(feature = "election_config_archive")]
    fn a_delivery_with_no_portal_settings_carries_no_settings_zip() {
        // An empty zip is a question — "was something meant to be in here?" — and
        // a missing one is not.
        let (top, _, portal) = delivered(&bundle(vec![]));

        assert!(!top.contains(&ADMIN_PORTAL_MEMBER.to_string()), "{top:?}");
        assert!(portal.is_empty());
        assert!(top.contains(&IMPORTABLE_MEMBER.to_string()), "{top:?}");
    }

    #[test]
    fn an_event_with_no_portal_settings_gains_no_templates_csv() {
        // The empty case, because an empty file is a question somebody has to
        // answer — "is this meant to be blank?" — and a missing one is not.
        let layout = layout(&bundle(vec![]));
        assert!(names(&layout.auxiliary)
            .iter()
            .all(|name| !name.starts_with("export_templates-")));
    }
}

/// The name of the importable zip *inside* the delivery zip.
///
/// `election_architect`'s own name for it, kept so a client who has been handed one of
/// these before finds what they expect, and so the two tools' output is one format
/// rather than two.
pub const IMPORTABLE_MEMBER: &str = "official_election_setup.zip";

/// The other nested zip: everything the **Admin Portal** imports.
///
/// Named for the importer that takes it, like [`IMPORTABLE_MEMBER`] is, because
/// that is the only question somebody opening a delivery is asking. Written only
/// when the source describes administrators, roles or templates — an event with
/// none of those has no Portal settings and gains no empty zip.
///
/// **Not importable as an election event, and that is the point.** The Admin
/// Portal's election-event importer takes [`IMPORTABLE_MEMBER`]; this one goes to
/// the settings import instead. Keeping them as two named zips is what stops
/// `admin_users.csv` — which carries clear-text passwords when the source does —
/// from ever being one file away from an election-event import.
pub const ADMIN_PORTAL_MEMBER: &str = "admin_portal_settings.zip";

/// The reopenable plan inside a delivery, named once so `delivery` and
/// `plan_in_delivery` cannot disagree about it.
pub const PLAN_MEMBER: &str = "blueprint.json";

/// The reopenable spreadsheet inside a delivery.
///
/// **Auxiliary, never importable.** It sits at the delivery root beside
/// [`PLAN_MEMBER`], where nothing can mistake it for the nested
/// [`IMPORTABLE_MEMBER`] — the platform's importer has never been handed a
/// spreadsheet and must not start now. It is there for the person: the same
/// configuration as `blueprint.json`, in the format they actually work in, so a
/// change to a built election is a spreadsheet edit rather than a wizard session.
pub const WORKBOOK_MEMBER: &str = "election_workbook.xlsx";

/// Everything the wizard hands over: one zip that is **not** importable, holding one
/// that is.
///
/// The shape is `election_architect`'s. A delivery contains material a person needs and
/// the Admin Portal must never see — the reopenable plan, the points of contact, the
/// trustee list and threshold, the ceremony dates — beside a nested zip that is exactly
/// what the importer takes. Handing the importable zip over on its own loses all of
/// that; handing the loose files over as separate downloads, which is what this did
/// before, leaves somebody to work out which single file goes to the importer, and one
/// of the others can carry administrator passwords.
///
/// Nesting is what makes that unambiguous: the only thing that can be imported is the
/// only thing that looks like an import, and the outer zip is refused by the Admin
/// Portal rather than half-accepted.
#[cfg(feature = "election_config_archive")]
pub fn delivery(
    layout: &Layout,
) -> Result<Artifact, crate::election_config::Problem> {
    super::portable_messaging::validate_delivery(layout)?;
    let importable = zip_stored(&layout.importable)?;

    let mut members = Vec::with_capacity(layout.auxiliary.len() + 2);
    members.push(Artifact {
        name: IMPORTABLE_MEMBER.to_string(),
        bytes: importable,
    });

    // The Admin Portal's own settings, nested for the same reason the event
    // configuration is: **one thing to hand to each importer.** Administrators,
    // roles and templates are loaded through the Portal's settings import, and
    // loose beside the event zip they were four files somebody had to know
    // belonged together — including the one carrying passwords.
    //
    // A second nested zip rather than more members of the first: putting them in
    // the importable zip would mean importing an election event could create
    // administrator accounts, which is the invariant this whole module is arranged
    // around and is asserted a few tests below.
    let (portal, loose): (Vec<Artifact>, Vec<Artifact>) = layout
        .auxiliary
        .iter()
        .cloned()
        .partition(|artifact| admin_portal_member(&artifact.name));

    if !portal.is_empty() {
        members.push(Artifact {
            name: ADMIN_PORTAL_MEMBER.to_string(),
            bytes: zip_stored(&portal)?,
        });
    }

    // What is left is applied rather than imported — the two realm patches — and
    // stays where somebody opening the delivery can see it.
    members.extend(loose);

    Ok(Artifact {
        name: layout.archive_name.clone(),
        bytes: zip(&members)?,
    })
}

/// The census inside a save file. `export_voters-<id>.csv` is the delivery's name
/// for the same thing; this one is not keyed by an identifier because a save file
/// holds exactly one plan.
pub const CENSUS_MEMBER: &str = "census.csv";

/// Where a save file keeps the bytes the plan's file names point at.
///
/// A directory rather than the root, so a client whose logo is called
/// `blueprint.json` cannot shadow the plan. Contrived, and it costs one string to
/// make impossible.
pub const FILES_PREFIX: &str = "files/";

/// What the wizard hands over when somebody saves work in progress.
///
/// **A zip, always, and never a bare `blueprint.json`.** The plan stopped carrying
/// its own census and its own bytes, so a JSON on its own is no longer the whole
/// document — it is a document with the members' names and the candidates'
/// photographs missing, which is exactly the kind of loss nobody notices until the
/// file is reopened somewhere else.
///
/// Three kinds of member, and the layout is deliberately not the delivery's:
///
/// - `blueprint.json`, the same name a delivery uses, so one reader opens both.
/// - `census.csv`, written by the same writer the delivery's voters CSV uses.
/// - `files/<name>`, keyed by the name the plan itself carries.
///
/// A bare `blueprint.json` must keep *opening* forever — somebody has one saved
/// from last month, and refusing it would be refusing their work. The rule is about
/// what this hands over, not about what it accepts.
#[cfg(feature = "election_config_archive")]
pub fn save_file(
    plan: &crate::election_config::architect::Blueprint,
    sources: &crate::election_config::sources::Sources,
) -> Result<Artifact, crate::election_config::Problem> {
    use crate::election_config::problem::Code;
    use crate::election_config::sources::BATCH;

    super::demo_credentials::reject_ordinary_credentials(&plan.platform)
        .map_err(|_| crate::election_config::Problem::error(
            Code::NotApproved, "save", "ordinary plans cannot carry administrator or trustee credentials"
        ))?;

    super::portable_messaging::validate_workbook_sheets(
        &plan.platform,
        plan.base_export.as_ref(),
    )?;

    let refused = |message: String| {
        crate::election_config::Problem::error(
            Code::InvalidValue,
            "save",
            message,
        )
    };

    let json = serde_json::to_vec_pretty(
        &crate::election_config::architect::as_written(plan),
    )
    .map_err(|error| {
        refused(format!("this plan could not be written out ({error})"))
    })?;

    let mut members = vec![Artifact {
        name: PLAN_MEMBER.to_string(),
        bytes: json,
    }];

    if let Some(census) = &sources.census {
        census.rewind().map_err(refused)?;
        // Written a batch at a time into one buffer. The buffer is the honest limit
        // of a zip member — an entry has to be written before the next one starts —
        // and it is one copy rather than the three a plan used to carry.
        let mut csv = String::new();
        csv.push_str(&census.columns().join(","));
        csv.push('\n');
        loop {
            let batch = census.next_batch(BATCH).map_err(refused)?;
            if batch.is_empty() {
                break;
            }
            for voter in &batch {
                let row: Vec<String> = census
                    .columns()
                    .iter()
                    .map(|column| {
                        quoted(crate::election_config::sources::cell_of(
                            voter, column,
                        ))
                    })
                    .collect();
                csv.push_str(&row.join(","));
                csv.push('\n');
            }
        }
        members.push(Artifact {
            name: CENSUS_MEMBER.to_string(),
            bytes: csv.into_bytes(),
        });
    }

    for (name, bytes) in &sources.files {
        members.push(Artifact {
            name: format!("{FILES_PREFIX}{name}"),
            bytes: bytes.to_vec(),
        });
    }

    let slug = plan.external_id.trim();
    let slug = if slug.is_empty() { "election" } else { slug };
    Ok(Artifact {
        name: format!("{slug}-plan.zip"),
        bytes: zip(&members)?,
    })
}

/// One CSV field, quoted only where it has to be.
///
/// The same rule `emit::plain_csv` follows, written again here rather than shared
/// because that module is about the *bundle's* tables and this is about a save
/// file. A comma, a quote or a newline in a member's name is ordinary — `O'Brien,
/// Jr.` — and an unquoted one turns one member into two on the way back in.
fn quoted(value: &str) -> String {
    if value.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

/// The plan inside a delivery zip, or the reason it is not there.
///
/// The other half of [`delivery`]. `Import Configuration` is handed whatever a client
/// kept, and what a client keeps is the whole delivery — so the wizard has to open it and
/// find `blueprint.json`, rather than asking somebody to unzip it first and pick the right
/// file out of eight.
///
/// Here rather than in TypeScript, and the reason is the same one that put `delivery`
/// here: the layout would then exist in two places and drift. `zip` is already a
/// dependency of this crate, and the round trip — written by `delivery`, read by this —
/// is testable in Rust where both ends are.
///
/// Deliberately narrow. It returns the plan's bytes and nothing else: whether they
/// deserialize into a `Blueprint` is `validate_plan`'s business, and a caller that
/// already has a bare `blueprint.json` should not come through here at all.
#[cfg(feature = "election_config_archive")]
pub fn plan_in_delivery(
    bytes: &[u8],
) -> Result<Vec<u8>, crate::election_config::Problem> {
    use crate::election_config::problem::Code;
    use std::io::Read;

    let refused = |message: String| {
        crate::election_config::Problem::error(
            Code::InvalidValue,
            "delivery",
            message,
        )
    };

    let mut outer = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|error| {
        refused(format!(
            "this is not a configuration: it could not be opened as a zip ({error})"
        ))
    })?;

    // The names first, so the borrow of `outer` for reading does not overlap the borrow
    // for listing. Cheap either way, and it means the failure can say what *was* in the
    // zip — which is the difference between fixing it and guessing.
    let names: Vec<String> = (0..outer.len())
        .filter_map(|at| {
            outer.by_index(at).ok().and_then(|entry| {
                entry.name().ok().map(|name| name.into_owned())
            })
        })
        .collect();

    if !names.iter().any(|name| name == PLAN_MEMBER) {
        return Err(refused(format!(
            "this zip has no {PLAN_MEMBER}, so there is no plan in it to reopen. It \
             contains: {}",
            if names.is_empty() {
                "nothing".to_string()
            } else {
                names.join(", ")
            }
        )));
    }

    let mut plan = Vec::new();
    outer
        .by_name(PLAN_MEMBER)
        .map_err(|error| {
            refused(format!("{PLAN_MEMBER} could not be opened ({error})"))
        })?
        .read_to_end(&mut plan)
        .map_err(|error| {
            refused(format!("{PLAN_MEMBER} could not be read ({error})"))
        })?;

    Ok(plan)
}
