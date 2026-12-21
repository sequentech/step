// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Turning a source document's rows into an import bundle.
//!
//! Each entity is a rendered template with the row's dotted-path columns
//! deep-merged over it, identified by a [`super::ids::IdFactory`] uuid5, and
//! joined to the others by `external_id`. Nothing here reaches for a clock or a
//! filesystem, so the same build runs in `step-cli` and in a browser and produces
//! the same bytes.
//!
//! Problems accumulate rather than stopping at the first one: an author fixing a
//! spreadsheet wants the whole list, not one round trip per mistake. Every
//! problem carries the sheet and row it came from, because a bundle path is no
//! use to whoever has to edit the file.
//!
//! Split across three files so each stays readable, all one unit of code: the CSV
//! members and the files that travel beside a bundle are in `build_tables.rs`, and
//! everything to do with the Keycloak realm is in `build_realm.rs`. Both are child
//! modules, so both can reach the resolved ids without any of it being public.

use crate::election_config::ids::IdFactory;
use crate::election_config::paths::{deep_merge, set_path, split_path};
use crate::election_config::presets::{self, AuthPreset, RealmPatch};
use crate::election_config::problem::{Code, Problem, Report};
use crate::election_config::render::TemplateSet;
use crate::election_config::sheet::{
    normalise_sheet_name, Origin, Row, Workbook, SHEET_AREAS,
    SHEET_AREA_CONTESTS, SHEET_CANDIDATES, SHEET_CONTESTS, SHEET_ELECTIONS,
    SHEET_ELECTION_EVENT, SHEET_MATERIALS, SHEET_PARAMETERS, SHEET_REPORTS,
    SHEET_SCHEDULED_EVENTS,
};
use crate::election_config::sources::{CensusSource, Sources};
use crate::types::ceremonies::CeremoniesPolicy;
use serde_json::{json, Map, Value};

#[path = "build_realm.rs"]
mod realm;

#[path = "build_tables.rs"]
mod tables;

pub use realm::PARAM_LOGIN_CUSTOM_CSS;
pub use realm::PARAM_MAX_RECEIVER_REUSE;
pub use tables::{
    CommunicationTemplate, JsonTable, PlainTable, VOTER_LEADING_COLUMNS,
};

/// Timestamp on every generated entity.
///
/// Fixed rather than "now" so that regenerating an unchanged source produces
/// byte-identical output. A real timestamp would make every regeneration a diff
/// with no information in it, and the importer overwrites these anyway.
pub const DEFAULT_CREATED_AT: &str = "2026-01-01T00:00:00.000000Z";

/// Bundle format version written when the base export does not say otherwise.
///
/// The platform line this crate belongs to ([`PLATFORM_VERSION`]), because the
/// bundle has the shape this crate's importer reads. A base export's own string
/// `version` is still carried verbatim: the Admin Portal's historical import
/// passes the running platform's `APP_VERSION` that way, and an existing
/// export keeps the version it was written by.
///
/// [`PLATFORM_VERSION`]: crate::util::version::PLATFORM_VERSION
pub const DEFAULT_VERSION: &str = crate::util::version::PLATFORM_VERSION;

/// The bundle's signing configuration, carried over from a base export.
const SIGNING_RULES_KEY: &str = "signing_rules";
const SIGNING_CHECKS_KEY: &str = "signing_checks";
/// The bundle's enrollment approval matrix, carried over the same way.
const APPROVAL_MATRIX_KEY: &str = "approval_matrix";

/// Columns the builder consumes itself.
///
/// These are not dotted paths into the entity and must not be merged into it —
/// `election.external_id` is how a contest names its election, not a field called
/// `external_id` on an object called `election`.
/// Where the telephone channel's configuration sits on the event sheet.
///
/// Annotation keys rather than schema paths, and `.` is the only separator
/// `split_path` knows — so the colon travels through untouched and these land as
/// `annotations["ivr:config"]`, which is the key the Admin Portal reads.
pub const IVR_CONFIG_COLUMN: &str = "annotations.ivr:config";
pub const IVR_PROMPTS_COLUMN: &str = "annotations.ivr:prompts";
pub const IVR_PHONE_COLUMN: &str = "annotations.ivr:phone-number";

/// What a caller hears in place of an entity's description.
///
/// One column on each of the four sheets that carry a description, holding
/// `{lang: {prompt}}` as a JSON string — the shape `parseIvrEntityAnnotations`
/// reads. Per entity rather than per language, because the platform keeps it as
/// one annotation and splitting it into language columns would mean reassembling
/// it here from an unknown set of them.
pub const IVR_I18N_COLUMN: &str = "annotations.ivr:i18n";

pub fn control_columns(sheet_key: &str) -> &'static [&'static str] {
    match sheet_key {
        // `presentation.logo_file` names a file for the builder to find; it is not a
        // field of `ElectionEventPresentation` and would be carried into the JSON as
        // one by the deep merge below. `build_election_event` reads it off the row
        // and writes `presentation.logo_url` instead.
        // The three IVR annotations are read off the row and written as JSON
        // *strings*, which the generic path cannot do: `coerce_scalar` parses
        // bracketed text into an object, and the platform's annotations are
        // `string: string` — `IvrConfig.tsx` calls `JSON.parse` on what it
        // finds and `parseIvrEntityAnnotations` logs an error for anything
        // else. See `build_election_event`.
        SHEET_ELECTION_EVENT => &[
            "presentation.logo_file",
            IVR_CONFIG_COLUMN,
            IVR_PROMPTS_COLUMN,
            IVR_PHONE_COLUMN,
            IVR_I18N_COLUMN,
        ],
        SHEET_ELECTIONS => &[IVR_I18N_COLUMN],
        SHEET_CONTESTS => &["election.external_id", IVR_I18N_COLUMN],
        SHEET_CANDIDATES => &[
            "contest.external_id",
            IVR_I18N_COLUMN,
            super::workbook_photo::COLUMN,
        ],
        SHEET_AREAS => &["parent.external_id"],
        SHEET_AREA_CONTESTS => &["area.external_id", "contest.external_id"],
        SHEET_SCHEDULED_EVENTS => &[
            "event_name",
            super::schedule_scope::COLUMN,
            "event_type",
            "election.external_id",
            "scheduled_datetime",
        ],
        SHEET_REPORTS => &[
            "election.external_id",
            "template.alias",
            "report_type",
            "cron_config",
            "encryption_policy",
            "password",
            "permission_label",
            "copies",
            "output_formats",
        ],
        _ => &[],
    }
}

/// Parameters whose key opens with one of these is a dotted patch into that
/// target rather than free-form metadata.
pub const PARAMETER_PREFIXES: &[&str] = &[
    "keycloak_event_realm.",
    "keycloak_admin_realm.",
    "election_event.",
];

pub(super) const WORKBOOK_TENANT_PARAMETER: &str = "tenant_package";

/// Parameters the builder acts on directly rather than carrying as metadata.
pub const HANDLED_PARAMETERS: &[&str] = &[
    WORKBOOK_TENANT_PARAMETER,
    "tenant_id",
    super::messaging_config::PARAMETER,
    realm::PARAM_LOGIN_CUSTOM_CSS,
    realm::PARAM_EVENT_REALM,
    realm::PARAM_EVENT_REALM_SOURCE_ID,
    realm::PARAM_MAX_RECEIVER_REUSE,
];

/// Fields of a base entity that describe *that* event rather than the platform's
/// defaults, and so must not leak into a new one.
///
/// `bulletin_board_reference` and `public_key` point at the base event's own
/// board and keys; `statistics` and `status` describe a run that already
/// happened. Carrying any of them over produces an event that looks configured
/// and is not.
const SCRUB_EVENT: &[&str] = &[
    "id",
    "tenant_id",
    "external_id",
    "bulletin_board_reference",
    "public_key",
    "statistics",
    "status",
    "created_at",
    "updated_at",
];

const SCRUB_ELECTION: &[&str] = &[
    "id",
    "tenant_id",
    "election_event_id",
    "external_id",
    "keys_ceremony_id",
    "statistics",
    "status",
    "created_at",
    "last_updated_at",
];

const SCRUB_CONTEST: &[&str] = &[
    "id",
    "tenant_id",
    "election_event_id",
    "election_id",
    "external_id",
    "created_at",
    "last_updated_at",
];

const SCRUB_CANDIDATE: &[&str] = &[
    "id",
    "tenant_id",
    "election_event_id",
    "contest_id",
    "external_id",
    "created_at",
    "last_updated_at",
];

const SCRUB_AREA: &[&str] = &[
    "id",
    "tenant_id",
    "election_event_id",
    "parent_id",
    "name",
    "description",
    "created_at",
    "last_updated_at",
];

/// What a caller may vary about a build.
#[derive(Clone, Default)]
pub struct BuildOptions {
    /// The tenant id to write into the file.
    ///
    /// Import does not read this as a destination: `replace_ids` maps the file's
    /// value onto the tenant of the importing request unconditionally. It still
    /// matters for `export_permissions-<tenant>.csv`, which is a tenant-config
    /// artifact whose name nothing rewrites.
    pub tenant_id: Option<String>,

    /// An existing export to inherit platform defaults from.
    ///
    /// Merged *under* the templates, so it contributes fields the templates do
    /// not know about — a newer platform version's additions, for instance —
    /// without overriding anything the author wrote.
    pub base_export: Option<Value>,

