// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The browser's view of this module.
//!
//! Everything here is a thin wrapper: the work happens in the same functions
//! `step-cli` and windmill call, and this only converts between them and
//! JavaScript. That is the whole point — a file that validates in a browser
//! imports on the server, because the same code decided both times.
//!
//! Five entry points, matching the questions a front end asks:
//!
//! * [`check_bundle`] — "would the platform accept this export?" Enough on its own
//!   for a page that only checks an existing file, and it needs no template engine
//!   or spreadsheet parser.
//! * [`build_from_workbook`] — "turn this spreadsheet into something importable."
//!   Returns the files to offer as downloads, or the problems to show instead.
//! * [`validate_plan_js`] — "is there anything wrong with this plan?", asked of a
//!   wizard's document rather than of a built bundle.
//! * [`compile_plan_js`] — "turn this plan into something importable." The same
//!   output shape as `build_from_workbook`, because a wizard and a spreadsheet
//!   produce the same thing.
//! * [`preview_ballot_js`] — "what will voters actually see?" The ballots the
//!   platform's own builder makes of the compiled entities, in the shape the
//!   Voting Portal already opens.
//!
//! The last three are gated on `election_config_archive` alone. Compiling a plan
//! needs the templates, the builder and the zip writer, but no spreadsheet
//! parser — so the wizard's package does not carry calamine.
//!
//! Nothing here touches a network or a filesystem, so a client's census never
//! leaves the browser. That is not a side effect of the design; it is the reason
//! for it.

use crate::election_config::census_csv;
use crate::election_config::fixtures;
use crate::election_config::problem::{Code, Problem, Report};
use crate::election_config::schema::ImportElectionEventSchema;
// Gated like the module itself: the four front ends build `wasmtest,
// default_features`, where only `checkBundle` and the census reader exist.
#[cfg(feature = "election_config_templates")]
use crate::election_config::sources::{self, Sources};
use crate::election_config::validate;
use serde::Serialize;
use wasm_bindgen::prelude::*;

// These exports also ship in the lightweight Admin Portal WASM build. They
// unwrap bytes only; they do not decide whether a signed delivery is trusted.
#[cfg(target_arch = "wasm32")]
use crate::election_config::encrypted_delivery as delivery_encryption;

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen(js_name = isEncryptedSignedDelivery)]
pub fn is_encrypted_signed_delivery_js(bytes: &[u8]) -> bool {
    delivery_encryption::is_encrypted_signed_delivery(bytes)
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen(js_name = encryptedSignedDeliveryFileLimit)]
pub fn encrypted_signed_delivery_file_limit_js() -> u32 {
    delivery_encryption::MAX_ENCRYPTED_SIGNED_DELIVERY_BYTES as u32
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen(js_name = encryptSignedDelivery)]
pub fn encrypt_signed_delivery_js(
    bytes: &[u8],
    password: &str,
) -> Result<Vec<u8>, JsError> {
    delivery_encryption::encrypt_signed_delivery(bytes, password)
        .map_err(|error| JsError::new(&error.to_string()))
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen(js_name = decryptSignedDelivery)]
pub fn decrypt_signed_delivery_js(
    bytes: &[u8],
    password: &str,
) -> Result<Vec<u8>, JsError> {
    delivery_encryption::decrypt_signed_delivery(bytes, password)
        .map_err(|error| JsError::new(&error.to_string()))
}

#[cfg(feature = "election_config_archive")]
use crate::election_config::render::TemplateSet;
#[cfg(feature = "election_config_xlsx")]
use crate::election_config::xlsx::read_xlsx;
#[cfg(feature = "election_config_xlsx")]
use crate::election_config::xlsx_password::{
    decrypt_workbook, workbook_encryption,
};
#[cfg(feature = "election_config_archive")]
use crate::election_config::{
    architect, archive, build, presets, preview, profile, BuildOptions,
};

#[wasm_bindgen(typescript_custom_section)]
const ITYPES: &'static str = r#"
export type Severity = "error" | "warning";

export interface Problem {
    severity: Severity;
    /** Stable identifier, safe to match on. Message wording is not. */
    code: string;
    /** Where: a bundle path, or a sheet and row for a source document. */
    path: string;
    message: string;
    external_id?: string;
    /**
     * Where in a source spreadsheet, structurally — so a screen can group by tab
     * and point at a cell rather than parsing `path` back apart. Absent for a
     * problem about a plan or a bundle, neither of which has a row 12.
     */
    at?: {sheet: string; row?: number; column?: string};
}

export interface Report {
    problems: Problem[];
}

/**
 * What `openConfiguration` made of the bytes it was given.
 *
 * `plan` is null when nothing could be read, and `report` says why — a report
 * rather than a thrown error, because a screen can group one by tab and point at
 * cells with it.
 */
export interface Opened {
    plan: unknown | null;
    report: Report;
    source?:
        | "delivery"
        | "plan"
        | "workbook"
        | "election-event"
        | "election-event-archive";
}

/** The verdict every caller of the validator must reach on a fixture. */
export interface Expect {
    errors: string[];
    warnings: string[];
}

/** A bundle with a known verdict, for a front end's own test suite. */
export interface FixtureCase {
    name: string;
    /** Why the case exists. Read this before changing what it expects. */
    why: string;
    bundle: unknown;
    expect: Expect;
}

/** One file to offer as a download. */
export interface Artifact {
    name: string;
    bytes: Uint8Array;
}

export interface BuildOutput {
    /** Empty when the build failed; check `report` first. */
    importable: Artifact[];
    /** Files that must NOT go inside the archive. */
    auxiliary: Artifact[];
    /**
     * The whole delivery: a zip that is *not* importable, holding one that is.
     *
     * `official_election_setup.zip` nested beside the reopenable plan and the files a
     * person needs. Only a plan build produces one.
     */
    delivery?: Artifact;

    /** The importable archive, ready to download. */
    archive?: Artifact;
    /** Everything found, errors and warnings together. */
    report: Report;
    /** Absent when the build failed. */
    event_external_id?: string;
}

/**
 * The ballots a plan's voters would be given.
 *
 * The same five keys, in the same shape, as the publication preview the platform
 * writes to its public bucket — so the Voting Portal itself can open this
 * document, and what it draws is not our idea of a ballot but its own.
 *
 * `ballot_styles` holds one entry per area and election, each of them the
 * `ballot_eml` a `ballot_style` row carries. Its type is `IBallotStyle` from
 * `@sequentech/ui-core`, which this package does not depend on, so it is left as
 * `unknown` rather than described a second time and allowed to drift.
 */
export interface BallotPreview {
    ballot_styles: unknown[];
    election_event: unknown;
    elections: unknown[];
    support_materials: unknown[];
    documents: unknown[];
}

export interface PreviewOutput {
    /** Absent when the plan could not be compiled; read `report`. */
    preview?: BallotPreview;
    /**
     * The areas those ballots belong to, named.
     *
     * Not inside `preview`, on purpose: a ballot style names its area by id and
     * that is exactly what the platform writes, so adding a key would stop the
     * document being the same file. This sits beside it because a picker
     * offering four uuids is not a choice anybody can make.
     */
    areas: Array<{id: string; name: string}>;
    /**
     * The elections those ballots belong to, named, for the same reason.
     *
     * A voter is handed one area's ballot for one election, so the preview shows
     * one of each — every election at once is a page nobody ever sees. An
     * election carries no `name` column; the platform keeps it under
     * `presentation.i18n.<lang>.name`, and this falls back to `external_id`,
     * which is a word the author typed.
     */
    elections: Array<{id: string; name: string}>;
    /** Everything found on the way, errors and warnings together. */
    report: Report;
}

/**
 * A census the host holds, read a batch at a time.
 *
 * The reason this is an interface and not an array: a census can be ten million
 * members, and handing that over as one value means holding it twice while the
 * boundary copies it. So the core pulls, and the rows are alive only for as long
 * as it takes to turn one batch into voters.
 *
 * `CensusCsvReader` implements it as it stands — deliberately. A CSV the browser
 * has already parsed should not be parsed again to be handed over.
 */
export interface CensusPull {
    /** The columns a row will have, in order. Answerable before any row. */
    columns(): string[];
    /** Back to the first row; one compile reads the census more than once. */
    rewind(): void;
    /** The next `size` rows, aligned to `columns()`. Empty when done. */
    nextBatch(size: number): string[][];
}

/**
 * What `compilePlan` and `previewBallot` accept beside the plan.
 *
 * Both fields are optional and both are new. Passing neither is what every caller
 * did until now and still means the same thing: the census and the files are read
 * off the plan itself.
 */
export interface CompileOptions {
    /** Where the voters come from, instead of `plan.voters`. */
    census?: CensusPull;
    /**
     * The bytes the plan's file names refer to — a logo, a candidate's
     * photograph, a support material. Keyed by the name the plan carries.
     */
    files?: Record<string, Uint8Array>;
}

/**
 * What the bytes handed to `openFile` turned out to be.
 *
 * `plan-archive` is the wizard's own save file. `delivery` is what a build hands
 * over. `plan` is a bare `blueprint.json`, which still opens and no longer gets
 * written.
 */
export type OpenedSource =
    | "delivery"
    | "plan"
    | "plan-archive"
    | "workbook"
    | "election-event"
    | "election-event-archive";
"#;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(typescript_type = "Report")]
    pub type IReport;

    #[wasm_bindgen(typescript_type = "BuildOutput")]
    pub type IBuildOutput;

    #[wasm_bindgen(typescript_type = "PreviewOutput")]
    pub type IPreviewOutput;
}

/// Check an existing export, the way the server would.
///
/// Takes the `export_election_event-<id>.json` document as text. Returns the same
/// [`Report`] the importer produces, so a page can show the problems before anyone
/// uploads anything.
#[wasm_bindgen(js_name = checkBundle)]
pub fn check_bundle(document: &str) -> Result<IReport, JsError> {
    let bundle: ImportElectionEventSchema = serde_json::from_str(document)
        .map_err(|error| {
            // A parse failure is itself a finding, but it is not a Report — the
            // caller has nothing to render a list from, so it is an exception.
            JsError::new(&format!(
                "this is not an election event export: {error}"
            ))
        })?;

    to_js(&validate(&bundle)).map(IReport::from)
}

/// The bundles a front end's own tests should agree with.
///
/// The same list the Rust tests run, handed over as data rather than reimplemented
/// in TypeScript. A front end asserting `checkBundle(case.bundle)` matches
/// `case.expect` is checking that the browser and the server reach the same verdict
/// — which is the only thing that makes one validator worth having. A suite written
/// separately would prove only that each side agrees with itself.
#[wasm_bindgen(js_name = fixtureCases)]
pub fn fixture_cases() -> Result<JsValue, JsError> {
    to_js(&fixtures::cases())
}

/// The authentication presets a front end can offer.
///
/// **The list comes from a profile, not from Rust.** A client's identity provider
/// is theirs, so the four Sequent ships are a default rather than a ceiling —
/// pass the profile document a build loaded and get that client's own flows;
/// pass nothing and get the shipped four out of `default_profile.json`.
///
/// Returned rather than duplicated in TypeScript, so a dropdown cannot list a
/// flow the platform cannot provision or miss one it can.
#[cfg(feature = "election_config_archive")]
#[wasm_bindgen(js_name = authPresets)]
pub fn auth_presets(profile: JsValue) -> Result<JsValue, JsError> {
    let listed = presets_for(profile)?;
    to_js(&listed)
}

/// The shipped profile, as the document a profile author would edit.
///
/// Handed over whole rather than as a list of presets: a build with no
/// `?profile=` is running *on* this profile, and a front end that fetched a
/// profile and a front end that did not should be holding the same kind of thing
/// afterwards. It is also what a profile author copies from — a default nobody
/// can read is a default nobody can override deliberately.
#[cfg(feature = "election_config_archive")]
#[wasm_bindgen(js_name = defaultProfile)]
pub fn default_profile() -> Result<JsValue, JsError> {
    let document: serde_json::Value = serde_json::from_str(
        profile::DEFAULT_PROFILE_JSON,
    )
    .map_err(|error| {
        JsError::new(&format!("the shipped profile could not be read: {error}"))
    })?;
    to_js(&document)
}