    /// Name for the generated archive. Derived from the event's `external_id`
    /// when absent.
    pub slug: Option<String>,

    /// Timestamp for every entity. [`DEFAULT_CREATED_AT`] when absent.
    pub created_at: Option<String>,

    /// Which authentication preset to apply, overriding the document's
    /// `auth_type`.
    ///
    /// [`presets::NONE`] leaves the realm alone whatever the document declares —
    /// worth having while a client has not yet supplied what a preset needs.
    pub auth_preset: Option<String>,

    /// Images the archive should carry, and which document each one is.
    ///
    /// Not in the workbook, because a cell cannot hold bytes. The sheet carries
    /// `image_document_id` and these carry the file, which is what lets the builder
    /// compose the url a voter's ballot reads — it needs the tenant, and
    /// [`Builder::resolve_tenant_id`] is the only thing that knows which tenant the
    /// bundle will claim.
    ///
    /// Empty for the workbook path, which has no bytes to offer.
    pub images: Vec<ImageFile>,

    /// Voter-facing help documents, for the same reason as [`Self::images`]: a
    /// spreadsheet cell cannot hold bytes, so the sheet names a file and these
    /// carry it.
    ///
    /// Each one's `document_id` must also appear on a `support_materials` row in the
    /// JSON, or the import fails on the *zip entry* with a message about a
    /// replacement map. `validate` refuses that pairing rather than letting the
    /// importer discover it.
    pub materials: Vec<MaterialFile>,

    /// Who holds the election key, and how many of them the tally needs.
    ///
    /// `None` for the workbook path, which has no trustee sheet to draw from —
    /// that bundle keeps the empty `keys_ceremonies` the template writes.
    ///
    /// The names are **names**, not identifiers, and that is the platform's own
    /// convention rather than a shortcut:
    /// `windmill/src/services/import/import_election_event.rs` builds a
    /// `HashMap<name, id>` from `get_all_trustees(tenant_id)` and maps the
    /// bundle's `trustee_ids` through it, the same way a voter's area name is
    /// resolved. And the same trap: an unmatched name goes through
    /// `.unwrap_or_default()` and becomes an empty string, so the ceremony
    /// imports with a member who does not exist and nothing reports it.
    pub keys_ceremony: Option<KeysCeremonyPlan>,

    /// Whether the census leaves voters' contact details to enrollment.
    ///
    /// A historical census carries no email or mobile: enrollment collects them.
    /// Warning that such voters cannot be sent a one-time code would then be true
    /// of every voter and say nothing.
    pub census_contacts_at_enrollment: bool,

    /// Whether the key ceremony is run by people or by the platform.
    ///
    /// Written into the ceremony's `settings`, which is where
    /// `KeysCeremony::policy()` looks and which the importer carries through
    /// untouched. Defaults to `manual-ceremonies` — the platform's own default,
    /// and what every bundle built before this field existed silently was.
    pub ceremony_policy: CeremoniesPolicy,
}

/// Who holds the election key. See [`BuildOptions::keys_ceremony`].
#[derive(Debug, Clone, Default)]
pub struct KeysCeremonyPlan {
    /// Trustee **names**, resolved against the target tenant on import.
    pub trustee_names: Vec<String>,
    pub threshold: i64,
}

/// One image on its way into the archive.
///
/// The three parts of a photograph have to agree, and this holds two of them: the
/// identifier the JSON names and the file the archive carries. See
/// `engineering/how-an-image-travels-in-a-bundle` for what the importer does with
/// them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ImageFile {
    /// The document's identifier, as `image_document_id` and the url both name it.
    pub document_id: String,
    /// The file's own name. The last segment of the url, and of the archive entry.
    pub file_name: String,
    pub bytes: Vec<u8>,
}

/// One voter-facing help document, on its way into the archive.
///
/// The same shape as [`ImageFile`] and a different destination, which is the whole
/// distinction: a candidate's photograph is **public** and goes to `images/`, where
/// the importer uploads it with `is_public = true` and the Voting Portal renders it
/// straight from the public bucket. A support material is **private** — the portal
/// fetches it through the authenticated document route — so it goes to
/// `export_S3_files/`, which the importer uploads against the election event with
/// `is_public = false`.
///
/// Putting one in the other's folder is not a cosmetic error: a material in
/// `images/` is published to anybody holding the URL, and a photograph in
/// `export_S3_files/` 404s on every ballot.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MaterialFile {
    /// The document's identifier, which the material row's `document_id` names.
    pub document_id: String,
    pub file_name: String,
    pub bytes: Vec<u8>,
}

impl MaterialFile {
    /// The archive entry the importer's `export_S3_files/` branch expects.
    ///
    /// `document_<id>_<name>`, matched by the same unanchored `extract_document_uuid`
    /// that reads an image's name — so the tempfile prefix the platform's own
    /// exporter adds is optional here too.
    pub fn entry_name(&self) -> String {
        format!(
            "export_S3_files/document_{}_{}",
            self.document_id, self.file_name
        )
    }
}

impl ImageFile {
    /// The archive entry name the importer's `images/` branch expects.
    ///
    /// No tempfile prefix. The platform's own exports carry a 12-character one —
    /// `enGgihs9azd5document_…` — which is an artefact of how the exporter names
    /// temporary files; `extract_document_uuid` matches unanchored, so leaving it
    /// out is accepted and keeps the same plan producing the same bytes.
    pub fn entry_name(&self) -> String {
        format!("images/document_{}_{}", self.document_id, self.file_name)
    }

    /// Where the file will be readable, relative to `PUBLIC_BUCKET_URL`.
    ///
    /// Bucket-relative rather than absolute: the Voting Portal concatenates, so an
    /// `https://…` value would produce `https://bucket/https://…`.
    pub fn public_path(&self, tenant_id: &str) -> String {
        format!(
            "tenant-{}/document-{}/{}",
            tenant_id, self.document_id, self.file_name
        )
    }
}

/// A built bundle: the JSON document and what was worth saying about it.
#[derive(Clone)]
pub struct Bundle {
    pub slug: String,
    pub tenant_id: String,
    pub event_id: String,
    pub event_external_id: String,

    /// The `export_election_event-<id>.json` document.
    pub export: Value,

    /// `export_voters-<id>.csv`.
    pub voters: PlainTable,

    /// The ERT event's census, `ert_census-<id>.csv`, from the synthetic
    /// voters of the `ErtVoters` sheet; `None` without any. Never part of
    /// `voters`, and named so the official import never reads it.
    pub ert_voters: Option<PlainTable>,

    /// `export_scheduled_events-<id>.csv`, the JSON-in-CSV member.
    ///
    /// Where the voting window actually lives: `scheduled_events` in the JSON
    /// document is not read by the importer.
    pub scheduled_events: JsonTable,
    /// Present only for explicit workbook scopes. The primary table is then Live.
    pub companion_schedules: Option<CompanionSchedules>,
    pub scoped_parameters: Vec<super::parameter_scope::ScopedParameter>,

    /// `export_reports-<id>.csv`, or nothing when the source names no reports.
    pub reports: Option<PlainTable>,

    /// Admin users, tenant-scoped rather than part of the event import.
    ///
    /// A secret: it carries clear-text passwords when the source does.
    pub admin_users: Option<PlainTable>,

    /// The role/permission matrix, transposed into the platform's own shape.
    pub role_permissions: Option<PlainTable>,

    /// Communication and report templates, loaded through the Admin Portal
    /// rather than imported — the event zip has no member for them.
    pub templates: Vec<CommunicationTemplate>,

    /// Photographs, which *are* imported: `images/` members the importer uploads
    /// and keeps pointed at by the same replacement map that renames the JSON.
    pub images: Vec<ImageFile>,

    /// Support materials' files, the private counterpart of [`Self::images`].
    pub materials: Vec<MaterialFile>,

    /// Everything the document asked of the event's Keycloak realm.
    ///
    /// Kept whether or not it could be applied here, so that an `auth_type` or a
    /// `keycloak_event_realm.*` parameter is never lost just because no base
    /// export was given.
    pub realm_patch: RealmPatch,

    /// `keycloak_admin_realm.*` parameters. Tenant-scoped, so not part of the
    /// event import.
    pub admin_realm_patch: Map<String, Value>,

    /// Noncredential tenant sections from the workbook, for deliveries only.
    #[cfg(feature = "election_config_archive")]
    pub(super) workbook_tenant_artifacts: Vec<super::archive::Artifact>,

    /// The `ProjectTasks` tab, validated: `None` without the tab, `Some([])`
    /// for a header-only one. Written as the root `projects_tasks.json`.
    pub project_tasks: Option<Vec<super::project_tasks::ProjectTask>>,

    /// The preset that was applied, if any.
    pub auth_preset: Option<&'static str>,

    /// Warnings. Not errors: the bundle imports, but something about it looks
    /// unintended.
    pub warnings: Report,
}