/// The presets a profile offers, shipped ones when it names none.
#[cfg(feature = "election_config_archive")]
fn presets_for(
    profile: JsValue,
) -> Result<Vec<crate::election_config::preset_doc::AuthPresetDoc>, JsError> {
    let named: Vec<crate::election_config::preset_doc::AuthPresetDoc> =
        if profile.is_undefined() || profile.is_null() {
            Vec::new()
        } else {
            let document: profile::ClientProfile =
                serde_wasm_bindgen::from_value(profile).map_err(|error| {
                    JsError::new(&format!(
                        "this is not a client profile: {error}"
                    ))
                })?;
            document.auth_presets
        };

    if !named.is_empty() {
        return Ok(named);
    }

    profile::default_profile()
        .map(|shipped| shipped.auth_presets)
        .map_err(|error| {
            JsError::new(&format!(
                "the shipped profile could not be read: {error}"
            ))
        })
}

/// Classify a picked workbook without opening, serialising or exposing values.
#[cfg(feature = "election_config_xlsx")]
#[wasm_bindgen(js_name = isOrdinaryWorkbook)]
pub fn is_ordinary_workbook(bytes: &[u8]) -> bool {
    crate::election_config::demo_credentials::is_ordinary_workbook(bytes)
}

/// How a picked file is protected: `"none"`, `"agile"`, `"standard"` or
/// `"unsupported"`. Reads the file's structure only, never the workbook, so it
/// is cheap to ask about every file before deciding whether to ask for a
/// password.
#[cfg(feature = "election_config_xlsx")]
#[wasm_bindgen(js_name = workbookEncryption)]
pub fn workbook_encryption_js(bytes: &[u8]) -> String {
    workbook_encryption(bytes).as_str().to_owned()
}

/// The `.xlsx` inside a workbook saved with a password; a file that is not
/// encrypted comes back unchanged.
///
/// Throws a `Problem` rather than an `Error`, so a page can tell a mistyped
/// password (`wrong_password`) from a file it cannot open
/// (`unsupported_encryption`, `unreadable`, `integrity_mismatch`). The password
/// is used for this call only, and is in nothing it returns or throws.
#[cfg(feature = "election_config_xlsx")]
#[wasm_bindgen(js_name = decryptWorkbook)]
pub fn decrypt_workbook_js(
    bytes: &[u8],
    password: &str,
) -> Result<Vec<u8>, JsValue> {
    decrypt_workbook(bytes, password).map_err(|error| {
        to_js(&error.problem()).unwrap_or_else(|failed| failed.into())
    })
}

/// Build an importable bundle from a workbook the user picked.
///
/// `workbook` is the bytes of an `.xlsx` — what a file input hands over. The
/// options are all optional: `tenantId`, `baseExport` (a parsed export document),
/// `slug`, `createdAt` and `authPreset`.
///
/// Returns the files to download and everything found. On failure the files are
/// empty and the report says why, rather than throwing: a list of problems is
/// something a page can render, and an exception is not.
#[cfg(all(
    feature = "election_config_xlsx",
    feature = "election_config_archive"
))]
#[wasm_bindgen(js_name = buildFromWorkbook)]
pub fn build_from_workbook(
    workbook: &[u8],
    options: JsValue,
) -> Result<IBuildOutput, JsError> {
    let options = build_options(options)?;

    let read = match read_xlsx(workbook) {
        Ok(read) => read,
        Err(problem) => return failed(problem).map(IBuildOutput::from),
    };

    to_js(&build_workbook_output(&read, &options)).map(IBuildOutput::from)
}

#[cfg(all(
    feature = "election_config_xlsx",
    feature = "election_config_archive"
))]
fn build_workbook_output(
    read: &crate::election_config::Workbook,
    options: &BuildOptions,
) -> Output {
    match build_workbook_layout(read, options) {
        Ok(built) => built.output(),
        Err(refused) => refused,
    }
}

/// A built workbook's layout, before it becomes an [`Output`], for a caller
/// that adds members to the delivery.
#[cfg(all(
    feature = "election_config_xlsx",
    feature = "election_config_archive"
))]
struct BuiltLayout {
    layout: archive::Layout,
    tenant_id: String,
    report: Report,
    event_external_id: String,
}

#[cfg(all(
    feature = "election_config_xlsx",
    feature = "election_config_archive"
))]
impl BuiltLayout {
    fn output(self) -> Output {
        let zipped = match archive::zip(&self.layout.importable) {
            Ok(bytes) => bytes,
            Err(problem) => return output_problem(problem),
        };
        Output {
            importable: self.layout.importable.iter().map(File::from).collect(),
            auxiliary: self.layout.auxiliary.iter().map(File::from).collect(),
            archive: Some(File {
                name: self.layout.archive_name,
                bytes: zipped,
            }),
            delivery: None,
            report: self.report,
            event_external_id: Some(self.event_external_id),
        }
    }
}

#[cfg(all(
    feature = "election_config_xlsx",
    feature = "election_config_archive"
))]
fn build_workbook_layout(
    read: &crate::election_config::Workbook,
    options: &BuildOptions,
) -> Result<BuiltLayout, Output> {
    let templates = match TemplateSet::builtin() {
        Ok(templates) => templates,
        Err(problem) => return Err(output_problem(problem)),
    };

    let built = build(read, &templates, options, &Sources::default());

    let bundle = match built {
        Ok(bundle) => bundle,
        Err(report) => return Err(Output::refused(report)),
    };

    // The same second pass `step-cli` makes: a document can be internally
    // consistent and still describe an event the platform would reject.
    let mut report = bundle.warnings.clone();
    match serde_json::from_value::<ImportElectionEventSchema>(
        bundle.export.clone(),
    ) {
        Ok(schema) => {
            for problem in validate(&schema).problems {
                report.push(problem);
            }
        }
        Err(error) => report.push(Problem::error(
            Code::InvalidValue,
            "bundle",
            format!(
                "the built bundle does not match the import schema, which is a \
                 bug in this tool rather than in the workbook: {error}"
            ),
        )),
    }

    if report.has_errors() {
        return Err(Output::refused(report));
    }

    Ok(BuiltLayout {
        layout: archive::layout(&bundle),
        tenant_id: bundle.tenant_id.clone(),
        report,
        event_external_id: bundle.event_external_id.clone(),
    })
}

#[cfg(all(
    feature = "election_config_xlsx",
    feature = "election_config_archive"
))]
fn output_problem(problem: Problem) -> Output {
    let mut report = Report::default();
    report.push(problem);
    Output::refused(report)
}

/// Versioned handshake for an opt-in browser converter loaded as static assets.
#[cfg(all(
    feature = "election_config_xlsx",
    feature = "election_config_archive"
))]
#[wasm_bindgen(js_name = historicalImportInfo)]
pub fn historical_import_info() -> Result<JsValue, JsError> {
    to_js(&serde_json::json!({
        "abiVersion": 1,
        "profile": crate::election_config::historical::PROFILE,
        "packageVersion": env!("CARGO_PKG_VERSION")
    }))
}

/// Build the reviewed legacy-seat-v1 profile locally, sharing the workbook build.
#[cfg(all(
    feature = "election_config_xlsx",
    feature = "election_config_archive"
))]
#[wasm_bindgen(js_name = buildFromHistorical)]
pub fn build_from_historical(
    sql: &[u8],
    // A full workbook, or a defaults workbook without an `Elections` sheet.
    workbook: &[u8],
    decisions: JsValue,
    options: JsValue,
    // Optional `{ tenantPackage?, requirements? }`. Given, the output also
    // carries the delivery and its coverage.
    package_request: JsValue,
    column_credentials: Option<JsValue>,
) -> Result<JsValue, JsError> {
    use crate::election_config::historical::{
        adapt_with_sql_column_credentials, HistoricalOptions, Summary,
    };
    use crate::election_config::package_contract::{Coverage, Requirements};
    use crate::election_config::tenant_package;
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct HistoricalOutput {
        summary: Summary,
        output: Output,
        /// Present when `package` asked for a delivery.
        #[serde(skip_serializing_if = "Option::is_none")]
        coverage: Option<Coverage>,
    }
    /// What the delivery adds to the converted event. Absent: the importable
    /// zip only, as before.
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields, rename_all = "camelCase")]
    struct PackageRequest {
        #[serde(default)]
        tenant_package: Option<serde_json::Value>,
        #[serde(default)]
        requirements: Requirements,
    }
    let decisions: HistoricalOptions =
        serde_wasm_bindgen::from_value(decisions)
            .map_err(|_| JsError::new("historical decisions are invalid"))?;
    let options = BuildOptions {
        census_contacts_at_enrollment: true,
        ..build_options(options)?
    };
    let request: Option<PackageRequest> =
        if package_request.is_undefined() || package_request.is_null() {
            None
        } else {
            Some(serde_wasm_bindgen::from_value(package_request).map_err(
                |error| JsError::new(&format!("bad package request: {error}")),
            )?)
        };
    let credentials = historical_sql_column_credentials(column_credentials)?;
    let adapted = match adapt_with_sql_column_credentials(
        sql,
        workbook,
        &decisions,
        credentials.as_ref(),
    ) {
        Ok(adapted) => adapted,
        Err(refused) => {
            return to_js(&HistoricalOutput {
                summary: refused.summary,
                output: Output::refused(refused.report),
                coverage: None,
            })
        }
    };
    let Some(request) = request else {
        return to_js(&HistoricalOutput {
            output: build_workbook_output(&adapted.workbook, &options),
            summary: adapted.summary,
            coverage: None,
        });
    };
    let refused = |summary: Summary, report: Report| HistoricalOutput {
        summary,
        output: Output::refused(report),
        coverage: None,
    };
    let package = match request
        .tenant_package
        .as_ref()
        .map(tenant_package::read)
        .transpose()
    {
        Ok(package) => package,
        Err(report) => return to_js(&refused(adapted.summary, report)),
    };
    let built = match build_workbook_layout(&adapted.workbook, &options) {
        Ok(built) => built,
        Err(output) => {
            return to_js(&HistoricalOutput {
                summary: adapted.summary,
                output,
                coverage: None,
            })
        }
    };
    let record = serde_json::to_value(&adapted.summary)
        .map(|summary| tenant_package::historical_record(&summary))
        .map_err(|_| JsError::new("cannot record the conversion summary"))?;
    let layout = built.layout.clone();
    let delivered = tenant_package::complete_delivery(
        layout,
        package.as_ref(),
        &built.tenant_id,
        Some(record),
        &request.requirements,
        census_expected(&decisions, &adapted.summary),
    );
    let (delivery, coverage) = match delivered {
        Ok(done) => done,
        Err(problem) => {
            return to_js(&refused(
                adapted.summary,
                Report::from_problem(problem),
            ))
        }
    };
    let mut output = built.output();
    output.delivery = Some(File::from(&delivery));
    to_js(&HistoricalOutput {
        summary: adapted.summary,
        output,
        coverage: Some(coverage),
    })
}

/// How many voters the delivery's census must hold: every preserved source
/// voter when the decisions preserve them, otherwise no census check.
#[cfg(all(
    feature = "election_config_xlsx",
    feature = "election_config_archive"
))]
fn census_expected(
    decisions: &crate::election_config::historical::HistoricalOptions,
    summary: &crate::election_config::historical::Summary,
) -> Option<usize> {
    use crate::election_config::historical::CensusPolicy;
    (decisions.census == CensusPolicy::PreserveSourceVoters)
        .then_some(summary.preserved_voters)
}

/// Every member of a delivery or signed package with the section that
/// applies it, and the `required` sections it lacks. Reads names and hashes
/// only; nothing is applied.
#[cfg(feature = "election_config_archive")]
#[wasm_bindgen(js_name = packageCoverage)]
pub fn package_coverage_js(
    bytes: &[u8],
    required: JsValue,
) -> Result<JsValue, JsError> {
    use crate::election_config::package_contract::{coverage, Requirements};
    let required: Requirements = if required.is_undefined()
        || required.is_null()
    {
        Requirements::default()
    } else {
        serde_wasm_bindgen::from_value(required)
            .map_err(|error| JsError::new(&format!("bad sections: {error}")))?
    };
    let members = crate::election_config::manifest::read_zip(bytes, "package")
        .and_then(|members| {
            crate::election_config::manifest::file_entries(&members)
        });
    match members {
        Ok(entries) => to_js(&coverage(&entries, &required)),
        Err(problem) => Err(JsError::new(&problem.to_string())),
    }
}

/// Check a plan, in the wizard's own vocabulary.
///
/// A trustee threshold no number of trustees can meet, a key ceremony after
/// voting opens, a contest electing more people than are standing. Different
/// questions from [`check_bundle`], which asks about a built bundle in the
/// bundle's vocabulary — both run, because a problem phrased as
/// `contests[2].winning_candidates_num` is no use to somebody looking at a
/// wizard, and a bundle-level problem has no wizard field to point at.
#[cfg(feature = "election_config_archive")]
#[wasm_bindgen(js_name = validatePlan)]
pub fn validate_plan_js(
    plan: JsValue,
    // Optional, and every existing caller passes nothing — which still means
    // "read them off the plan". The wizard validates on every keystroke, and this
    // is where a census that is no longer inside the plan has to arrive or the
    // duplicate usernames and the dangling areas stop being reported at all.
    options: JsValue,
) -> Result<IReport, JsError> {
    let plan = plan_from_js(plan)?;

    let derived;
    let sources = match sources_from(&options, &plan)? {
        Some(sources) => {
            derived = sources;
            &derived
        }
        None => {
            derived = sources::Sources::from_plan(&plan);
            &derived
        }
    };
    to_js(&architect::validate_plan(&plan, sources)).map(IReport::from)
}

/// A plan out of JavaScript, through the one reader that migrates it.
///
/// **Every entry point took `serde_wasm_bindgen::from_value` straight to a
/// `Blueprint`**, so `migrate_v1` and `migrate_v2` never ran on this side at all —
/// a version 2 plan reached `compilePlan` with its area *names* in the field the
/// builder reads as identifiers. Through a `serde_json::Value` rather than
/// directly, because that is what the migrations edit.
#[cfg(feature = "election_config_archive")]
fn plan_from_js(plan: JsValue) -> Result<architect::Blueprint, JsError> {
    let document: serde_json::Value = serde_wasm_bindgen::from_value(plan)
        .map_err(|error| {
            JsError::new(&format!("this is not an election plan: {error}"))
        })?;
    architect::read_plan_value(document)
        .map(|read| read.plan)
        .map_err(|problem| JsError::new(&problem.message))
}

// -- the census, pulled from JavaScript ----------------------------------------

/// A census the host holds, read a batch at a time.
///
/// Declared as an extern type rather than deserialised, because a census is not
/// data here — it is three methods, and the whole point is that the rows never
/// cross the boundary as one value. Ten million members reaching Rust as a JS array
/// is the thing this exists to prevent, and it is also, exactly, what
/// `serde_wasm_bindgen::from_value` would do with them.
///
/// The shape is [`CensusCsvReader`]'s own, which is not a coincidence: that class
/// already exists, the wizard's census store already speaks to it, and a CSV the
/// browser has parsed once should not be parsed again to be handed over. A
/// `CensusCsvReader` **is** a `CensusPull`.
#[cfg(feature = "election_config_archive")]
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(typescript_type = "CensusPull")]
    pub type CensusPull;

    /// The columns a row will have, in order. Answered before any row is read.
    #[wasm_bindgen(method, catch, js_name = columns)]
    fn columns(this: &CensusPull) -> Result<JsValue, JsValue>;

    /// Back to the first row. One compile reads the census more than once.
    #[wasm_bindgen(method, catch, js_name = rewind)]
    fn rewind(this: &CensusPull) -> Result<(), JsValue>;

    /// The next `size` rows as arrays of strings, aligned to `columns()`. An empty
    /// array means the census is done.
    #[wasm_bindgen(method, catch, js_name = nextBatch)]
    fn next_batch(this: &CensusPull, size: usize) -> Result<JsValue, JsValue>;

    /// The options object, reached for the two things serde cannot deserialise.
    #[wasm_bindgen(typescript_type = "CompileOptions")]
    pub type CompileOptions;

    #[wasm_bindgen(method, getter, js_name = census)]
    fn census(this: &CompileOptions) -> Option<CensusPull>;
}

/// A [`CensusPull`] as something the core can read.
#[cfg(feature = "election_config_archive")]
struct JsCensus {
    pull: CensusPull,
    shape: sources::RowShape,
    by_area_name: std::collections::BTreeMap<String, String>,
}

#[cfg(feature = "election_config_archive")]
impl JsCensus {
    /// **The columns are read here, once, and kept.**
    ///
    /// `CensusSource::columns` hands back a borrowed slice, so it cannot call into
    /// JavaScript; and it should not, because `build_realm::census_attributes` asks
    /// this question for every build and a round trip per call would be paid for
    /// nothing. Reading them at construction is also what makes the promise true —
    /// the column list is available before the first row.
    fn new(
        pull: CensusPull,
        by_area_name: std::collections::BTreeMap<String, String>,
    ) -> Result<Self, JsError> {
        let columns = pull.columns().map_err(|error| {
            JsError::new(&format!(
                "the census could not say what its columns are: {error:?}"
            ))
        })?;
        let columns: Vec<String> = serde_wasm_bindgen::from_value(columns)
            .map_err(|error| {
                JsError::new(&format!(
                    "a census column list is strings: {error}"
                ))
            })?;
        Ok(JsCensus {
            pull,
            shape: sources::RowShape::of(&columns),
            by_area_name,
        })
    }
}

#[cfg(feature = "election_config_archive")]
impl sources::CensusSource for JsCensus {
    fn columns(&self) -> &[String] {
        self.shape.columns()
    }

    fn rewind(&self) -> Result<(), String> {
        self.pull.rewind().map_err(|error| {
            format!("the census could not be reopened: {error:?}")
        })
    }

    fn next_batch(
        &self,
        size: usize,
    ) -> Result<Vec<architect::PlannedVoter>, String> {
        let batch = self.pull.next_batch(size).map_err(|error| {
            format!("the census could not be read past this point: {error:?}")
        })?;
        let rows: Vec<Vec<String>> = serde_wasm_bindgen::from_value(batch)
            .map_err(|error| {
                format!("a census batch is rows of strings: {error}")
            })?;
        Ok(rows
            .iter()
            .map(|row| self.shape.voter(row, &self.by_area_name))
            .collect())
    }
}

/// What the caller is handing over beside the plan, if anything.
///
/// **Additive on purpose.** A host that passes neither gets `None`, and
/// `compile_plan` then derives both from the plan's own fields exactly as before.
/// That is what lets this land before the browser half without a red window: beyond
/// builds against step's live tip, so a boundary that only grows is the only kind
/// that can be pushed first.
#[cfg(feature = "election_config_archive")]
fn sources_from(
    options: &JsValue,
    plan: &architect::Blueprint,
) -> Result<Option<sources::Sources>, JsError> {
    #[derive(serde::Deserialize, Default)]
    #[serde(default)]
    struct Carrying {
        /// Name to bytes. The plan names a file; this is the file.
        files: std::collections::BTreeMap<String, Vec<u8>>,
    }

    if !options.is_object() {
        return Ok(None);
    }

    // Reached through a getter rather than serde: a census is three methods, and
    // there is nothing here for `from_value` to deserialise.
    let census = options.unchecked_ref::<CompileOptions>().census();

    let carrying: Carrying = serde_wasm_bindgen::from_value(options.clone())
        .map_err(|error| JsError::new(&format!("bad options: {error}")))?;

    if census.is_none() && carrying.files.is_empty() {
        return Ok(None);
    }

    // A name is what a plan points at, so the areas have to be resolvable before a
    // row is read: a census that says `area_name` is matched back to the
    // `external_id` the plan keys by.
    let by_area_name = plan
        .areas
        .iter()
        .map(|area| (area.name.clone(), area.external_id.clone()))
        .collect();

    Ok(Some(sources::Sources {
        census: match census {
            Some(pull) => {
                Some(std::sync::Arc::new(JsCensus::new(pull, by_area_name)?))
            }
            None => None,
        },
        files: carrying
            .files
            .into_iter()
            .map(|(name, bytes)| (name, std::sync::Arc::from(bytes)))
            .collect(),
    }))
}

/// Compile a plan into the bundle and the files that travel beside it.
///
/// The same [`Output`] `buildFromWorkbook` returns, because a wizard and a
/// spreadsheet produce the same thing and a front end should not need two shapes
/// to hold it.
///
/// A bad plan comes back as a report with no files rather than as an exception:
/// a list of problems is something a page can render. An exception here means
/// the core itself failed, which is a different thing and belongs somewhere
/// else in the interface.
#[cfg(feature = "election_config_archive")]
#[wasm_bindgen(js_name = compilePlan)]
pub fn compile_plan_js(
    plan: JsValue,
    options: JsValue,
) -> Result<IBuildOutput, JsError> {
    let plan = plan_from_js(plan)?;

    // The profile travels *inside* options rather than as a third argument.
    // It was a third argument, and the browser passed two — so every profile
    // silently became `None`, `apply_profile` never ran, and not one locked
    // value reached a bundle. Nothing on either side complained, because a
    // missing positional at an FFI boundary is `undefined` and `undefined`
    // deserializes to `Option::None`. A named field cannot be dropped that way.
    let profile = profile_from(&options)?;
    let sources = sources_from(&options, &plan)?;
    let tenant = match tenant_package_from(&options)? {
        Ok(tenant) => tenant,
        Err(report) => {
            return to_js(&Output::refused(report)).map(IBuildOutput::from)
        }
    };
    let record = historical_record_from(&options)?;
    let options = build_options(options)?;

    let templates = match TemplateSet::builtin() {
        Ok(templates) => templates,
        Err(problem) => return failed(problem).map(IBuildOutput::from),
    };

    let compiled = match architect::compile_plan(architect::Compile {
        plan: &plan,
        templates: &templates,
        options: &options,
        profile: profile.as_ref(),
        sources: sources.as_ref(),
    }) {
        Ok(compiled) => compiled,
        Err(report) => {
            return to_js(&Output::refused(report)).map(IBuildOutput::from)
        }
    };

    let zipped = match archive::zip(&compiled.layout.importable) {
        Ok(bytes) => bytes,
        Err(problem) => return failed(problem).map(IBuildOutput::from),
    };

    // The tenant's sections go in the delivery only: the importable zip and
    // the auxiliary files above stay what the plan alone produced.
    let mut delivered = compiled.layout.clone();
    if let Some(tenant) = &tenant {
        if let Err(problem) =
            crate::election_config::tenant_package::add_profile_to_layout(
                &mut delivered,
                tenant,
                &compiled.bundle.tenant_id,
            )
        {
            return to_js(&Output::refused(Report::from_problem(problem)))
                .map(IBuildOutput::from);
        }
    }
    if let Some(record) = &record {
        delivered.auxiliary.push(
            crate::election_config::tenant_package::historical_record(record),
        );
    }

    to_js(&Output {
        importable: compiled.layout.importable.iter().map(File::from).collect(),
        auxiliary: compiled.layout.auxiliary.iter().map(File::from).collect(),
        archive: Some(File {
            name: compiled.layout.archive_name.clone(),
            bytes: zipped,
        }),
        delivery: match archive::delivery(&delivered) {
            Ok(artifact) => Some(File::from(&artifact)),
            // A delivery that cannot be written is a bug in this tool rather than a
            // problem with the plan, and the importable zip above is unaffected — so
            // the build still succeeds and the host falls back to it.
            Err(_) => None,
        },
        report: compiled.report,
        event_external_id: Some(compiled.bundle.event_external_id.clone()),
    })
    .map(IBuildOutput::from)
}