/// Build a bundle from a source document.
///
/// Returns every problem at once on failure, so one run tells an author
/// everything they need to fix.
pub fn build(
    workbook: &Workbook,
    templates: &TemplateSet,
    options: &BuildOptions,
    sources: &Sources,
) -> Result<Bundle, Report> {
    super::demo_credentials::reject_ordinary_credentials(workbook.sheets())?;
    super::portable_messaging::validate_workbook_sheets(
        workbook.sheets(),
        options.base_export.as_ref(),
    )
    .map_err(Report::from_problem)?;
    let scoped = super::parameter_scope::from_rows(
        workbook.rows(SHEET_PARAMETERS),
        None,
    )?;
    let mut bundle =
        Builder::new(workbook, templates, options, sources)?.build()?;
    super::parameter_scope::check_document(&bundle.export, &scoped)
        .map_err(|e| Problem::error(Code::InvalidValue, "Parameters", e))?;
    bundle.scoped_parameters = scoped;
    // A site with no Internet would show an empty space for these.
    for problem in super::page_images::check(workbook) {
        bundle.warnings.push(problem);
    }
    Ok(bundle)
}

struct Builder<'a> {
    workbook: &'a Workbook,
    templates: &'a TemplateSet,
    base_export: Value,
    created_at: String,

    report: Report,

    /// `(type, key) -> value` from the Parameters sheet, in sheet order.
    parameters: Vec<(String, String, Value)>,

    auth_preset: Option<&'static AuthPreset>,
    realm_patch: RealmPatch,

    /// Who holds the election key. See [`BuildOptions::keys_ceremony`].
    keys_ceremony: Option<KeysCeremonyPlan>,
    ceremony_policy: CeremoniesPolicy,
    images: Vec<ImageFile>,
    materials: Vec<MaterialFile>,

    event_row: Row,
    event_external_id: String,
    event_id: String,
    tenant_id: String,
    slug: String,
    ids: IdFactory,

    /// The census this build was handed, where it was handed one.
    ///
    /// **Only its `columns()` are read**, and that is the whole reason it is here.
    /// `declare_census_attributes` turns every census column into a Keycloak
    /// user-profile attribute, and Keycloak silently drops an attribute its profile
    /// does not declare — so the column list has to be answerable without reading a
    /// census, which a `Vec` of rows cannot promise and a source can.
    ///
    /// The rows still come from the workbook's Voters sheet. See
    /// [`Builder::build_voters`] for why, and for what has to change first.
    census: Option<&'a dyn CensusSource>,

    /// `external_id` -> generated UUID, per entity kind.
    election_ids: Vec<(String, String)>,
    contest_ids: Vec<(String, String)>,
    area_ids: Vec<(String, String)>,
    area_names: Vec<(String, String)>,
    /// See [`BuildOptions::census_contacts_at_enrollment`].
    census_contacts_at_enrollment: bool,
}

impl<'a> Builder<'a> {
    fn new(
        workbook: &'a Workbook,
        templates: &'a TemplateSet,
        options: &BuildOptions,
        sources: &'a Sources,
    ) -> Result<Self, Report> {
        let mut report = Report::default();
        let event_row = event_row(workbook).map_err(|problem| {
            let mut report = Report::default();
            report.push(problem);
            report
        })?;

        let event_external_id = match event_row.text("external_id") {
            Some(id) if !id.trim().is_empty() => id.trim().to_string(),
            _ => {
                let origin = event_row.origin(Some("external_id"));
                report.push(
                    Problem::error(
                        Code::MissingField,
                        origin.to_string(),
                        "the election event needs an external_id: every \
                         generated identifier is derived from it",
                    )
                    .at(&origin),
                );
                return Err(report);
            }
        };

        // Unwrap is sound: the id was just checked to be non-empty.
        let ids = IdFactory::new(&event_external_id)
            .expect("a non-empty external_id always yields a factory");
        let event_id = ids.uid("election_event", &[&event_external_id]);

        let base_export = options.base_export.clone().unwrap_or(Value::Null);
        let mut builder = Builder {
            keys_ceremony: options.keys_ceremony.clone(),
            ceremony_policy: options.ceremony_policy.clone(),
            images: options.images.clone(),
            materials: options.materials.clone(),
            census: sources.census.as_deref(),
            workbook,
            templates,
            base_export,
            created_at: options
                .created_at
                .clone()
                .unwrap_or_else(|| DEFAULT_CREATED_AT.to_string()),
            report,
            parameters: Vec::new(),
            auth_preset: None,
            realm_patch: RealmPatch::default(),
            event_row,
            event_external_id: event_external_id.clone(),
            event_id,
            tenant_id: String::new(),
            slug: options
                .slug
                .clone()
                .unwrap_or_else(|| slugify(&event_external_id)),
            ids,
            election_ids: Vec::new(),
            contest_ids: Vec::new(),
            area_ids: Vec::new(),
            area_names: Vec::new(),
            census_contacts_at_enrollment: options
                .census_contacts_at_enrollment,
        };

        builder.parameters = builder.read_parameters();
        builder.tenant_id =
            builder.resolve_tenant_id(options.tenant_id.as_deref());
        builder.auth_preset =
            builder.resolve_auth_preset(options.auth_preset.as_deref());
        Ok(builder)
    }

    fn build(mut self) -> Result<Bundle, Report> {
        // Built before the realm, because the realm applies it, and before the
        // entities so that a preset's requirements are reported first.
        self.realm_patch = self.build_realm_patch();
        self.warn_permission_labels();

        let elections = self.build_elections();
        let contests = self.build_contests();
        let candidates = self.build_candidates();
        let areas = self.build_areas();
        let area_contests = self.build_area_contests();
        let event = self.build_election_event(&elections);
        // After the event, because a stale base event id is swapped out of the
        // realm's URLs and that id comes from the base export.
        let realm = self.build_realm(&event, &areas);
        let admin_realm_patch = self.admin_realm_patch();
        // Validate the effective realm after explicit overrides; a standalone
        // patch is checked too, before any artifact can carry a placeholder.
        let credential_source = if realm.is_null() {
            Value::Object(self.realm_patch.patch.clone())
        } else {
            realm.clone()
        };
        if let Err(problem) =
            super::scanovate::validate_authoring(&credential_source)
        {
            self.report.push(problem);
        }
        if let Some(notice) =
            super::scanovate::credential_notice(&credential_source)
        {
            self.report.push(notice);
        }

        // **No keys ceremony, ever, from either path.**
        //
        // A ceremony's `trustee_ids` carries trustee *names*, which the importer
        // resolves against trustees the target tenant already has. A name it cannot
        // find becomes an empty string through `unwrap_or_default`, and the insert
        // then parses `""` as a `Uuid` — so one unrecognised name refuses the
        // *entire* import with `Error parsing trustee_ids as UUIDs`, a message that
        // never mentions trustees, and the event is never created.
        //
        // Neither producer can avoid that. A spreadsheet and a browser are both
        // written away from the environment being imported into, so neither knows
        // which trustees exist, and no derivation fixes it: a valid value is a row in
        // that database, so an id generated from a name parses and then matches
        // nothing.
        //
        // So the ceremony is delivery information rather than import data. It travels
        // in the outer zip as `ceremony_schedule.json` and `trustees_list.json`, and
        // the ceremony itself is made in the Admin Portal afterwards, where trustees
        // are picked from the ones that exist rather than spelled.
        let keys_ceremonies: Vec<Value> = Vec::new();

        // One row per material the caller supplied, carrying the `document_id`
        // that puts the archive entry's identifier into the importer's replacement
        // map. Built here rather than from a sheet column so the derivation stays
        // in one place, the way `keys_ceremonies` is.
        // From the **sheet**, so the wizard and a workbook produce the same rows.
        //
        // The row names a file; the bytes arrive separately in `options.materials`,
        // keyed by that name — which is what lets a workbook carry documents at all:
        // a spreadsheet cell cannot hold one, so the sheet names `rules.pdf` and the
        // caller hands over a folder or a zip containing it.
        //
        // The document identifier is derived here from the row's `external_id`
        // rather than stored, exactly as every other entity's is, so the JSON and
        // the archive entry cannot disagree and two runs of one workbook produce the
        // same bytes.
        let mut support_materials: Vec<Value> = Vec::new();
        let mut material_files: Vec<MaterialFile> = Vec::new();
        let by_name: std::collections::BTreeMap<&str, &MaterialFile> = self
            .materials
            .iter()
            .map(|file| (file.file_name.as_str(), file))
            .collect();

        for row in self.workbook.rows(SHEET_MATERIALS) {
            let external_id = row.text("external_id").unwrap_or_default();
            if external_id.is_empty() {
                self.report.push(
                    Problem::error(
                        Code::MissingField,
                        format!("{}.external_id", SHEET_MATERIALS),
                        "a support material needs an identifier: its document's id \
                         is derived from it, so without one the file cannot be \
                         matched to the row",
                    )
                    .id("material.no-identifier"),
                );
                continue;
            }

            let file_name = row.text("file").unwrap_or_default();
            let document_id = (!file_name.is_empty())
                .then(|| self.ids.uid("material-document", &[&external_id]));

            // A row naming a file nobody supplied. Refused rather than emitted:
            // the row would import as a link to a document that was never created,
            // which is a tab of broken links and no error anywhere.
            if !file_name.is_empty() {
                match by_name.get(&*file_name) {
                    Some(file) => material_files.push(MaterialFile {
                        document_id: document_id.clone().unwrap_or_default(),
                        file_name: file.file_name.clone(),
                        bytes: file.bytes.clone(),
                    }),
                    None => {
                        self.report.push(
                            Problem::error(
                                Code::DanglingReference,
                                format!("{}.file", SHEET_MATERIALS),
                                format!(
                                    "'{file_name}' is named here and was not \
                                     supplied. Put the file beside the workbook \
                                     under exactly that name."
                                ),
                            )
                            .id("material.file-missing")
                            .detail("file", &file_name)
                            .about(Some(&external_id)),
                        );
                        continue;
                    }
                }
            }

            let mut data = serde_json::Map::new();
            if !file_name.is_empty() {
                data.insert("file_name".to_string(), json!(file_name));
            }
            // Whatever languages the sheet actually carries, read off the row's
            // own headers rather than from a list of languages this function does
            // not have. `presentation.i18n.<lang>.title` is the workbook's own
            // shape, so a bilingual sheet needs no extra column convention.
            let mut title = serde_json::Map::new();
            for (column, value) in &row.cells {
                if let Some(rest) = column.strip_prefix("presentation.i18n.") {
                    if let Some(language) = rest.strip_suffix(".title") {
                        title.insert(language.to_string(), value.clone());
                    }
                }
            }
            if !title.is_empty() {
                data.insert("title".to_string(), Value::Object(title));
            }

            support_materials.push(json!({
                "id": self.ids.uid("support_material", &[&external_id]),
                "tenant_id": self.tenant_id,
                "election_event_id": self.event_id,
                "document_id": document_id,
                "kind": row.text("kind").filter(|kind| !kind.is_empty())
                    .unwrap_or("document"),
                "data": Value::Object(data),
                "labels": {},
                "annotations": {},
                "is_hidden": row.get("is_hidden").and_then(Value::as_bool).unwrap_or(false),
                "created_at": self.created_at,
                "last_updated_at": self.created_at,
            }));
        }

        // A file nobody named. The mirror of the check above, and the more dangerous
        // of the two: it lands in the archive, the importer creates a document for
        // it, and nothing ever points at it.
        for file in &self.materials {
            if !material_files
                .iter()
                .any(|used| used.file_name == file.file_name)
            {
                self.report.push(
                    Problem::warning(
                        Code::BallotCoverage,
                        SHEET_MATERIALS,
                        format!(
                            "'{}' was supplied and no row names it, so it would be \
                             uploaded and shown to nobody.",
                            file.file_name
                        ),
                    )
                    .id("material.file-unused")
                    .detail("file", &file.file_name),
                );
            }
        }

        let version = self
            .base_export
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or(DEFAULT_VERSION)
            .to_string();

        let mut export = json!({
            "tenant_id": self.tenant_id,
            "keycloak_event_realm": realm,
            "election_event": event,
            "elections": elections,
            "contests": contests,
            "candidates": candidates,
            "areas": areas,
            "area_contests": area_contests,
            // The voting window travels in export_scheduled_events.csv, which is
            // the member import_election_event.rs actually reads.
            "scheduled_events": Value::Null,
            // Reports likewise come from export_reports.csv: insert_reports is
            // only ever reached from process_reports_file, so a populated array
            // here would be silently dropped.
            "reports": [],
            "keys_ceremonies": keys_ceremonies,
            "applications": [],
            "support_materials": support_materials,
            "version": version,
        });

        match super::messaging_config::from_rows(
            self.workbook.rows(SHEET_PARAMETERS),
            &self.base_export,
            &self.election_ids,
        ) {
            Ok(Some(config)) => {
                export[super::messaging_config::PARAMETER] = config
            }
            Ok(None) => {}
            Err(problem) => self.report.push(problem),
        }

        // How the event signs its protected actions belongs to the event as a
        // whole, so a base export's configuration is carried over as it is:
        // that is how a client's preset (its rules and certificate checks)
        // reaches a bundle built from a workbook. The approval matrix travels
        // the same way.
        for key in [SIGNING_RULES_KEY, SIGNING_CHECKS_KEY, APPROVAL_MATRIX_KEY]
        {
            if let Some(value) =
                self.base_export.get(key).filter(|value| !value.is_null())
            {
                export[key] = value.clone();
            }
        }

        // The workbook's own signing sheets, field by field, over the base
        // export: a sheet is what the author (or the plan, or the historical
        // source) said, and a sheet with no rows says "no rules". An absent
        // sheet leaves the base export's value, or nothing.
        match crate::election_config::signing_sheet::PlannedSigning::from_workbook(
            self.workbook,
        ) {
            Ok(signing) => {
                if let Some(rules) = signing.rules {
                    export[SIGNING_RULES_KEY] = serde_json::to_value(rules)
                        .expect("signing rules serialize");
                }
                if let Some(checks) = signing.checks {
                    export[SIGNING_CHECKS_KEY] = serde_json::to_value(checks)
                        .expect("certificate checks serialize");
                }
                if let Some(matrix) = signing.approval_matrix {
                    export[APPROVAL_MATRIX_KEY] = matrix;
                }
            }
            Err(problems) => {
                for problem in problems {
                    self.report.push(problem);
                }
            }
        }

        if let Err(problem) =
            super::signing_sheet::require_signing_receiver(&export)
        {
            self.report.push(problem);
            return Err(self.report);
        }

        // Built after the entities, because every one of these resolves an
        // external_id against them.
        let voters = self.build_voters();
        let ert_voters = self.build_ert_voters();
        let (scheduled_events, companion_schedules) =
            self.build_scheduled_events();
        let reports = self.build_reports();
        let admin_users = self.build_admin_users();
        let role_permissions = self.build_role_permissions();
        let mut templates = self.build_templates();
        self.add_message_templates(&mut templates);
        #[cfg(feature = "election_config_archive")]
        let workbook_tenant_artifacts =
            match super::tenant_package::workbook_artifacts(
                self.workbook.rows(SHEET_PARAMETERS),
                &self.tenant_id,
            ) {
                Ok(artifacts) => artifacts,
                Err(problem) => {
                    self.report.push(problem);
                    Vec::new()
                }
            };

        // The delivery project plan. Not part of the event: it reaches the
        // delivery root as `projects_tasks.json` through `archive::layout`,
        // and a bad row refuses the build here, with its cell, rather than
        // signing a member a reader would refuse.
        let project_tasks =
            match super::project_tasks::from_workbook(self.workbook) {
                Ok(tasks) => tasks,
                Err(problems) => {
                    for problem in problems {
                        self.report.push(problem);
                    }
                    None
                }
            };

        #[cfg(not(feature = "election_config_archive"))]
        if self.parameter(WORKBOOK_TENANT_PARAMETER).is_some() {
            self.warn(
                WORKBOOK_TENANT_PARAMETER,
                "tenant settings are omitted because this build does not support delivery archives",
            );
        }

        if self.report.has_errors() {
            return Err(self.report);
        }

        // Only warnings are left, and they travel with the bundle.
        Ok(Bundle {
            slug: self.slug,
            tenant_id: self.tenant_id,
            event_id: self.event_id,
            event_external_id: self.event_external_id,
            export,
            voters,
            ert_voters,
            scheduled_events,
            companion_schedules,
            scoped_parameters: Vec::new(),
            reports,
            admin_users,
            role_permissions,
            templates,
            images: self.images,
            materials: material_files,
            realm_patch: self.realm_patch,
            admin_realm_patch,
            #[cfg(feature = "election_config_archive")]
            workbook_tenant_artifacts,
            project_tasks,
            auth_preset: self.auth_preset.map(|preset| preset.name),
            warnings: self.report,
        })
    }

    // -- problems ---------------------------------------------------------

    /// Record a problem and keep going, so one run reports every issue.
    pub(super) fn problem(
        &mut self,
        origin: Origin,
        code: Code,
        message: impl Into<String>,
    ) {
        // One line for roughly forty complaints, which is the whole reason this
        // funnel exists: every check that reads the workbook comes through here
        // already holding the `Origin`, so none of them can forget the locator.
        self.report.push(
            Problem::error(code, origin.to_string(), message).at(&origin),
        );
    }

    pub(super) fn warn(
        &mut self,
        path: impl Into<String>,
        message: impl Into<String>,
    ) {
        self.report
            .push(Problem::warning(Code::InvalidValue, path, message));
    }

    // -- parameters -------------------------------------------------------

    fn read_parameters(&mut self) -> Vec<(String, String, Value)> {
        let mut parameters = Vec::new();
        let mut warnings = Vec::new();

        for row in self.workbook.rows(SHEET_PARAMETERS) {
            if super::schedule_scope::has_scope(row) {
                continue;
            }
            let Some(key) = row.get("key") else {
                // A row with a comment but no key is a note to the author.
                continue;
            };
            let key = value_as_text(key).trim().to_string();
            if key.is_empty() {
                continue;
            }

            match row.get("value") {
                Some(value) => {
                    let kind = row
                        .get("type")
                        .map(|kind| value_as_text(kind).trim().to_string())
                        .unwrap_or_default();
                    parameters.push((kind, key, value.clone()));
                }
                None => {
                    // A key with no value is a placeholder the author left
                    // blank, e.g. an IdP metadata URL pending the client.
                    warnings.push((
                        row.origin(Some("value")).to_string(),
                        format!(
                            "parameter '{key}' has no value and is ignored"
                        ),
                    ));
                }
            }
        }

        for (path, message) in warnings {
            self.warn(path, message);
        }
        parameters
    }