/// The tenant package a delivery profile adds to the plan's delivery, from
/// `options.tenantPackage`: the same document `buildFromHistorical` takes, so
/// a historical event edited in the wizard is delivered with the same tenant
/// sections as one downloaded from the review. The inner `Err` is a package
/// that does not read, said as the build's own refusal.
#[cfg(feature = "election_config_archive")]
fn tenant_package_from(
    options: &JsValue,
) -> Result<
    Result<
        Option<crate::election_config::tenant_package::TenantPackage>,
        Report,
    >,
    JsError,
> {
    #[derive(serde::Deserialize, Default)]
    #[serde(default, rename_all = "camelCase")]
    struct Carrying {
        tenant_package: Option<serde_json::Value>,
    }
    if !options.is_object() {
        return Ok(Ok(None));
    }
    let carrying: Carrying = serde_wasm_bindgen::from_value(options.clone())
        .map_err(|error| JsError::new(&format!("bad options: {error}")))?;
    Ok(carrying
        .tenant_package
        .as_ref()
        .map(crate::election_config::tenant_package::read)
        .transpose())
}

/// `options.historicalRecord`: the summary `openFromHistorical` returned for
/// the event this plan was opened from, recorded in the delivery as the
/// review's download records it.
#[cfg(feature = "election_config_archive")]
fn historical_record_from(
    options: &JsValue,
) -> Result<Option<serde_json::Value>, JsError> {
    #[derive(serde::Deserialize, Default)]
    #[serde(default, rename_all = "camelCase")]
    struct Carrying {
        historical_record: Option<serde_json::Value>,
    }
    if !options.is_object() {
        return Ok(None);
    }
    let carrying: Carrying = serde_wasm_bindgen::from_value(options.clone())
        .map_err(|error| JsError::new(&format!("bad options: {error}")))?;
    Ok(carrying
        .historical_record
        .filter(|record| !record.is_null()))
}

/// The ballots this plan's voters would be given.
///
/// Compiles the plan the way [`compile_plan_js`] does — profile applied,
/// validated, built — and then hands the resulting entities to the platform's own
/// ballot-style builder. So the preview is generated from the bytes that would be
/// imported, and nothing in this crate decides what a ballot contains.
///
/// No zip. A review screen asking "what will voters see?" does not need the
/// archive, and compressing one to answer would be a second of a delivery
/// engineer's time on every keystroke.
///
/// Like the other entry points, a plan that cannot be compiled comes back as a
/// report with no preview rather than as an exception.
#[cfg(feature = "election_config_archive")]
#[wasm_bindgen(js_name = previewBallot)]
pub fn preview_ballot_js(
    plan: JsValue,
    options: JsValue,
) -> Result<IPreviewOutput, JsError> {
    let plan = plan_from_js(plan)?;

    let profile = profile_from(&options)?;
    let demo_key = demo_public_key_from(&options)?;
    let sources = sources_from(&options, &plan)?;
    let options = build_options(options)?;

    let templates = match TemplateSet::builtin() {
        Ok(templates) => templates,
        Err(problem) => {
            return refused_preview(problem).map(IPreviewOutput::from)
        }
    };

    // The same call `compile_plan` makes, so a plan that previews is a plan that
    // compiles and vice versa. Anything else and the review screen would show a
    // ballot for a bundle that will not build.
    let compiled = match architect::compile_plan(architect::Compile {
        plan: &plan,
        templates: &templates,
        options: &options,
        profile: profile.as_ref(),
        sources: sources.as_ref(),
    }) {
        Ok(compiled) => compiled,
        Err(report) => {
            return to_js(&PreviewOutput {
                preview: None,
                areas: Vec::new(),
                elections: Vec::new(),
                report,
            })
            .map(IPreviewOutput::from)
        }
    };

    let settings = preview::PreviewOptions {
        demo_public_key: demo_key
            .unwrap_or_else(|| preview::NOT_A_KEY.to_string()),
    };

    match preview::preview_publication(&compiled.bundle, &settings) {
        Ok(document) => {
            // The schema the ballots were generated from, re-read only to put
            // names on the areas. It cannot fail here: `preview_publication`
            // just parsed the same value.
            // The schema is re-read once and both pickers are named from it.
            let schema: Option<_> =
                serde_json::from_value(compiled.bundle.export.clone()).ok();
            let areas = schema
                .as_ref()
                .map(|schema| document.areas(schema))
                .unwrap_or_default();
            let elections = schema
                .as_ref()
                .map(|schema| document.elections(schema))
                .unwrap_or_default();
            to_js(&PreviewOutput {
                preview: Some(document.to_document()),
                areas,
                elections,
                report: compiled.report,
            })
            .map(IPreviewOutput::from)
        }
        Err(mut report) => {
            for problem in compiled.report.problems {
                report.push(problem);
            }
            to_js(&PreviewOutput {
                preview: None,
                areas: Vec::new(),
                elections: Vec::new(),
                report,
            })
            .map(IPreviewOutput::from)
        }
    }
}

/// What a preview shows in place of the key no ceremony has produced yet.
///
/// Optional, and normally absent. It is here for the delivery engineer previewing
/// against a tenant whose ceremony *has* run, who wants the real thing rather
/// than a stand-in.
#[cfg(feature = "election_config_archive")]
fn demo_public_key_from(options: &JsValue) -> Result<Option<String>, JsError> {
    #[derive(serde::Deserialize, Default)]
    #[serde(default, rename_all = "camelCase")]
    struct Carrier {
        demo_public_key: Option<String>,
    }

    if options.is_undefined() || options.is_null() {
        return Ok(None);
    }
    let carrier: Carrier = serde_wasm_bindgen::from_value(options.clone())
        .map_err(|error| JsError::new(&format!("bad options: {error}")))?;
    Ok(carrier.demo_public_key)
}

/// One problem, as a preview with nothing in it.
#[cfg(feature = "election_config_archive")]
fn refused_preview(problem: Problem) -> Result<JsValue, JsError> {
    let mut report = Report::default();
    report.push(problem);
    to_js(&PreviewOutput {
        preview: None,
        areas: Vec::new(),
        elections: Vec::new(),
        report,
    })
}

#[cfg(feature = "election_config_archive")]
#[derive(Serialize)]
struct PreviewOutput {
    #[serde(skip_serializing_if = "Option::is_none")]
    preview: Option<serde_json::Value>,
    areas: Vec<preview::PreviewArea>,
    elections: Vec<preview::PreviewArea>,
    report: Report,
}

/// The client profile out of the options object, if it carries one.
///
/// Returns an error rather than a report: a malformed profile is a broken
/// deployment, not a plan somebody can fix by editing their answers, and
/// swallowing it into the build report is how it goes unnoticed.
#[cfg(feature = "election_config_archive")]
fn profile_from(
    options: &JsValue,
) -> Result<Option<profile::Profile>, JsError> {
    #[derive(serde::Deserialize, Default)]
    #[serde(default)]
    struct Carrying {
        profile: Option<profile::ClientProfile>,
    }

    if options.is_undefined() || options.is_null() {
        return Ok(None);
    }

    let carrying: Carrying = serde_wasm_bindgen::from_value(options.clone())
        .map_err(|error| JsError::new(&format!("bad options: {error}")))?;

    let Some(document) = carrying.profile else {
        return Ok(None);
    };

    profile::Profile::read(&document)
        .map(Some)
        .map_err(|report| {
            JsError::new(&format!(
                "this client profile cannot be used:\n{report}"
            ))
        })
}

/// Read a client profile, or none.
///
/// A malformed profile comes back as a report rather than an exception, for the
/// same reason a malformed plan does: it is a document somebody wrote, and its
/// problems are a list a page can render.
#[cfg(feature = "election_config_archive")]
fn read_profile(profile: JsValue) -> Result<Option<profile::Profile>, Report> {
    if profile.is_undefined() || profile.is_null() {
        return Ok(None);
    }

    let document: profile::ClientProfile =
        serde_wasm_bindgen::from_value(profile).map_err(|error| {
            let mut report = Report::default();
            report.push(Problem::error(
                Code::InvalidValue,
                "profile",
                format!("this is not a client profile: {error}"),
            ));
            report
        })?;

    profile::Profile::read(&document).map(Some)
}

/// The plan inside a delivery zip, so `Import Configuration` can open what a client kept.
///
/// A client keeps the whole delivery, not the `blueprint.json` inside it — so the wizard
/// has to open the zip rather than asking somebody to unzip it and pick the right file out
/// of eight, one of which can carry administrator passwords.
///
/// Returns the plan as a `JsValue`, already parsed, because the host's next move is to put
/// it into wizard state. A zip with no plan in it comes back as an error naming what the
/// zip *did* contain, which is the difference between fixing it and guessing.
#[cfg(feature = "election_config_archive")]
#[wasm_bindgen(js_name = planInDelivery)]
pub fn plan_in_delivery_js(bytes: &[u8]) -> Result<JsValue, JsError> {
    let plan = archive::plan_in_delivery(bytes)
        .map_err(|problem| JsError::new(&problem.message))?;

    let value: serde_json::Value =
        serde_json::from_slice(&plan).map_err(|error| {
            JsError::new(&format!(
                "the plan inside this configuration is not readable: {error}"
            ))
        })?;

    architect::read_plan_value(value.clone())
        .map_err(|_| JsError::new("the plan is invalid or contains administrator or trustee credentials"))?;
    to_js_plan(&value)
}

/// Every report type and the formats it can be generated in, the first being
/// its default, so the Reports step offers only what the platform renders.
#[wasm_bindgen(js_name = reportCatalog)]
pub fn report_catalog() -> Result<JsValue, JsError> {
    use crate::election_config::report::ReportType;

    #[derive(Serialize)]
    struct Entry {
        report_type: String,
        formats: Vec<crate::election_config::report::ReportFormat>,
    }
    to_js(
        &ReportType::ALL
            .iter()
            .map(|report_type| Entry {
                report_type: report_type.to_string(),
                formats: report_type.formats().to_vec(),
            })
            .collect::<Vec<_>>(),
    )
}

/// What a signed configuration package is checked against.
#[cfg(feature = "election_config_signing")]
#[derive(serde::Deserialize)]
struct PackageTrustInput {
    package_roots: String,
    staff_roots: String,
    #[serde(default)]
    revocation_lists: Vec<String>,
    required_approvals: u16,
    #[serde(default)]
    last: Option<crate::election_config::package_verify::LastImport>,
    /// Format 2: the installation's signing policy JSON
    /// (`InstalledSigning`). When present, the package is checked against
    /// it for its tenant, exactly as the importer will.
    #[serde(default)]
    installed_signing: Option<String>,
}

/// The outcome of checking a package: the problems, and when there are none,
/// what was checked.
#[cfg(feature = "election_config_signing")]
#[derive(Serialize)]
struct PackageCheck {
    report: Report,
    manifest: Option<crate::election_config::manifest::Manifest>,
    manifest_sha256: Option<String>,
    signer: Option<crate::election_config::package_verify::CertificateIdentity>,
    approvers: Vec<crate::election_config::package_verify::CertificateIdentity>,
    freshness: Option<crate::election_config::package_verify::Freshness>,
    /// Format 2: the enrolled IDs of the final signer and the approvers.
    #[serde(default)]
    signer_id: Option<String>,
    #[serde(default)]
    approver_ids: Vec<String>,
}

#[cfg(feature = "election_config_signing")]
#[wasm_bindgen]
extern "C" {
    /// The browser's clock, in milliseconds since 1970.
    #[wasm_bindgen(js_namespace = Date, js_name = now)]
    fn browser_now() -> f64;
}