    /// Look a parameter up by key, whatever its `type` column says.
    ///
    /// The type column is documentation for the author; nothing downstream
    /// distinguishes an `event` parameter from a `settings` one.
    fn parameter(&self, key: &str) -> Option<&Value> {
        self.parameters
            .iter()
            .find(|(_, name, _)| name == key)
            .map(|(_, _, value)| value)
    }

    /// Parameters whose key is a dotted path under `prefix`.
    fn parameter_patches(&self, prefix: &str) -> Vec<(String, Value)> {
        self.parameters
            .iter()
            .filter_map(|(_, key, value)| {
                key.strip_prefix(prefix)
                    .map(|path| (path.to_string(), value.clone()))
            })
            .collect()
    }

    /// Put the entity's spoken prompt on it, if the row carries one.
    ///
    /// Shared by the four builders rather than written out in each, and it is a
    /// string for the same reason the event's three are: the platform's
    /// annotations are `string: string`, and `parseIvrEntityAnnotations` logs
    /// "Unexpected type of ivr entity annotation" for anything else. `Row` has
    /// already coerced a bracketed cell into an object, so whatever it became is
    /// serialised back.
    fn apply_ivr_prompt(&self, row: &Row, entity: &mut Map<String, Value>) {
        let Some(value) = row.get(IVR_I18N_COLUMN) else {
            return;
        };
        let text = match value {
            Value::Null => return,
            Value::String(raw) => raw.trim().to_string(),
            other => match serde_json::to_string(other) {
                Ok(text) => text,
                Err(_) => return,
            },
        };
        if text.is_empty() || text == "{}" {
            return;
        }

        let mut annotations = match entity.get("annotations") {
            Some(Value::Object(existing)) => existing.clone(),
            _ => Map::new(),
        };
        annotations.insert("ivr:i18n".to_string(), Value::String(text));
        entity.insert("annotations".to_string(), Value::Object(annotations));
    }

    /// Parameters nothing acts on, to be carried in the event's annotations.
    ///
    /// Recorded rather than dropped: a row someone put in the spreadsheet meant
    /// something to them, and silently ignoring it is how a setting goes missing
    /// on election day.
    fn uninterpreted_parameters(&self) -> Vec<(String, Value)> {
        // A key a preset takes is not uninterpreted, whether or not a preset was
        // selected: reporting it as ignored while a preset would have acted on it
        // contradicts itself.
        let consumed = presets::all_preset_parameters();

        let mut carried: Vec<(String, Value)> = self
            .parameters
            .iter()
            .filter(|(_, key, _)| {
                !HANDLED_PARAMETERS.contains(&key.as_str())
                    && !consumed.contains(&key.as_str())
                    && !PARAMETER_PREFIXES
                        .iter()
                        .any(|prefix| key.starts_with(prefix))
            })
            .map(|(kind, key, value)| {
                let kind = if kind.is_empty() { "event" } else { kind };
                // The prefix is what the SEIU1000 bundle already carries; keeping
                // it means a regenerated event does not move its annotations.
                (
                    format!("janitor.param.{kind}.{key}"),
                    match value {
                        Value::String(_) => value.clone(),
                        other => Value::String(other.to_string()),
                    },
                )
            })
            .collect();
        carried.sort_by(|left, right| left.0.cmp(&right.0));
        carried
    }

    fn resolve_tenant_id(&self, explicit: Option<&str>) -> String {
        if let Some(explicit) = explicit.filter(|id| !id.is_empty()) {
            return explicit.to_string();
        }
        if let Some(from_parameters) = self.parameter("tenant_id") {
            let text = value_as_text(from_parameters);
            if !text.is_empty() {
                return text;
            }
        }
        if let Some(from_base) =
            self.base_export.get("tenant_id").and_then(Value::as_str)
        {
            if !from_base.is_empty() {
                return from_base.to_string();
            }
        }
        self.ids.tenant_id()
    }

    // -- entities ---------------------------------------------------------

    /// Render a template, then merge the row's dotted paths over it.
    pub(super) fn render(
        &mut self,
        template: &str,
        row: Option<&Row>,
        context: Value,
    ) -> Map<String, Value> {
        let rendered = match self.templates.render_json(template, &context) {
            Ok(rendered) => rendered,
            Err(problem) => {
                // A template that does not render is a bug in the template, not
                // in the document, so it is reported as-is.
                self.report.push(problem);
                return Map::new();
            }
        };

        let Some(row) = row else {
            return rendered;
        };

        let excluded = control_columns(&normalise_sheet_name(&row.sheet));
        match row.overrides(excluded) {
            Ok(overrides) => {
                match deep_merge(
                    Value::Object(rendered),
                    Value::Object(overrides),
                ) {
                    Value::Object(merged) => merged,
                    // deep_merge of two objects is an object.
                    _ => unreachable!("merging two objects yields an object"),
                }
            }
            Err(problem) => {
                self.report.push(problem);
                rendered
            }
        }
    }

    /// The first entity of `key` in the base export, scrubbed, if there is one.
    fn base(&self, key: &str, scrub: &[&str]) -> Option<Map<String, Value>> {
        let value = self.base_export.get(key)?;
        let object = match value {
            Value::Object(object) => object.clone(),
            Value::Array(items) => match items.first() {
                Some(Value::Object(object)) => object.clone(),
                _ => return None,
            },
            _ => return None,
        };
        if object.is_empty() {
            return None;
        }

        let mut scrubbed = object;
        for field in scrub {
            scrubbed.remove(*field);
        }
        Some(scrubbed)
    }

    /// Merge a scrubbed base entity under `entity`, then reassert identity.
    ///
    /// Identity always comes from this build, never from the base: a base export
    /// naming its own ids is the whole reason the fields are scrubbed, and
    /// reasserting them makes that impossible to get wrong by adding a field.
    fn under_base(
        &self,
        entity: Map<String, Value>,
        key: &str,
        scrub: &[&str],
        identity: &[(&str, &str)],
    ) -> Map<String, Value> {
        let Some(base) = self.base(key, scrub) else {
            return entity;
        };
        let merged = deep_merge(Value::Object(base), Value::Object(entity));
        let mut merged = match merged {
            Value::Object(object) => object,
            _ => unreachable!("merging two objects yields an object"),
        };
        for (field, value) in identity {
            merged.insert((*field).to_string(), json!(value));
        }
        merged
    }

    fn build_election_event(&mut self, elections: &Value) -> Value {
        let context = json!({
            "id": self.event_id,
            "tenant_id": self.tenant_id,
            "created_at": self.created_at,
        });
        let row = self.event_row.clone();
        let mut event = self.render("election_event", Some(&row), context);
        self.apply_ivr_prompt(&row, &mut event);

        let event_id = self.event_id.clone();
        let tenant_id = self.tenant_id.clone();
        let base = self.base("election_event", SCRUB_EVENT);
        // Unscrubbed, so a base event row counts even when the build scrubs
        // every field it has.
        let mut origin =
            EventOrigin::of(self.base("election_event", &[]).as_ref());
        // A workbook written from a reopened event before the plan stated its
        // mode carries no base export, but it does carry the event it came
        // from beside its realm. That event exists, so it is not new.
        if origin == EventOrigin::New
            && self
                .parameter(realm::PARAM_EVENT_REALM_SOURCE_ID)
                .is_some_and(|id| !value_as_text(id).trim().is_empty())
        {
            origin = EventOrigin::Existing(None);
        }
        let mut event = self.under_base(
            event,
            "election_event",
            SCRUB_EVENT,
            &[("id", &event_id), ("tenant_id", &tenant_id)],
        );
        if let Some(base) = base {
            // Say out loud what the base contributed to the voter's screen.
            let merged = event.clone();
            self.warn_inherited_branding(&base, &merged);
        }

        event.insert("external_id".to_string(), json!(self.event_external_id));
        self.apply_logo(&mut event);

        for (path, value) in self.parameter_patches("election_event.") {
            if let Err(problem) =
                set_path(&mut event, &split_path(&path), value)
            {
                self.report.push(problem);
            }
        }
        default_screen_capture_policy(&mut event, &origin);
        if default_ballot_identity(&mut event, origin, elections)
            == IdentityDefault::LegacyVoterId
        {
            // Said out loud: a base export made before the setting existed
            // may be meant only as a source of platform defaults.
            self.warn(
                "election_event.presentation.ballot_identity",
                "the base export's event names no ballot_identity, so it is \
                 built as voter-id, as the platform reads an event that \
                 predates the setting. Set presentation.ballot_identity to \
                 choose another mode.",
            );
        }

        // The telephone channel's configuration, as the platform keeps it.
        //
        // Read off the row rather than merged in with everything else, because
        // each of these is a JSON *string* and the generic path would parse the
        // bracketed text into an object. An object reaches the Admin Portal as
        // the wrong type and is silently ignored — `IvrConfig.tsx` checks
        // `typeof === "string"` and falls back to `{}` — so the tab would come
        // up empty with nothing anywhere saying why.
        let ivr: Vec<(&str, String)> =
            [IVR_CONFIG_COLUMN, IVR_PROMPTS_COLUMN, IVR_PHONE_COLUMN]
                .iter()
                .filter_map(|column| {
                    // Whatever the cell coerced to, back to a compact JSON string.
                    //
                    // `Row` holds values that have already been through
                    // `coerce_scalar`, and bracketed text is parsed there — so the flow
                    // arrives as an object and `text()` returns nothing for it. Being a
                    // control column keeps it out of the *merge*; it does not un-parse
                    // it. Re-serialising also means a hand-written workbook may put
                    // either a JSON object or a quoted string in the cell and both
                    // reach the platform as the string it wants.
                    let value = self.event_row.get(column)?;
                    let text = match value {
                        Value::Null => return None,
                        Value::String(text) => text.trim().to_string(),
                        other => serde_json::to_string(other).ok()?,
                    };
                    if text.is_empty() {
                        return None;
                    }
                    // The key is what follows `annotations.`, colon and all.
                    let key = column.strip_prefix("annotations.")?;
                    Some((key, text))
                })
                .collect();

        if !ivr.is_empty() {
            let mut annotations = match event.get("annotations") {
                Some(Value::Object(existing)) => existing.clone(),
                _ => Map::new(),
            };
            for (key, text) in ivr {
                annotations.insert(key.to_string(), Value::String(text));
            }
            event.insert("annotations".to_string(), Value::Object(annotations));
        }

        let carried = self.uninterpreted_parameters();
        if !carried.is_empty() {
            let mut annotations = match event.get("annotations") {
                Some(Value::Object(existing)) => existing.clone(),
                _ => Map::new(),
            };
            let mut names: Vec<String> = Vec::new();
            for (name, value) in carried {
                names
                    .push(name.rsplit('.').next().unwrap_or(&name).to_string());
                annotations.insert(name, value);
            }
            event.insert("annotations".to_string(), Value::Object(annotations));

            names.sort();
            names.dedup();
            self.warn(
                "election_event.annotations",
                format!(
                    "these Parameters rows are recorded in \
                     election_event.annotations but not interpreted: {}",
                    names.join(", ")
                ),
            );
        }

        Value::Object(event)
    }

    fn build_elections(&mut self) -> Value {
        let rows: Vec<Row> = self.workbook.rows(SHEET_ELECTIONS).to_vec();
        let mut elections = Vec::new();
        let mut seen: Vec<(String, usize)> = Vec::new();

        for row in &rows {
            let Some(external_id) =
                self.require_external_id(row, "an election", &mut seen)
            else {
                continue;
            };

            if external_id.contains('|') {
                self.problem(row.origin(Some("external_id")), Code::InvalidValue,
                    "an election external_id must not contain '|', the voter authorization separator");
                continue;
            }

            let election_id = self.ids.uid("election", &[&external_id]);
            self.election_ids
                .push((external_id.clone(), election_id.clone()));

            let context = json!({
                "id": election_id,
                "tenant_id": self.tenant_id,
                "election_event_id": self.event_id,
                "created_at": self.created_at,
            });
            let mut election = self.render("election", Some(row), context);
            self.apply_ivr_prompt(row, &mut election);

            let event_id = self.event_id.clone();
            let tenant_id = self.tenant_id.clone();
            let mut election = self.under_base(
                election,
                "elections",
                SCRUB_ELECTION,
                &[
                    ("id", &election_id),
                    ("tenant_id", &tenant_id),
                    ("election_event_id", &event_id),
                ],
            );
            election.insert("external_id".to_string(), json!(external_id));
            elections.push(Value::Object(election));
        }

        if elections.is_empty() {
            self.problem(
                Origin::sheet("Elections"),
                Code::MissingField,
                "an election event needs at least one election",
            );
        }
        Value::Array(elections)
    }

    fn build_contests(&mut self) -> Value {
        let rows: Vec<Row> = self.workbook.rows(SHEET_CONTESTS).to_vec();
        let mut contests = Vec::new();
        let mut seen: Vec<(String, usize)> = Vec::new();

        for row in &rows {
            let Some(external_id) =
                self.require_external_id(row, "a contest", &mut seen)
            else {
                continue;
            };

            let elections = self.election_ids.clone();
            let Some(election_id) = self.resolve(
                row,
                "election.external_id",
                &elections,
                "election",
            ) else {
                continue;
            };

            let contest_id = self.ids.uid("contest", &[&external_id]);
            self.contest_ids
                .push((external_id.clone(), contest_id.clone()));

            let context = json!({
                "id": contest_id,
                "tenant_id": self.tenant_id,
                "election_event_id": self.event_id,
                "election_id": election_id,
                "created_at": self.created_at,
            });
            let mut contest = self.render("contest", Some(row), context);
            self.apply_ivr_prompt(row, &mut contest);

            let event_id = self.event_id.clone();
            let tenant_id = self.tenant_id.clone();
            let mut contest = self.under_base(
                contest,
                "contests",
                SCRUB_CONTEST,
                &[
                    ("id", &contest_id),
                    ("tenant_id", &tenant_id),
                    ("election_event_id", &event_id),
                    ("election_id", &election_id),
                ],
            );
            contest.insert("external_id".to_string(), json!(external_id));
            contests.push(Value::Object(contest));
        }

        if contests.is_empty() {
            self.problem(
                Origin::sheet("Contests"),
                Code::MissingField,
                "an election event needs at least one contest",
            );
        }
        Value::Array(contests)
    }

    /// The photograph for one candidate, by the identifier its row names.
    fn image_for(&self, document_id: &str) -> Option<&ImageFile> {
        self.images
            .iter()
            .find(|image| image.document_id == document_id)
    }

    /// Turn the event row's `presentation.logo_file` into a url and an archive entry.
    ///
    /// By **name**, not by identifier, which is the same choice the Materials sheet
    /// makes and for the same reason: a spreadsheet cell cannot hold bytes, so the
    /// sheet says `logo.png` and the file travels beside the workbook. The identifier
    /// is derived here rather than stored, so the url and the archive entry are the
    /// same string by construction and two runs of one plan produce the same bytes.
    ///
    /// This matters more than it looks. `process_s3_file` pulls the identifier out of
    /// the entry name and fails the **whole import** when it appears nowhere in the
    /// JSON — so an archive carrying a logo the url does not name is not a missing
    /// picture, it is a bundle that will not import. The url is what puts it in the
    /// replacement map.
    fn apply_logo(&mut self, event: &mut Map<String, Value>) {
        let Some(named) = self
            .event_row
            .text("presentation.logo_file")
            .filter(|name| !name.is_empty())
            .map(str::to_string)
        else {
            return;
        };

        let document_id =
            self.ids.uid("logo-document", &[&self.event_external_id]);
        let Some(image) = self
            .images
            .iter_mut()
            .find(|image| image.file_name == named)
        else {
            // Refused rather than skipped: a plan that says it has a logo and
            // builds without one is a client opening their ballot to the plain
            // Sequent header and nothing anywhere saying why.
            self.report.push(
                Problem::error(
                    Code::DanglingReference,
                    format!("{}.presentation.logo_file", SHEET_ELECTION_EVENT),
                    format!(
                        "'{named}' is named as the logo and was not supplied. \
                         Put the file beside the workbook under exactly that name."
                    ),
                )
                .id("logo.file-missing")
                .detail("file", &named),
            );
            return;
        };

        image.document_id = document_id;
        let url = image.public_path(&self.tenant_id);
        if let Err(problem) =
            set_path(event, &split_path("presentation.logo_url"), json!(url))
        {
            self.report.push(problem);
        }
    }

    fn build_candidates(&mut self) -> Value {
        let rows: Vec<Row> = self.workbook.rows(SHEET_CANDIDATES).to_vec();
        let mut candidates = Vec::new();
        let mut seen: Vec<(String, usize)> = Vec::new();
        let mut photos = super::workbook_photo::Budget::default();

        for row in &rows {
            let Some(external_id) =
                self.require_external_id(row, "a candidate", &mut seen)
            else {
                continue;
            };

            let contests = self.contest_ids.clone();
            let Some(contest_id) =
                self.resolve(row, "contest.external_id", &contests, "contest")
            else {
                continue;
            };

            let candidate_id = self.ids.uid("candidate", &[&external_id]);
            let context = json!({
                "id": candidate_id,
                "tenant_id": self.tenant_id,
                "election_event_id": self.event_id,
                "contest_id": contest_id,
                "created_at": self.created_at,
            });
            let mut candidate = self.render("candidate", Some(row), context);
            self.apply_ivr_prompt(row, &mut candidate);

            let event_id = self.event_id.clone();
            let tenant_id = self.tenant_id.clone();
            let mut candidate = self.under_base(
                candidate,
                "candidates",
                SCRUB_CANDIDATE,
                &[
                    ("id", &candidate_id),
                    ("tenant_id", &tenant_id),
                    ("election_event_id", &event_id),
                    ("contest_id", &contest_id),
                ],
            );
            candidate.insert("external_id".to_string(), json!(external_id));

            // An inline photo is converted to the same attached public image
            // as one chosen in the wizard. Never emit its data URL into JSON.
            match photos.read(row) {
                Ok(Some(photo)) => {
                    let document_id = super::architect::image_document_id(
                        &self.ids,
                        &external_id,
                    );
                    if self.image_for(&document_id).is_some() {
                        self.report.push(super::workbook_photo::problem(
                            row,
                            "provide only one photo for a candidate",
                        ));
                    } else {
                        candidate.insert(
                            "image_document_id".to_string(),
                            json!(document_id),
                        );
                        self.images.push(ImageFile {
                            document_id,
                            file_name: photo.file_name,
                            bytes: photo.bytes,
                        });
                    }
                }
                Ok(None) => (),
                Err(problem) => self.report.push(problem),
            }

            // The photograph's other half. `image_document_id` came from the row;
            // the url is composed here because it embeds the tenant, and this is
            // the only place that knows which tenant the bundle claims.
            //
            // Only when the archive actually carries the file: a row naming a
            // document with no member behind it gets no url, and `validate`'s
            // `check_images` says so rather than putting a broken picture on a
            // ballot.
            let named = candidate
                .get("image_document_id")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
                .map(str::to_string);
            if let Some(image) =
                named.as_deref().and_then(|id| self.image_for(id))
            {
                let url = image.public_path(&self.tenant_id);
                let presentation = candidate
                    .entry("presentation".to_string())
                    .or_insert_with(|| json!({}));
                if let Some(presentation) = presentation.as_object_mut() {
                    // Replacing any image entry rather than appending, which is
                    // what the Admin Portal's own uploader does: `getImageUrl`
                    // takes the *first* `is_image` url, so a second one would be
                    // dead weight that only shows up as a stale picture.
                    let mut urls: Vec<Value> = presentation
                        .get("urls")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|url| {
                            url.get("is_image").and_then(Value::as_bool)
                                != Some(true)
                        })
                        .collect();
                    urls.push(json!({"url": url, "is_image": true}));
                    presentation.insert("urls".to_string(), json!(urls));
                }
            }

            candidates.push(Value::Object(candidate));
        }