/// Checks a signed configuration package before `Import Configuration`
/// reads anything in it: the same checks windmill runs at import, at the
/// browser's own time.
///
/// A package that fails comes back as a report with no manifest, not as an
/// exception, so the screen can name each problem.
#[cfg(feature = "election_config_signing")]
#[wasm_bindgen(js_name = verifyConfigurationPackage)]
pub fn verify_configuration_package_js(
    bytes: &[u8],
    trust: JsValue,
) -> Result<JsValue, JsError> {
    use crate::election_config::package_verify::{
        freshness, verify_package_at, PackageTrust,
    };

    let now = chrono::DateTime::from_timestamp_millis(browser_now() as i64)
        .ok_or_else(|| JsError::new("the browser's clock can't be read"))?;
    let input: PackageTrustInput = serde_wasm_bindgen::from_value(trust)
        .map_err(|error| JsError::new(&format!("unreadable trust: {error}")))?;
    let refused = |report: Report| PackageCheck {
        report,
        manifest: None,
        manifest_sha256: None,
        signer: None,
        approvers: Vec::new(),
        freshness: None,
        signer_id: None,
        approver_ids: Vec::new(),
    };

    let trust = match &input.installed_signing {
        Some(json) => {
            match crate::election_config::standalone_signing::InstalledSigning::read(json) {
                Ok(installed) => installed
                    .signing
                    .trust_for(&installed.tenant_id, Vec::new()),
                Err(report) => return to_js(&refused(report)),
            }
        }
        None => PackageTrust::from_pem(
            &input.package_roots,
            &input.staff_roots,
            &input.revocation_lists,
            input.required_approvals,
        ),
    };
    let trust = match trust {
        Ok(trust) => trust,
        Err(problem) => return to_js(&refused(Report::from_problem(problem))),
    };
    let verified = match verify_package_at(bytes, &trust, now) {
        Ok(verified) => verified,
        Err(report) => return to_js(&refused(report)),
    };
    let fresh = match freshness(&verified, input.last.as_ref()) {
        Ok(fresh) => fresh,
        Err(problem) => return to_js(&refused(Report::from_problem(problem))),
    };
    to_js(&PackageCheck {
        report: Report::default(),
        manifest_sha256: Some(verified.manifest_sha256),
        manifest: Some(verified.manifest),
        signer: Some(verified.signer),
        approvers: verified.approvers,
        freshness: Some(fresh),
        signer_id: verified.signer_id,
        approver_ids: verified.approver_ids,
    })
}

/// A delivery zip, a plan `.json` or a workbook `.xlsx` — whichever this is.
///
/// One call for all three, because telling them apart cannot be done outside Rust:
/// an `.xlsx` has the same `PK` magic as a delivery, so a host sniffing bytes hands
/// a spreadsheet to the delivery reader and gets "no plan in this zip" about a
/// perfectly good workbook. Opening the archive and looking inside is the archive
/// reader's job.
///
/// **A bad file comes back as a report rather than as an exception**, which is the
/// rule the rest of this module follows and the reason it matters here: a report is
/// something a screen can group by tab and point at cells with, and an exception is
/// a string. `plan` is `null` when nothing could be read.
#[cfg(all(
    feature = "election_config_xlsx",
    feature = "election_config_archive"
))]
#[wasm_bindgen(js_name = openConfiguration)]
pub fn open_configuration(
    bytes: &[u8],
    // The file's own name, for the one refusal that cannot be read out of the
    // bytes: an encrypted `.ezip` is AES-CBC from its first byte, so it has no
    // zip magic and no valid UTF-8, and without the name it comes back as
    // "neither a .zip, an .xlsx, nor text". Optional, so every existing caller
    // keeps working and a renamed file still opens as whatever it is.
    name: Option<String>,
) -> Result<JsValue, JsError> {
    #[derive(serde::Serialize)]
    struct Answer {
        plan: Option<serde_json::Value>,
        report: Report,
        source: Option<crate::election_config::open::Source>,
    }

    let answer = match crate::election_config::open::open_named(
        bytes,
        name.as_deref(),
    ) {
        Ok(opened) => Answer {
            plan: Some(serde_json::to_value(&opened.plan).map_err(
                |error| {
                    JsError::new(&format!(
                        "this plan could not be read: {error}"
                    ))
                },
            )?),
            report: opened.report,
            source: Some(opened.source),
        },
        Err(report) => Answer {
            plan: None,
            report,
            source: None,
        },
    };

    to_js_plan(&answer)
}

// -- opening, with what travelled beside the plan ------------------------------

/// A census the core holds, handed out under the interface it takes in.
///
/// **The same three methods as `CensusPull`, pointing the other way.** A host that
/// opens a save file gets one of these and can pass it straight back to
/// `compilePlan` as `options.census`, so ten million members are read from the zip,
/// counted, and written into a bundle without ever being a JavaScript value.
///
/// `CensusCsvReader` is the same shape and stays, because a dropped CSV has no
/// `Opened` to come from. The two are interchangeable wherever a `CensusPull` is
/// wanted, which is the whole reason the interface was written before either.
#[cfg(all(
    feature = "election_config_xlsx",
    feature = "election_config_archive"
))]
#[wasm_bindgen(js_name = CensusHandle)]
pub struct CensusHandle {
    inner: std::sync::Arc<dyn sources::CensusSource>,
}

#[cfg(all(
    feature = "election_config_xlsx",
    feature = "election_config_archive"
))]
#[wasm_bindgen(js_class = CensusHandle)]
impl CensusHandle {
    /// The columns a row will have, in order.
    #[wasm_bindgen(js_name = columns)]
    pub fn columns(&self) -> Result<JsValue, JsError> {
        serde_wasm_bindgen::to_value(self.inner.columns())
            .map_err(JsError::from)
    }

    /// Back to the first row.
    #[wasm_bindgen(js_name = rewind)]
    pub fn rewind(&self) -> Result<(), JsError> {
        self.inner.rewind().map_err(|why| JsError::new(&why))
    }

    /// The next `size` rows as arrays of strings, aligned to `columns()`.
    #[wasm_bindgen(js_name = nextBatch)]
    pub fn next_batch(&self, size: usize) -> Result<JsValue, JsError> {
        let batch = self
            .inner
            .next_batch(size)
            .map_err(|why| JsError::new(&why))?;
        let columns = self.inner.columns();
        let rows: Vec<Vec<&str>> = batch
            .iter()
            .map(|voter| {
                columns
                    .iter()
                    .map(|column| sources::cell_of(voter, column))
                    .collect()
            })
            .collect();
        serde_wasm_bindgen::to_value(&rows).map_err(JsError::from)
    }
}

/// What `openFile` made of the bytes.
///
/// A struct rather than a plain object because two of its members must not be
/// serialised: the census is a handle, and the files are bytes a host wants as
/// `Uint8Array`s rather than as arrays of numbers.
#[cfg(all(
    feature = "election_config_xlsx",
    feature = "election_config_archive"
))]
#[wasm_bindgen(js_name = OpenedConfiguration)]
pub struct OpenedConfiguration {
    plan: Option<serde_json::Value>,
    report: Report,
    source: Option<crate::election_config::open::Source>,
    sources: Option<sources::Sources>,
    /// A historical conversion's summary, the delivery's record of it.
    record: Option<serde_json::Value>,
}

#[cfg(all(
    feature = "election_config_xlsx",
    feature = "election_config_archive"
))]
#[wasm_bindgen(js_class = OpenedConfiguration)]
impl OpenedConfiguration {
    /// The plan, or `null` when nothing could be read. Read `report` then.
    #[wasm_bindgen(js_name = plan)]
    pub fn plan(&self) -> Result<JsValue, JsError> {
        to_js_plan(&self.plan)
    }

    /// Everything found on the way, errors and warnings together.
    #[wasm_bindgen(js_name = report)]
    pub fn report(&self) -> Result<JsValue, JsError> {
        to_js(&self.report)
    }

    /// What the bytes turned out to be: `delivery`, `plan-archive`, `workbook`…
    #[wasm_bindgen(js_name = source)]
    pub fn source(&self) -> Result<JsValue, JsError> {
        to_js(&self.source)
    }

    /// A historical conversion's summary (source digests, counts and
    /// decisions), or `undefined`. `compilePlan` takes it back as
    /// `historicalRecord`, so the wizard's delivery keeps the record the
    /// review's download carries.
    #[wasm_bindgen(js_name = record)]
    pub fn record(&self) -> Result<JsValue, JsError> {
        to_js(&self.record)
    }

    /// The census that travelled with it, if one did.
    ///
    /// **Taken, not borrowed.** A handle owns its cursor, and two of them over one
    /// census would each think they were at the start. Calling this twice returns
    /// `undefined` the second time rather than a second reader of the same rows.
    #[wasm_bindgen(js_name = takeCensus)]
    pub fn take_census(&mut self) -> Option<CensusHandle> {
        self.sources
            .as_mut()
            .and_then(|sources| sources.census.take())
            .map(|inner| CensusHandle { inner })
    }

    /// The bytes the plan's file names point at, as `Record<string, Uint8Array>`.
    ///
    /// Serialised in one go, unlike the census, because these are a logo and some
    /// photographs — kilobytes each, and a host wants them as values to put in
    /// state rather than as a stream to pull.
    #[wasm_bindgen(js_name = files)]
    pub fn files(&self) -> Result<JsValue, JsError> {
        let files: std::collections::BTreeMap<&str, &[u8]> = self
            .sources
            .as_ref()
            .map(|sources| {
                sources
                    .files
                    .iter()
                    .map(|(name, bytes)| (name.as_str(), bytes.as_ref()))
                    .collect()
            })
            .unwrap_or_default();
        serde_wasm_bindgen::to_value(&files).map_err(JsError::from)
    }
}

/// Open a delivery, a save file, a plan, a workbook or an event export.
///
/// The successor to [`open_configuration`], which stays for now because beyond's
/// CI builds this crate's live tip and a boundary that only grows is the only kind
/// that can be pushed first. The difference is everything the older one had no
/// place for: a save file's census and the files it carries.
#[cfg(all(
    feature = "election_config_xlsx",
    feature = "election_config_archive"
))]
#[wasm_bindgen(js_name = openFile)]
pub fn open_file(
    bytes: &[u8],
    name: Option<String>,
) -> Result<OpenedConfiguration, JsError> {
    Ok(
        match crate::election_config::open::open_named(bytes, name.as_deref()) {
            Ok(opened) => OpenedConfiguration {
                plan: Some(serde_json::to_value(&opened.plan).map_err(
                    |error| {
                        JsError::new(&format!(
                            "this plan could not be read: {error}"
                        ))
                    },
                )?),
                report: opened.report,
                source: Some(opened.source),
                sources: Some(opened.sources),
                record: None,
            },
            Err(report) => OpenedConfiguration {
                plan: None,
                report,
                source: None,
                sources: None,
                record: None,
            },
        },
    )
}

/// A historical source, converted and opened in the wizard rather than built.
///
#[cfg(all(
    feature = "election_config_xlsx",
    feature = "election_config_archive"
))]
fn historical_sql_column_credentials(
    value: Option<JsValue>,
) -> Result<
    Option<crate::election_config::historical::SqlColumnCredentials>,
    JsError,
> {
    value
        .map(serde_wasm_bindgen::from_value)
        .transpose()
        .map_err(|_| {
            JsError::new("historical SQL column credentials are invalid")
        })
}

/// The same conversion `buildFromHistorical` runs, read back as a plan the way
/// a dropped workbook is, so every screen can review and change it before the
/// wizard builds the delivery. A refused conversion answers like an unreadable
/// file: no plan, and the report says why.
#[cfg(all(
    feature = "election_config_xlsx",
    feature = "election_config_archive"
))]
#[wasm_bindgen(js_name = openFromHistorical)]
pub fn open_from_historical(
    sql: &[u8],
    workbook: &[u8],
    decisions: JsValue,
    column_credentials: Option<JsValue>,
) -> Result<OpenedConfiguration, JsError> {
    use crate::election_config::historical::{
        adapt_with_sql_column_credentials, HistoricalOptions,
    };
    use crate::election_config::plan_from_workbook::plan_from_workbook;
    let decisions: HistoricalOptions =
        serde_wasm_bindgen::from_value(decisions)
            .map_err(|_| JsError::new("historical decisions are invalid"))?;
    let refused = |report: Report| OpenedConfiguration {
        plan: None,
        report,
        source: None,
        sources: None,
        record: None,
    };
    let credentials = historical_sql_column_credentials(column_credentials)?;
    let adapted = match adapt_with_sql_column_credentials(
        sql,
        workbook,
        &decisions,
        credentials.as_ref(),
    ) {
        Ok(adapted) => adapted,
        Err(refusal) => return Ok(refused(refusal.report)),
    };
    let mut read = match plan_from_workbook(&adapted.workbook) {
        Ok(read) => read,
        Err(report) => return Ok(refused(report)),
    };
    // A profile that always rehearses (COMELEC) makes the ERT event from its
    // decision, never from the Voters `ert` column.
    if decisions.ert_test_elections {
        read.plan.companion_events =
            read.plan.companion_events.with_rehearsal();
    }
    Ok(OpenedConfiguration {
        plan: Some(serde_json::to_value(&read.plan).map_err(|error| {
            JsError::new(&format!("this plan could not be read: {error}"))
        })?),
        report: read.report,
        source: Some(crate::election_config::open::Source::Workbook),
        sources: Some(read.sources),
        record: Some(serde_json::to_value(&adapted.summary).map_err(|_| {
            JsError::new("cannot record the conversion summary")
        })?),
    })
}