        Value::Array(candidates)
    }

    fn build_areas(&mut self) -> Value {
        let rows: Vec<Row> = self.workbook.rows(SHEET_AREAS).to_vec();

        // Two passes over the sheet: ids first, so a parent may appear below its
        // own child. Authors do not sort their spreadsheets topologically.
        let mut seen: Vec<(String, usize)> = Vec::new();
        for row in &rows {
            let Some(external_id) =
                self.require_external_id(row, "an area", &mut seen)
            else {
                continue;
            };
            let area_id = self.ids.uid("area", &[&external_id]);
            self.area_ids.push((external_id.clone(), area_id));

            match row.get("name").map(value_as_text) {
                Some(name) if !name.is_empty() => {
                    self.area_names.push((external_id, name));
                }
                _ => self.problem(
                    row.origin(Some("name")),
                    Code::MissingField,
                    "an area needs a name: the voters CSV identifies a \
                     voter's area by name, not by id",
                ),
            }
        }

        // Names have to be unique for the same reason.
        let names = self.area_names.clone();
        for (index, (external_id, name)) in names.iter().enumerate() {
            if let Some((earlier, _)) = names[..index]
                .iter()
                .find(|(_, seen_name)| seen_name == name)
            {
                self.problem(
                    Origin::column("Areas", "name"),
                    Code::DuplicateId,
                    format!(
                        "two areas are both named '{name}' ('{earlier}' and \
                         '{external_id}'); the voters CSV resolves an area by \
                         name, so names must be unique"
                    ),
                );
            }
        }

        let mut areas = Vec::new();
        for row in &rows {
            // Read the way `require_external_id` registered it: `row.text` answers
            // only for a string cell and does not trim, so a numeric or space-padded
            // id resolved in the first pass and not in this one.
            let Some(external_id) = row
                .get("external_id")
                .map(|value| value_as_text(value).trim().to_string())
            else {
                continue;
            };
            let Some(area_id) = lookup(&self.area_ids, &external_id) else {
                continue;
            };

            let mut parent_id = None;
            if row.get("parent.external_id").is_some() {
                let areas_so_far = self.area_ids.clone();
                let Some(resolved) = self.resolve(
                    row,
                    "parent.external_id",
                    &areas_so_far,
                    "area",
                ) else {
                    continue;
                };
                if resolved == area_id {
                    self.problem(
                        row.origin(Some("parent.external_id")),
                        Code::AreaCycle,
                        "an area cannot be its own parent",
                    );
                    continue;
                }
                parent_id = Some(resolved);
            }

            let context = json!({
                "id": area_id,
                "tenant_id": self.tenant_id,
                "election_event_id": self.event_id,
                "created_at": self.created_at,
            });
            let area = self.render("area", Some(row), context);

            let event_id = self.event_id.clone();
            let tenant_id = self.tenant_id.clone();
            let mut area = self.under_base(
                area,
                "areas",
                SCRUB_AREA,
                &[
                    ("id", &area_id),
                    ("tenant_id", &tenant_id),
                    ("election_event_id", &event_id),
                ],
            );
            if let Some(parent_id) = parent_id {
                area.insert("parent_id".to_string(), json!(parent_id));
            }
            areas.push(Value::Object(area));
        }

        if areas.is_empty() {
            self.problem(
                Origin::sheet("Areas"),
                Code::MissingField,
                "an election event needs at least one area; every voter \
                 belongs to one",
            );
        }
        Value::Array(areas)
    }

    fn build_area_contests(&mut self) -> Value {
        let rows: Vec<Row> = self.workbook.rows(SHEET_AREA_CONTESTS).to_vec();
        let mut links = Vec::new();
        let mut seen: Vec<((String, String), usize)> = Vec::new();

        for row in &rows {
            let areas = self.area_ids.clone();
            let contests = self.contest_ids.clone();
            // Through `value_as_text`, like `resolve` below: `row.text` answers only
            // for a string cell, so a numeric id read as nothing here and two
            // different numeric pairs both keyed the duplicate check as ("", "").
            let area_external = row
                .get("area.external_id")
                .map(|value| value_as_text(value).trim().to_string())
                .unwrap_or_default();
            let contest_external = row
                .get("contest.external_id")
                .map(|value| value_as_text(value).trim().to_string())
                .unwrap_or_default();

            let area_id = self.resolve(row, "area.external_id", &areas, "area");
            let contest_id =
                self.resolve(row, "contest.external_id", &contests, "contest");
            let (Some(area_id), Some(contest_id)) = (area_id, contest_id)
            else {
                continue;
            };

            let key = (area_external, contest_external);
            if let Some((_, earlier)) =
                seen.iter().find(|(seen_key, _)| seen_key == &key)
            {
                let message = format!(
                    "area '{}' is already linked to contest '{}' on row {earlier}",
                    key.0, key.1
                );
                self.problem(row.origin(None), Code::DuplicateId, message);
                continue;
            }
            seen.push((key.clone(), row.number));

            let context = json!({
                "id": self.ids.uid("area_contest", &[&key.0, &key.1]),
                "area_id": area_id,
                "contest_id": contest_id,
            });
            let link = self.render("area_contest", Some(row), context);
            links.push(Value::Object(link));
        }

        if links.is_empty() {
            self.problem(
                Origin::sheet("AreaContests"),
                Code::BallotCoverage,
                "no area is linked to any contest, so no voter would see a \
                 ballot",
            );
        }
        Value::Array(links)
    }

    // -- shared row handling ----------------------------------------------

    /// The row's `external_id`, or a problem naming what is wrong with it.
    fn require_external_id(
        &mut self,
        row: &Row,
        what: &str,
        seen: &mut Vec<(String, usize)>,
    ) -> Option<String> {
        let external_id = match row.get("external_id").map(value_as_text) {
            Some(id) if !id.trim().is_empty() => id.trim().to_string(),
            _ => {
                self.problem(
                    row.origin(Some("external_id")),
                    Code::MissingField,
                    format!("{what} needs an external_id"),
                );
                return None;
            }
        };

        if let Some((_, earlier)) =
            seen.iter().find(|(id, _)| id == &external_id)
        {
            let message = format!(
                "external_id '{external_id}' is already used by row {earlier}"
            );
            self.problem(
                row.origin(Some("external_id")),
                Code::DuplicateId,
                message,
            );
            return None;
        }
        seen.push((external_id.clone(), row.number));
        Some(external_id)
    }

    /// `external_id` -> UUID, recording a problem when it does not resolve.
    pub(super) fn resolve(
        &mut self,
        row: &Row,
        column: &str,
        table: &[(String, String)],
        kind: &str,
    ) -> Option<String> {
        let Some(raw) = row.get(column).map(value_as_text) else {
            self.problem(
                row.origin(Some(column)),
                Code::MissingField,
                // Phrased without an article on purpose: "a election" is what
                // the obvious formatting gives, and this message is read by
                // whoever has to fix the file.
                format!(
                    "'{column}' is required: it names the {kind} this row belongs to"
                ),
            );
            return None;
        };
        let key = raw.trim();
        match lookup(table, key) {
            Some(resolved) => Some(resolved),
            None => {
                self.problem(
                    row.origin(Some(column)),
                    Code::DanglingReference,
                    format!("no {kind} has external_id '{key}'"),
                );
                None
            }
        }
    }
}

/// The one row of the ElectionEvent sheet.
fn event_row(workbook: &Workbook) -> Result<Row, Problem> {
    let rows = workbook.rows(SHEET_ELECTION_EVENT);
    match rows.len() {
        0 => Err(Problem::error(
            Code::MissingField,
            "sheet 'ElectionEvent'",
            "this sheet is empty; it must hold exactly one row, with at least \
             an 'external_id' column",
        )),
        1 => Ok(rows[0].clone()),
        count => Err(Problem::error(
            Code::InvalidValue,
            "sheet 'ElectionEvent'",
            format!(
                "this sheet holds {count} rows; an import describes exactly \
                 one election event"
            ),
        )),
    }
}

/// Whether the event being built already exists somewhere, and the identity
/// mode it carries there.
#[derive(Debug, Clone, PartialEq)]
enum EventOrigin {
    /// No base export names an event: a configuration made from scratch.
    New,
    /// The base export carries an event row: one reopened in Architect
    /// (`plan_from_event`) or an export handed to the build as its base. Holds
    /// the mode that row names, if it names one.
    Existing(Option<Value>),
}

impl EventOrigin {
    fn of(base_event: Option<&Map<String, Value>>) -> Self {
        match base_event {
            None => EventOrigin::New,
            Some(event) => EventOrigin::Existing(
                event
                    .get("presentation")
                    .and_then(Value::as_object)
                    .and_then(named_ballot_identity)
                    .cloned(),
            ),
        }
    }
}

pub(super) const BALLOT_IDENTITY_KEY: &str = "ballot_identity";

/// The presentation's identity mode, unless absent, null or blank.
fn named_ballot_identity(presentation: &Map<String, Value>) -> Option<&Value> {
    named_presentation_value(presentation, BALLOT_IDENTITY_KEY)
}

/// The presentation's value for `key`, unless absent, null or blank.
pub(super) fn named_presentation_value<'a>(
    presentation: &'a Map<String, Value>,
    key: &str,
) -> Option<&'a Value> {
    match presentation.get(key)? {
        Value::Null => None,
        Value::String(text) if text.trim().is_empty() => None,
        named => Some(named),
    }
}

/// The identity mode an event gets when nothing names one.
///
/// A new configuration is pseudonymous, unless it needs what a pseudonym
/// cannot give (see [`needs_voter_id`]). An existing event keeps the mode its
/// base row names; one that names none predates the setting, and the platform
/// has always read that absence as `voter-id` (`BallotIdentity::default()`).
/// Identity is immutable, so the rebuild writes that mode out rather than
/// quietly changing it.
///
/// Applied last, after the event row, the base export and the
/// `election_event.*` parameters, so a mode any of them names wins. Absent,
/// null or blank names none. Not a template default, because the template
/// outranks the base and would rewrite a reopened event's mode.
///
/// A new configuration that ends up pseudonymous, whatever named the mode,
/// gets the settings the platform requires of one where they are unset (see
/// [`pseudonym_companions`]). An existing event's settings are its own and are
/// never filled in: the validator reports what a pseudonym lacks instead.
fn default_ballot_identity(
    event: &mut Map<String, Value>,
    origin: EventOrigin,
    elections: &Value,
) -> IdentityDefault {
    use crate::types::vote_privacy::BallotIdentity;
    let voter_id = needs_voter_id(event, elections);
    let presentation = event
        .entry("presentation".to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    if presentation.is_null() {
        *presentation = Value::Object(Map::new());
    }
    // Another shape is the validator's to report, not ours to replace.
    let Some(presentation) = presentation.as_object_mut() else {
        return IdentityDefault::Kept;
    };
    let new = origin == EventOrigin::New;
    let mut outcome = IdentityDefault::Kept;
    if named_ballot_identity(presentation).is_none() {
        let mode = match origin {
            EventOrigin::New if voter_id => json!(BallotIdentity::VoterId),
            EventOrigin::New => json!(BallotIdentity::Pseudonym),
            EventOrigin::Existing(Some(named)) => named,
            EventOrigin::Existing(None) => {
                outcome = IdentityDefault::LegacyVoterId;
                json!(BallotIdentity::VoterId)
            }
        };
        presentation.insert(BALLOT_IDENTITY_KEY.to_string(), mode);
    }
    if new
        && presentation.get(BALLOT_IDENTITY_KEY)
            == Some(&json!(BallotIdentity::Pseudonym))
    {
        pseudonym_companions(presentation);
    }
    outcome
}

/// What [`default_ballot_identity`] did, where the build should say so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IdentityDefault {
    /// A mode was named, or the default needs no notice.
    Kept,
    /// An existing event named none and was written out as voter-id.
    LegacyVoterId,
}

/// The screen-capture deterrents an event gets when nothing names them.
///
/// A new configuration gets all of them. An existing event keeps what its
/// base row names; one that names nothing predates the setting, and stays
/// without it, which the platform reads as disabled.
///
/// Applied after the event row, the base export and the `election_event.*`
/// parameters, so a value any of them names wins. Absent, null or blank names
/// none. Not a template default, because the template outranks the base and
/// would turn the deterrents on for a reopened event.
fn default_screen_capture_policy(
    event: &mut Map<String, Value>,
    origin: &EventOrigin,
) {
    if *origin != EventOrigin::New {
        return;
    }
    let presentation = event
        .entry("presentation".to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    if presentation.is_null() {
        *presentation = Value::Object(Map::new());
    }
    // Another shape is the validator's to report, not ours to replace.
    let Some(presentation) = presentation.as_object_mut() else {
        return;
    };
    let key = crate::ballot::SCREEN_CAPTURE_POLICY_KEY;
    if named_presentation_value(presentation, key).is_none() {
        presentation.insert(
            key.to_string(),
            json!(crate::ballot::ScreenCapturePolicy::WarnAndMask),
        );
    }
}

/// The annotation that turns on reconciliation with an external voter list.
const DATAFIX_ID_KEY: &str = "datafix:id";

/// Whether a new event needs ballots keyed by voter id.
///
/// The platform's own rules (windmill `services/vote_privacy.rs`):
/// reconciliation with an external voter list is keyed by voter id, and a
/// telephone vote cannot carry the voter signature a pseudonym requires, so
/// a pseudonymous event with the telephone channel on, for the event or any
/// of its elections, is never published.
fn needs_voter_id(event: &Map<String, Value>, elections: &Value) -> bool {
    let reconciled = event
        .get("annotations")
        .and_then(Value::as_object)
        .is_some_and(|annotations| annotations.contains_key(DATAFIX_ID_KEY));
    // `true` or `"true"`: windmill's own publication check reads the
    // channel as text (`voting_channels->>'telephone'='true'`).
    let telephone = |channels: Option<&Value>| match channels
        .and_then(|channels| channels.get("telephone"))
    {
        Some(Value::Bool(on)) => *on,
        Some(Value::String(text)) => text.trim() == "true",
        _ => false,
    };
    let elections = elections.as_array().map(Vec::as_slice).unwrap_or(&[]);
    reconciled
        || telephone(event.get("voting_channels"))
        || elections
            .iter()
            .any(|election| telephone(election.get("voting_channels")))
}

/// What the platform requires of a pseudonymous event, where unset.
///
/// Windmill refuses to publish or cast on a pseudonymous event without signed
/// ballot-box receipts and voter signatures (`require_signed_receipts`), so a
/// pseudonym without them would build an event nobody can vote in. A value
/// the author set is kept, even an incompatible one: `validate`'s
/// `check_ballot_identity` refuses that bundle, naming what is wrong, rather
/// than the build silently overriding the author.
fn pseudonym_companions(presentation: &mut Map<String, Value>) {
    presentation
        .entry("voter_signing_policy".to_string())
        .or_insert_with(|| json!("with-signature"));
    presentation
        .entry("network_data_policy".to_string())
        .or_insert_with(|| json!("do-not-store"));
    let receipts = presentation
        .entry("receipts".to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    if receipts.is_null() {
        *receipts = Value::Object(Map::new());
    }
    if let Some(receipts) = receipts.as_object_mut() {
        receipts
            .entry("policy".to_string())
            .or_insert_with(|| json!("signed-by-ballot-box"));
    }
}

fn lookup(table: &[(String, String)], key: &str) -> Option<String> {
    table
        .iter()
        .find(|(external_id, _)| external_id == key)
        .map(|(_, id)| id.clone())
}

/// A JSON value as the text a reference column means.
///
/// A number typed into an id column is an id, not a number: `1001` as an
/// `external_id` has to match `1001` written in a reference column, whichever way
/// each cell happened to be formatted.
fn value_as_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// A filesystem-safe name derived from the event's `external_id`.
///
/// Shared with the import door, which derives an *identifier* from the event's
/// name when the export carries none. Same rules and the same fallback, because
/// they are the same question asked twice: what is a safe short name for this.
pub(super) fn slugify(value: &str) -> String {
    let mut slug = String::with_capacity(value.len());
    for character in value.trim().chars() {
        if character.is_ascii_alphanumeric() {
            slug.extend(character.to_lowercase());
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let trimmed = slug.trim_matches('-');
    if trimmed.is_empty() {
        "election-event".to_string()
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
#[path = "build_tests.rs"]
mod build_tests;

/// Whether a report holds an error whose message contains `needle`.
#[cfg(test)]
pub(crate) fn has_error_saying(report: &Report, needle: &str) -> bool {
    report
        .errors()
        .any(|problem| problem.message.contains(needle))
}

impl std::fmt::Debug for BuildOptions {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("BuildOptions")
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CompanionSchedules {
    pub ert: JsonTable,
    pub ftl: JsonTable,
}

impl std::fmt::Debug for Bundle {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Bundle").finish_non_exhaustive()
    }
}