/// The zip the wizard hands over when somebody saves.
///
/// **Never a bare `blueprint.json`.** A plan on its own is a plan with the members'
/// names and the candidates' photographs missing, so what comes back is always an
/// archive: the plan, its census and the files it names.
#[cfg(all(
    feature = "election_config_xlsx",
    feature = "election_config_archive"
))]
#[wasm_bindgen(js_name = saveFile)]
pub fn save_file_js(
    plan: JsValue,
    options: JsValue,
) -> Result<JsValue, JsError> {
    let plan = plan_from_js(plan)?;

    let derived;
    let sources = match sources_from(&options, &plan)? {
        Some(sources) => {
            derived = sources;
            &derived
        }
        None => {
            derived = sources::Sources::from_plan(&plan);
            &derived
        }
    };

    let artifact = archive::save_file(&plan, sources)
        .map_err(|problem| JsError::new(&problem.message))?;
    to_js(&File::from(&artifact))
}

/// What a profile hides, so the wizard knows what not to draw.
///
/// Rust decides which *paths*, because that is a statement about the plan.
/// Which screens that empties is a question about screens, and belongs to
/// whoever draws them.
/// A plan with the profile's own values already in it.
///
/// The wizard could not do this, and the hole was visible: a delivery engineer
/// fixes "SMART Elections" as the event name, opens the client's link, and the
/// field is empty. The value was real — `apply_profile` runs inside
/// `compile_plan`, so the *built* archive had it — but nothing put it on the
/// screen, so the client saw a blank box above an error telling them to fill it
/// in.
///
/// Exposed rather than reimplemented in TypeScript. The rules are not obvious —
/// a **fixed** path (locked or hidden) is written unconditionally, while any
/// other default is written only where the plan says nothing, so seeding cannot
/// overwrite an answer somebody already gave — and a second copy of that in
/// another language is a second opinion about what a profile means.
/// Start a new plan from a profile: its `seeds`, then everything
/// `applyProfile` does. For a plan started from nothing only; a plan that was
/// opened or handed in goes through `applyProfile`, which never writes a seed.
#[cfg(feature = "election_config_archive")]
#[wasm_bindgen(js_name = seedNewPlan)]
pub fn seed_new_plan_js(
    plan: JsValue,
    profile: JsValue,
) -> Result<JsValue, JsError> {
    let plan = plan_from_js(plan)?;
    let document: profile::ClientProfile =
        serde_wasm_bindgen::from_value(profile)
            .map_err(|error| JsError::new(&format!("bad profile: {error}")))?;
    let first = |report: Report| {
        report
            .problems
            .first()
            .map(|problem| problem.message.clone())
            .unwrap_or_default()
    };
    let read = profile::Profile::read(&document).map_err(|report| {
        JsError::new(&format!("this profile cannot be read: {}", first(report)))
    })?;
    let seeded = profile::seed_new_plan(&plan, &read).map_err(|report| {
        JsError::new(&format!(
            "this profile cannot seed a plan: {}",
            first(report)
        ))
    })?;
    seeded
        .serialize(&serde_wasm_bindgen::Serializer::json_compatible())
        .map_err(|error| JsError::new(&format!("cannot hand back: {error}")))
}

#[cfg(feature = "election_config_archive")]
#[wasm_bindgen(js_name = applyProfile)]
pub fn apply_profile_js(
    plan: JsValue,
    profile: JsValue,
) -> Result<JsValue, JsError> {
    let plan = plan_from_js(plan)?;
    let document: profile::ClientProfile =
        serde_wasm_bindgen::from_value(profile)
            .map_err(|error| JsError::new(&format!("bad profile: {error}")))?;
    let read = profile::Profile::read(&document).map_err(|report| {
        JsError::new(&format!(
            "this profile cannot be read: {}",
            report
                .problems
                .first()
                .map(|problem| problem.message.clone())
                .unwrap_or_default()
        ))
    })?;
    let seeded = profile::apply_profile(&plan, &read).map_err(|report| {
        JsError::new(&format!(
            "this profile cannot be applied: {}",
            report
                .problems
                .first()
                .map(|problem| problem.message.clone())
                .unwrap_or_default()
        ))
    })?;
    // `Serializer::json_compatible`, like every other export here: the default
    // renders a map as a `Map`, and a front end reads properties.
    seeded
        .serialize(&serde_wasm_bindgen::Serializer::json_compatible())
        .map_err(|error| JsError::new(&format!("cannot hand back: {error}")))
}

#[cfg(feature = "election_config_archive")]
#[wasm_bindgen(js_name = readProfile)]
pub fn read_profile_js(profile: JsValue) -> Result<JsValue, JsError> {
    #[derive(Serialize)]
    struct Read {
        id: String,
        display_name: Option<String>,
        hidden: Vec<String>,
        locked: Vec<String>,
        /// Handed over so a front end can mark a field, even though enforcing
        /// it is Rust's job — a required field with no asterisk is a form
        /// somebody fills in twice.
        required: Vec<String>,
        /// The ballot-rule sets this client is offered, already checked against
        /// the real value space. A front end renders these as buttons without
        /// having to know what a policy is, which is what stops one offering a
        /// behaviour no importer accepts.
        presets: Vec<profile::NamedPreset>,
        /// Whether ours are offered alongside.
        only_our_presets: bool,
        /// Whether the ballot preview starts without the portal's chrome. A
        /// preference about the wizard rather than about the election, which is
        /// why it travels here and not through `defaults`.
        preview_slim: bool,
        /// What a new plan's signing configuration starts as under this
        /// profile (its `seeds`, applied to a blank plan exactly as
        /// `seedNewPlan` applies them). Empty when the profile seeds none.
        /// The wizard offers it as an explicit "apply the profile's policy"
        /// on a plan that was opened rather than started, never silently.
        seeded_signing: crate::election_config::signing_sheet::PlannedSigning,
        warnings: Report,
    }

    let document: profile::ClientProfile =
        serde_wasm_bindgen::from_value(profile).map_err(|error| {
            JsError::new(&format!("this is not a client profile: {error}"))
        })?;

    match profile::Profile::read(&document) {
        Ok(read) => to_js_plan(&Read {
            id: read.id.clone(),
            display_name: read.display_name.clone(),
            hidden: read
                .hidden_paths()
                .into_iter()
                .map(str::to_string)
                .collect(),
            presets: read.presets.clone(),
            only_our_presets: read.only_our_presets,
            preview_slim: read.preview_slim,
            seeded_signing: profile::seed_new_plan(
                &crate::election_config::architect::Blueprint::default(),
                &read,
            )
            .map(|plan| plan.signing)
            .unwrap_or_default(),
            locked: read
                .locked_paths()
                .into_iter()
                .map(str::to_string)
                .collect(),
            required: read
                .required_paths()
                .into_iter()
                .map(str::to_string)
                .collect(),
            warnings: read.warnings.clone(),
        }),
        // An error, not a `Report` returned as success. The caller casts this
        // result to a profile; handing back `{problems: [...]}` produced
        // `profile.hidden` undefined and a blank page, with the very problems
        // Rust took care to produce thrown away.
        Err(report) => Err(JsError::new(&format!(
            "this client profile cannot be used:\n{report}"
        ))),
    }
}

/// The ballot-behaviour values a picker may offer.
///
/// Returned rather than duplicated in TypeScript, for the same reason
/// [`auth_presets`] is: a dropdown cannot list a value the platform does not
/// have, and cannot miss one it does. `labels` is the namespace the Admin
/// Portal's translations are keyed by, so a front end labels a value without a
/// second table of its own.
///
/// This is the third place the value space appears — `ContestPresentation.ts`
/// and `contest.hbs` being the others — and handing it over as data is what
/// stops a fourth.
#[cfg(feature = "election_config_archive")]
#[wasm_bindgen(js_name = policyCatalog)]
pub fn policy_catalog() -> Result<JsValue, JsError> {
    use crate::election_config::policy::{
        BlankVote, CandidatesOrder, DuplicatedRank, InvalidVote, OverVote,
        Policies, PolicyValue, PreferenceGaps, UnderVote,
    };
    use crate::types::ceremonies::CeremoniesPolicy;
    use strum::IntoEnumIterator;

    #[derive(Serialize)]
    struct Kind {
        /// The plan field this sets, e.g. `over_vote`.
        field: &'static str,
        /// The bundle column it becomes.
        column: &'static str,
        /// The Admin Portal translation namespace.
        labels: &'static str,
        /// Every value, most permissive first.
        values: Vec<&'static str>,
        /// What a plan gets when it says nothing.
        default: &'static str,
    }

    fn kind<T: PolicyValue + IntoEnumIterator + Default>(
        field: &'static str,
    ) -> Kind {
        Kind {
            field,
            column: T::COLUMN,
            labels: T::LABELS,
            values: T::iter().map(PolicyValue::as_str).collect(),
            default: T::default().as_str(),
        }
    }

    /// How a contest is counted, which is not a policy but is set beside them.
    ///
    /// Handed over for the same reason the policies are: so a screen cannot
    /// offer `alphabetic` where the platform says `alphabetical`, or a
    /// preferential contest counted by a plurality algorithm. The two lists of
    /// algorithms are the real ones — `COUNTING_ALGORITHMS` and the subset
    /// `PREFERENTIAL_ALGORITHMS` — so a front end can refuse the combination
    /// rather than reporting it after the fact.
    #[derive(Serialize)]
    struct TallyCatalog {
        voting_types: &'static [&'static str],
        counting_algorithms: &'static [&'static str],
        /// The subset a dropdown should offer.
        ///
        /// Both lists cross, because they answer different questions: a *validator*
        /// asks whether a value is real, and a *picker* asks what somebody should be
        /// choosing between. Four of the ten are one municipal family whose names a
        /// label cannot distinguish, so offering them is offering four ways to get
        /// it wrong — but a plan that already names one still validates, still
        /// builds, and is still shown by a front end that keeps the current value
        /// in its list.
        offered_counting_algorithms: &'static [&'static str],
        /// Which of those are ranked. A contest using one must be preferential.
        preferential: &'static [&'static str],
        default_voting_type: String,
        default_counting_algorithm: String,
        default_min_votes: i64,
        default_is_encrypted: bool,
        tie_breaking_policies: &'static [&'static str],
        default_tie_breaking_policy: String,
    }

    /// How a contest's options are arranged on the page.
    ///
    /// Its own block rather than more `kinds`, because `kinds` is a list of
    /// enums with a shared shape — a column, a label namespace, a set of string
    /// values — and two of these are numbers. A front end draws them from here
    /// and cannot invent a value the platform lacks, which is the only property
    /// that matters.
    #[derive(Serialize)]
    struct LayoutCatalog {
        collapsible_lists: &'static [&'static str],
        enable_checkable_lists: &'static [&'static str],
        default_columns: i64,
        default_collapsible_lists: String,
        default_enable_checkable_lists: String,
        default_max_selections_per_type: i64,
    }

    /// What the Election Event screen may offer, from the platform rather than
    /// from a list somebody keeps in step by hand (`INV-8`).
    #[derive(Serialize)]
    struct EventCatalog {
        language_detection_policies: &'static [&'static str],
        default_language_detection_policy: String,
    }

    #[derive(Serialize)]
    struct Catalog {
        kinds: Vec<Kind>,
        event: EventCatalog,
        /// Named sets, so a wizard can offer a decision rather than seven.
        presets: Vec<(&'static str, Policies)>,
        tally: TallyCatalog,
        layout: LayoutCatalog,
        /// Who runs the key ceremony, and what a plan gets by saying nothing.
        ///
        /// Handed over rather than restated in TypeScript for the same reason as
        /// everything above it. The default matters as much as the values here:
        /// absent from a ceremony's `settings`, `KeysCeremony::policy()` reads
        /// `manual-ceremonies`, so a wizard that offered the choice without
        /// knowing the fallback could show the wrong one as already selected.
        ceremony: CeremonyCatalog,
    }

    #[derive(Serialize)]
    struct CeremonyCatalog {
        values: Vec<&'static str>,
        default: &'static str,
    }

    let ceremony = CeremonyCatalog {
        values: CeremoniesPolicy::iter()
            .map(|each| match each {
                CeremoniesPolicy::MANUAL_CEREMONIES => "manual-ceremonies",
                CeremoniesPolicy::AUTOMATED_CEREMONIES => {
                    "automated-ceremonies"
                }
            })
            .collect(),
        default: "manual-ceremonies",
    };

    to_js(&Catalog {
        event: EventCatalog {
            language_detection_policies:
                crate::election_config::validate::LANGUAGE_DETECTION_POLICIES,
            // `LanguageDetectionPolicy`'s own `#[default]`.
            default_language_detection_policy: "browser-detect".to_string(),
        },
        kinds: vec![
            kind::<OverVote>("over_vote"),
            kind::<BlankVote>("blank_vote"),
            kind::<UnderVote>("under_vote"),
            kind::<InvalidVote>("invalid_vote"),
            kind::<DuplicatedRank>("duplicated_rank"),
            kind::<PreferenceGaps>("preference_gaps"),
            kind::<CandidatesOrder>("candidates_order"),
        ],
        presets: vec![
            ("permissive", Policies::permissive()),
            ("standard", Policies::standard()),
            ("strict", Policies::strict()),
        ],
        tally: {
            let default = crate::election_config::policy::Tally::default();
            TallyCatalog {
                voting_types: crate::election_config::validate::VOTING_TYPES,
                counting_algorithms: crate::election_config::validate::COUNTING_ALGORITHMS,
                offered_counting_algorithms:
                    crate::election_config::validate::OFFERED_COUNTING_ALGORITHMS,
                preferential: crate::election_config::validate::PREFERENTIAL_ALGORITHMS,
                default_voting_type: default.voting_type.clone(),
                default_counting_algorithm: default.counting_algorithm.clone(),
                default_min_votes: default.min_votes,
                default_is_encrypted: default.is_encrypted,
                tie_breaking_policies: crate::election_config::validate::TIE_BREAKING_POLICIES,
                default_tie_breaking_policy: default.tie_breaking_policy.clone(),
            }
        },
        layout: {
            let default = crate::election_config::policy::Layout::default();
            LayoutCatalog {
                collapsible_lists:
                    crate::election_config::validate::COLLAPSIBLE_LISTS,
                enable_checkable_lists:
                    crate::election_config::validate::CHECKABLE_LISTS,
                default_columns: default.columns,
                default_collapsible_lists: default.collapsible_lists.clone(),
                default_enable_checkable_lists: default
                    .enable_checkable_lists
                    .clone(),
                default_max_selections_per_type: default
                    .max_selections_per_type,
            }
        },
        ceremony,
    })
}

/// The options both entry points take, read once.
///
/// Declared here rather than inside each function so the two cannot drift the
/// first time [`BuildOptions`] gains a field.
#[cfg(feature = "election_config_archive")]
fn build_options(options: JsValue) -> Result<BuildOptions, JsError> {
    // `serde_wasm_bindgen` ignores unknown keys, so the `profile` the plan path
    // also puts in here passes straight through.
    #[derive(serde::Deserialize, Default)]
    #[serde(default, rename_all = "camelCase")]
    struct Options {
        tenant_id: Option<String>,
        base_export: Option<serde_json::Value>,
        slug: Option<String>,
        created_at: Option<String>,
        auth_preset: Option<String>,
    }

    let options: Options = if options.is_undefined() || options.is_null() {
        Options::default()
    } else {
        serde_wasm_bindgen::from_value(options)
            .map_err(|error| JsError::new(&format!("bad options: {error}")))?
    };

    Ok(BuildOptions {
        // Empty here and filled by `compile_plan`, which derives them from the plan
        // — the same as `images`. A caller cannot pass bytes through this boundary
        // as options, and would not want to: the plan already holds them.
        materials: Vec::new(),
        tenant_id: options.tenant_id,
        base_export: options.base_export,
        slug: options.slug,
        created_at: options.created_at,
        auth_preset: options.auth_preset,
        // Not from JavaScript: `compile_plan` derives it from the plan's own
        // trustees, and `build_from_workbook` has no trustees to derive it from.
        keys_ceremony: None,
        // Same again. The photographs are in the plan, `compile_plan` walks them out
        // with `plan_images`, and the workbook path has none — a spreadsheet cell
        // cannot hold an image. Handing them across the boundary as base64 a second
        // time would mean two ways to say the same thing and one of them stale.
        images: Vec::new(),
        ceremony_policy: Default::default(),
        // Set by `build_from_historical`, whose census this is about.
        census_contacts_at_enrollment: false,
    })
}

#[derive(Serialize)]
struct File {
    name: String,
    bytes: Vec<u8>,
}

#[cfg(feature = "election_config_archive")]
impl From<&archive::Artifact> for File {
    fn from(artifact: &archive::Artifact) -> Self {
        File {
            name: artifact.name.clone(),
            bytes: artifact.bytes.clone(),
        }
    }
}

#[derive(Serialize)]
struct Output {
    importable: Vec<File>,
    auxiliary: Vec<File>,
    #[serde(skip_serializing_if = "Option::is_none")]
    archive: Option<File>,

    /// The whole delivery: one zip that is **not** importable, holding one that is.
    ///
    /// `archive` above is the importable member on its own, and it stays because the
    /// downloads panel names it as the one file the Admin Portal takes. This is what a
    /// client is actually handed — `official_election_setup.zip` nested beside the
    /// reopenable plan, the points of contact, the trustee list and the ceremony dates,
    /// in `election_architect`'s own layout.
    ///
    /// Only the plan path produces one. A workbook build is already a bundle rather than
    /// a delivery, and its caller hands the importable zip over directly.
    delivery: Option<File>,
    report: Report,
    #[serde(skip_serializing_if = "Option::is_none")]
    event_external_id: Option<String>,
}

impl Output {
    /// A build that produced no files, and the reasons.
    fn refused(report: Report) -> Self {
        Output {
            importable: Vec::new(),
            auxiliary: Vec::new(),
            archive: None,
            delivery: None,
            report,
            event_external_id: None,
        }
    }
}

/// One problem, as an output with nothing in it.
fn failed(problem: Problem) -> Result<JsValue, JsError> {
    let mut report = Report::default();
    report.push(problem);
    to_js(&Output::refused(report))
}

/// Plain JS values, not wasm-bindgen classes.
///
/// A front end holds these in state, passes them to React, and serialises them;
/// an opaque handle with a `free()` method would be a memory leak waiting for
/// whoever forgets to call it.
///
/// `serialize_maps_as_objects`, which is not a preference. `serde_wasm_bindgen`
/// renders anything serialised through `serialize_map` — a `HashMap`, and every
/// `serde_json::Value::Object` — as a JS **`Map`**, whose members are not
/// properties. `preview_ballot` returns a `serde_json::Value` on purpose (a
/// `Value`'s object is a `BTreeMap`, so the document's keys come out sorted and
/// two previews of one plan diff cleanly), and the review screen read
/// `document.ballot_styles` off it: `undefined`, and `undefined.filter` took the
/// whole wizard down to a white screen. `JSON.stringify` shows a `Map` as `{}`,
/// so it looked like an empty document rather than a wrong one.
///
/// Not `Serializer::json_compatible()`, though it is what `wasm/areas.rs` uses:
/// that also turns `None` into `null` instead of `undefined` and changes how
/// bytes serialise, and `compile_plan` hands artifacts across as bytes. One flag,
/// for the one thing that was wrong.
/// [`to_js`] for a plan (or a profile's seeded part of one), keeping `null`.
///
/// A plan says "never" with `null`: a signing rule's `expires_minutes: null` is
/// "requests never expire", while an absent one is 60 minutes. `to_js` turns
/// `None` into `undefined`, which the front end then sends back as absent — so
/// an opened plan's never-expiring rule came back as a 60-minute one. Plans from
/// `applyProfile`/`seedNewPlan` already cross as `json_compatible` (with nulls),
/// so the front end reads nulls in a plan already; this makes every door agree.
fn to_js_plan<T: Serialize>(value: &T) -> Result<JsValue, JsError> {
    let serializer = serde_wasm_bindgen::Serializer::new()
        .serialize_maps_as_objects(true)
        .serialize_missing_as_null(true);
    value
        .serialize(&serializer)
        .map_err(|error| JsError::new(&format!("could not convert: {error}")))
}

fn to_js<T: Serialize>(value: &T) -> Result<JsValue, JsError> {
    let serializer =
        serde_wasm_bindgen::Serializer::new().serialize_maps_as_objects(true);
    value
        .serialize(&serializer)
        .map_err(|error| JsError::new(&format!("could not convert: {error}")))
}

/// A census CSV, read a batch at a time.
///
/// A handle rather than a function returning every voter, and that is the whole
/// point: a hundred thousand members crossing the boundary at once is the copy
/// this exists to avoid. The caller asks for a batch, turns it into whatever it
/// stores, and drops it before asking for the next.
///
/// The wizard used to parse this in TypeScript. Two parsers meant two answers to
/// "what is in this file", and on a census that is how a quoted comma read one way
/// by the loader and another by the saver turns one member into two on the way
/// out.
#[wasm_bindgen(js_name = CensusCsvReader)]
pub struct CensusCsvReader {
    inner: census_csv::CensusCsv,
}

#[wasm_bindgen(js_class = CensusCsvReader)]
impl CensusCsvReader {
    /// Read a native census or a recognized source format. Throws if the file is
    /// empty or its required identity column is missing.
    #[wasm_bindgen(constructor)]
    pub fn new(text: &str) -> Result<CensusCsvReader, JsError> {
        census_csv::CensusCsv::new(text)
            .map(|inner| CensusCsvReader { inner })
            .map_err(|message| JsError::new(&message))
    }

    /// The columns a voter will have, in order, with the derived ones dropped.
    #[wasm_bindgen(js_name = columns)]
    pub fn columns(&self) -> Result<JsValue, JsError> {
        serde_wasm_bindgen::to_value(&self.inner.header().columns)
            .map_err(JsError::from)
    }

    /// What was odd about the file without being wrong with it.
    #[wasm_bindgen(js_name = notes)]
    pub fn notes(&self) -> Result<JsValue, JsError> {
        serde_wasm_bindgen::to_value(&self.inner.header().notes)
            .map_err(JsError::from)
    }

    /// The next `size` rows as arrays of strings. Empty when the file is done.
    #[wasm_bindgen(js_name = nextBatch)]
    pub fn next_batch(&mut self, size: usize) -> Result<JsValue, JsError> {
        let batch = self
            .inner
            .next_batch(size)
            .map_err(|message| JsError::new(&message))?;
        serde_wasm_bindgen::to_value(&batch).map_err(JsError::from)
    }
}

// ---------------------------------------------------------------------------
// Format-2 standalone signing: the same builders the signing companion uses.
// ---------------------------------------------------------------------------

/// What a standalone page shows about the installed policy.
#[cfg(feature = "election_config_signing")]
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct InstalledSummary {
    report: Report,
    tenant_id: Option<String>,
    policy_sha256: Option<String>,
    required_approvals: u16,
    signers: Vec<crate::election_config::signing_policy::EnrolledSigner>,
}

/// Reads and checks the installation's signing policy (`signing-policy.json`).
#[cfg(feature = "election_config_signing")]
#[wasm_bindgen(js_name = readInstalledSigning)]
pub fn read_installed_signing_js(json: &str) -> Result<JsValue, JsError> {
    use crate::election_config::standalone_signing::InstalledSigning;
    match InstalledSigning::read(json) {
        Ok(installed) => {
            let digest = installed
                .policy_sha256()
                .map_err(|p| JsError::new(&p.message))?;
            to_js(&InstalledSummary {
                report: Report::default(),
                tenant_id: Some(installed.tenant_id.clone()),
                policy_sha256: Some(digest),
                required_approvals: installed.signing.required_approvals,
                signers: installed.signing.signers.clone(),
            })
        }
        Err(report) => to_js(&InstalledSummary {
            report,
            tenant_id: None,
            policy_sha256: None,
            required_approvals: 0,
            signers: Vec::new(),
        }),
    }
}

#[cfg(feature = "election_config_signing")]
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RequestOutput {
    report: Report,
    /// `request.json`, as written: what approvers open with the delivery.
    request_json: Option<String>,
    delivery: Option<File>,
    code: Option<String>,
}

#[cfg(feature = "election_config_signing")]
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConfigurationInput {
    external_id: String,
    name: String,
    revision: u64,
}

/// The approval request for a plan: compiled as `compilePlan` compiles it
/// (with the delivery profile's tenant sections), its content as a revision,
/// bound to the installed policy.
#[cfg(feature = "election_config_signing")]
#[wasm_bindgen(js_name = approvalRequest)]
pub fn approval_request_js(
    plan: JsValue,
    options: JsValue,
    installed_signing: &str,
    configuration: JsValue,
) -> Result<JsValue, JsError> {
    use crate::election_config::manifest::{
        revision_content_with_algorithm, ConfigurationRevision,
    };
    use crate::election_config::standalone_signing::{
        approval_request, InstalledSigning,
    };
    let refused = |report: Report| RequestOutput {
        report,
        request_json: None,
        delivery: None,
        code: None,
    };
    let installed = match InstalledSigning::read(installed_signing) {
        Ok(installed) => installed,
        Err(report) => return to_js(&refused(report)),
    };
    let configuration: ConfigurationInput =
        serde_wasm_bindgen::from_value(configuration).map_err(|error| {
            JsError::new(&format!("bad configuration: {error}"))
        })?;
    let plan = plan_from_js(plan)?;
    let profile = profile_from(&options)?;
    let sources = sources_from(&options, &plan)?;
    let tenant = match tenant_package_from(&options)? {
        Ok(tenant) => tenant,
        Err(report) => return to_js(&refused(report)),
    };
    let options = build_options(options)?;
    let templates = match TemplateSet::builtin() {
        Ok(templates) => templates,
        Err(problem) => return to_js(&refused(Report::from_problem(problem))),
    };
    let mut compiled = match architect::compile_plan(architect::Compile {
        plan: &plan,
        templates: &templates,
        options: &options,
        profile: profile.as_ref(),
        sources: sources.as_ref(),
    }) {
        Ok(compiled) => compiled,
        Err(report) => return to_js(&refused(report)),
    };
    if let Some(tenant) = &tenant {
        if let Err(problem) =
            crate::election_config::tenant_package::add_profile_to_layout(
                &mut compiled.layout,
                tenant,
                &compiled.bundle.tenant_id,
            )
        {
            return to_js(&refused(Report::from_problem(problem)));
        }
    }
    let revision = match revision_content_with_algorithm(
        &compiled,
        &[],
        super::design::DesignDigestAlgorithm::V2,
    ) {
        Ok(revision) => revision.with_companion_events(
            plan.companion_events,
            &configuration.external_id,
        ),
        Err(report) => return to_js(&refused(report)),
    };
    let request = match approval_request(
        &installed,
        ConfigurationRevision {
            external_id: configuration.external_id,
            name: configuration.name,
            revision: configuration.revision,
            previous: None,
        },
        &revision,
    ) {
        Ok(request) => request,
        Err(report) => return to_js(&refused(report)),
    };
    let delivery = match archive::zip(&revision.members) {
        Ok(bytes) => File {
            name: revision.delivery_name.clone(),
            bytes,
        },
        Err(problem) => return to_js(&refused(Report::from_problem(problem))),
    };
    let request_json = serde_json::to_string_pretty(&request)
        .map_err(|error| JsError::new(&error.to_string()))?;
    to_js(&RequestOutput {
        report: Report::default(),
        code: Some(request.code.clone()),
        request_json: Some(request_json),
        delivery: Some(delivery),
    })
}

#[cfg(feature = "election_config_signing")]
fn read_request(
    json: &str,
) -> Result<crate::election_config::standalone_signing::ApprovalRequest, Report>
{
    serde_json::from_str(json).map_err(|error| {
        Report::from_problem(
            Problem::error(
                crate::election_config::problem::Code::Unreadable,
                "request.json",
                format!("the approval request can't be read: {error}"),
            )
            .id("request.unreadable"),
        )
    })
}

/// Checks a request against its delivery and the installed policy: what
/// every approver and the final signer do before signing anything.
#[cfg(feature = "election_config_signing")]
#[wasm_bindgen(js_name = checkApprovalRequest)]
pub fn check_approval_request_js(
    installed_signing: &str,
    request_json: &str,
    delivery: &[u8],
) -> Result<JsValue, JsError> {
    use crate::election_config::standalone_signing::{
        check_request, InstalledSigning,
    };
    let report =
        InstalledSigning::read(installed_signing).and_then(|installed| {
            let request = read_request(request_json)?;
            check_request(&installed, &request, delivery).map(|_| ())
        });
    to_js(&match report {
        Ok(()) => Report::default(),
        Err(report) => report,
    })
}

/// One approval, checked as the importer will count it, before an approver's
/// page hands it out. A report: empty when it counts.
#[cfg(feature = "election_config_signing")]
#[wasm_bindgen(js_name = checkApprovalV2)]
pub fn check_approval_v2_js(
    installed_signing: &str,
    request_json: &str,
    delivery: &[u8],
    approval_json: &str,
) -> Result<JsValue, JsError> {
    use crate::election_config::standalone_signing::{
        check_approval, check_request, InstalledSigning,
    };
    let now = chrono::DateTime::from_timestamp_millis(browser_now() as i64)
        .ok_or_else(|| JsError::new("the browser's clock can't be read"))?;
    let result =
        InstalledSigning::read(installed_signing).and_then(|installed| {
            let request = read_request(request_json)?;
            let checked = check_request(&installed, &request, delivery)?;
            let approval: crate::election_config::manifest::Approval =
                serde_json::from_str(approval_json).map_err(|error| {
                    Report::from_problem(
                        Problem::error(
                            crate::election_config::problem::Code::Unreadable,
                            "approval",
                            format!("the approval can't be read: {error}"),
                        )
                        .id("request.unreadable-approvals"),
                    )
                })?;
            check_approval(&installed, &checked, &approval, now).map(|_| ())
        });
    to_js(&match result {
        Ok(()) => Report::default(),
        Err(report) => report,
    })
}

/// The exact bytes an approver signs for `signer_id`.
#[cfg(feature = "election_config_signing")]
#[wasm_bindgen(js_name = approvalPayloadV2)]
pub fn approval_payload_v2_js(
    request_json: &str,
    signer_id: &str,
) -> Result<String, JsError> {
    let request = read_request(request_json).map_err(|report| {
        JsError::new(
            &report
                .errors()
                .map(|p| p.message.clone())
                .collect::<Vec<_>>()
                .join("; "),
        )
    })?;
    crate::election_config::manifest::approval_payload_v2(
        &request.binding,
        signer_id,
    )
    .map_err(|problem| JsError::new(&problem.message))
}

#[cfg(feature = "election_config_signing")]
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ManifestOutput {
    report: Report,
    manifest: Option<File>,
}

/// The format-2 manifest, once every approval, role and the separation rule
/// hold under the installed policy at the browser's time. The caller signs
/// `manifest.bytes` exactly.
#[cfg(feature = "election_config_signing")]
#[wasm_bindgen(js_name = assembleManifestV2)]
pub fn assemble_manifest_v2_js(
    installed_signing: &str,
    request_json: &str,
    delivery: &[u8],
    approvals_json: &str,
    final_signer: JsValue,
) -> Result<JsValue, JsError> {
    use crate::election_config::standalone_signing::{
        assemble_manifest, check_request, FinalSigner, InstalledSigning,
    };
    let now = chrono::DateTime::from_timestamp_millis(browser_now() as i64)
        .ok_or_else(|| JsError::new("the browser's clock can't be read"))?;
    let final_signer: FinalSigner =
        serde_wasm_bindgen::from_value(final_signer).map_err(|error| {
            JsError::new(&format!("bad final signer: {error}"))
        })?;
    let result =
        InstalledSigning::read(installed_signing).and_then(|installed| {
            let request = read_request(request_json)?;
            let approvals: Vec<crate::election_config::manifest::Approval> =
                serde_json::from_str(approvals_json).map_err(|error| {
                    Report::from_problem(
                        Problem::error(
                            crate::election_config::problem::Code::Unreadable,
                            "approvals",
                            format!("the approvals can't be read: {error}"),
                        )
                        .id("request.unreadable-approvals"),
                    )
                })?;
            // Checked here, against the installed policy and its delivery: the
            // page can't hand the assembly a request that wasn't.
            let checked = check_request(&installed, &request, delivery)?;
            let manifest = assemble_manifest(
                &installed,
                &checked,
                approvals,
                &final_signer,
                now,
            )?;
            manifest.to_bytes().map_err(Report::from_problem)
        });
    to_js(&match result {
        Ok(bytes) => ManifestOutput {
            report: Report::default(),
            manifest: Some(File {
                name: crate::election_config::manifest::MANIFEST_MEMBER
                    .to_string(),
                bytes,
            }),
        },
        Err(report) => ManifestOutput {
            report,
            manifest: None,
        },
    })
}

#[cfg(feature = "election_config_signing")]
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PackageOutput {
    report: Report,
    package: Option<File>,
}

/// The signed package, only once the importer's full check passes against
/// the installed policy at the browser's time.
#[cfg(feature = "election_config_signing")]
#[wasm_bindgen(js_name = assemblePackageV2)]
pub fn assemble_package_v2_js(
    installed_signing: &str,
    request_json: &str,
    delivery: &[u8],
    manifest: &[u8],
    signature: &[u8],
    chain_pem: &str,
) -> Result<JsValue, JsError> {
    use crate::election_config::standalone_signing::{
        assemble_verified_package, check_request, InstalledSigning,
    };
    let now = chrono::DateTime::from_timestamp_millis(browser_now() as i64)
        .ok_or_else(|| JsError::new("the browser's clock can't be read"))?;
    let result =
        InstalledSigning::read(installed_signing).and_then(|installed| {
            let request = read_request(request_json)?;
            let checked = check_request(&installed, &request, delivery)?;
            assemble_verified_package(
                &installed, &checked, manifest, signature, chain_pem, now,
            )
        });
    to_js(&match result {
        Ok(artifact) => PackageOutput {
            report: Report::default(),
            package: Some(File::from(&artifact)),
        },
        Err(report) => PackageOutput {
            report,
            package: None,
        },
    })
}

/// The SPKI pin a format-2 policy enrolls for a certificate (PEM).
#[cfg(feature = "election_config_signing")]
#[wasm_bindgen(js_name = spkiPin)]
pub fn spki_pin_js(certificate_pem: &str) -> Result<String, JsError> {
    crate::election_config::package_verify::spki_sha256_of_certificate(
        certificate_pem,
    )
    .map_err(|reason| JsError::new(&reason))
}
