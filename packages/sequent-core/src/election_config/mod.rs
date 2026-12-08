// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The election event import bundle: what it contains, and whether it is valid.
//!
//! This is the single definition of the format shared by everything that
//! produces or consumes an import — windmill's importer on the server, and the
//! configuration tools in `beyond/packages` in the browser.
//!
//! It lives here rather than in `beyond` because the dependency between the
//! repositories runs one way: `beyond` is a git submodule of step and
//! path-depends on this crate, so step cannot depend on `beyond`. Anything
//! windmill must use has to be here. `sequent-core` also already compiles to
//! WASM and is already vendored into the front ends as a package, so both
//! consumers reach this module through paths that already carry production
//! code.
//!
//! Everything in this module must stay **pure** — no database, no IO, no
//! clock — or it cannot run in a browser, and the browser is where a delivery
//! engineer wants the answer.
//!
//! See `beyond/docs/docusaurus/docs/engineering/election-config-architecture.md`
//! and <https://github.com/sequentech/meta/issues/12769>.

/// Turning a source document's rows into a bundle. Needs the templates, so it
/// shares their feature.
#[cfg(feature = "election_config_templates")]
pub mod build;

#[cfg(feature = "election_config_templates")]
pub mod demo_credentials;

#[cfg(feature = "election_config_templates")]
mod messaging_config;

#[cfg(feature = "election_config_templates")]
pub mod portable_messaging;

/// Messaging credentials (AWS key pairs, Infobip API keys) beside, never
/// inside, a signed delivery: the sidecar, its signed commitment and the
/// installation record seal.
#[cfg(feature = "election_config_signing")]
pub mod messaging_credentials;

/// What a bundle becomes as files. Needs the builder, so it shares its feature;
/// the zip writer itself is behind `election_config_archive`.
#[cfg(feature = "election_config_templates")]
pub mod archive;

/// The Election Architect's plan, and how it becomes rows the builder reads.
/// Needs the builder's feature, since compiling a plan means building a bundle.
#[cfg(feature = "election_config_templates")]
pub mod architect;

/// The tenant's message templates: the workbook's MessageTemplates tab, the
/// plan's field, and the platform templates they become.
#[cfg(feature = "election_config_templates")]
pub mod message_templates;

pub mod branding;
pub mod canonical;
pub mod census_csv;

/// Companion events a signed configuration declares beside its own: the
/// final test of the official event. Ungated: the plan, the manifest and
/// the importer share the value space.
pub mod companion;

/// A ballot design's digest, the same before and after an import. Needs
/// `sha2`, which `default_features` brings; windmill computes it at
/// publication with the same function.
#[cfg(feature = "default_features")]
pub mod design;

/// Passwords a delivery generates from a seed the plan carries. Shares the
/// architect's feature, since a recipe is a field of a plan.
#[cfg(feature = "election_config_templates")]
pub mod password;

/// How a ballot behaves, in the platform's own words. Ungated: the bundle
/// validator needs the value space and carries no feature.
pub mod policy;

/// What a client's build of the wizard may say. Shares the architect's feature,
/// since applying a profile means having a plan to apply it to.
#[cfg(feature = "election_config_templates")]
pub mod profile;

pub mod emit;

/// Password transport for existing signed packages. Available in every
/// portal WASM build and in native binaries with signed package support.
#[cfg(any(
    feature = "election_config_signing",
    all(target_arch = "wasm32", feature = "wasm")
))]
pub mod encrypted_delivery;

pub mod ids;

/// A signed configuration package: its manifest, how one is assembled and
/// opened. Reads and writes zips, so it shares the archive's feature.
#[cfg(feature = "election_config_archive")]
pub mod manifest;

/// Which importer reads each delivery member, and what a complete delivery
/// contains.
#[cfg(feature = "election_config_archive")]
pub mod package_contract;

/// The message templates a package carries, as the platform stores them.
#[cfg(feature = "election_config_archive")]
pub mod package_templates;

/// Tenant settings, role mappings, administrators and trustees' public keys,
/// written for the Admin Portal settings zip.
#[cfg(feature = "election_config_archive")]
pub mod tenant_package;

/// Checking a signed configuration package before anything in it is read:
/// its signer, signature, files, approvals and revision.
#[cfg(feature = "election_config_signing")]
pub mod package_verify;

/// The v2 signing policy: enrolled signers with stable IDs, their roles and
/// keys, and the policy digest approvals bind to.
#[cfg(feature = "election_config_signing")]
pub mod signing_policy;

/// Format-2 signing without a service: the request, approval and final
/// assembly a standalone Election Architect and the signing companion share.
#[cfg(feature = "election_config_signing")]
pub mod standalone_signing;

/// Browser-signed configuration packages: the versioned envelope, its
/// dispatch, and its admission against a pinned roster.
#[cfg(feature = "election_config_signing")]
pub mod webauthn_package;
/// Browser FIDO2 (WebAuthn) approvals and final signatures, checked offline
/// against a separately provisioned roster of officials' keys.
#[cfg(feature = "election_config_signing")]
pub mod webauthn_proof;

/// What an importer says about a file that fails before, or beside, validation.
pub mod import_problems;

/// What a telephone call has to be able to say before it can be placed: the
/// IVR's own rule, shared by the wizard, the bundle validator and the importer.
pub mod ivr;
pub mod legacy_names;
/// Images a page names by an Internet address: the build's warning, and
/// embedding one in a workbook as a `data:` address.
pub mod page_images;
pub mod paths;
pub mod scanovate;

/// The ballots a plan's voters would be given, generated by the platform's own
/// ballot-style builder. Shares the builder's feature, since previewing means
/// having built the entities first.
#[cfg(feature = "election_config_templates")]
pub mod preview;

pub mod presets;

/// An authentication preset as data, so a client profile can carry one.
///
/// The four in [`presets`] are Rust; these are the same four as a file, plus
/// whatever a client's own profile adds. See the module docs for why a preset
/// stopped being a function.
pub mod preset_doc;

/// Bundles with known verdicts, shared by every caller of [`validate`] so the two
/// reach the same answer rather than each agreeing with itself.
pub mod fixtures;
/// The checks the platform's importer runs on a bundle before it touches the
/// database, for tests that must prove a generated bundle would import.
#[cfg(all(test, feature = "election_config_archive"))]
pub(crate) mod import_gate;
pub mod problem;

/// Named slates, configured in an election's annotations.
pub mod slates;

/// Rendering the base entity templates, behind its own feature so a front end
/// that only validates an existing bundle carries no template engine.
#[cfg(feature = "election_config_templates")]
pub mod render;

#[cfg(all(
    feature = "election_config_xlsx",
    feature = "election_config_archive"
))]
pub mod historical;

#[cfg(feature = "election_config_templates")]
mod historical_locations;
/// The optional `ProjectTasks` sheet: a delivery project plan carried as the
/// plan field `project_tasks` and the record-only root `projects_tasks.json`.
/// Never an election schedule. Ungated: the plan, the workbook and the
/// package contract share the value space.
pub mod project_tasks;
pub mod report;
pub mod schedule_scope;
pub mod parameter_scope;
pub mod schema;
pub mod sheet;
/// An event's signing rules and certificate checks as workbook sheets and as
/// a plan field, so none of the paths that make a bundle drops them.
pub mod signing_sheet;
pub mod sql_dump;
#[cfg(test)]
mod sql_dump_tests;

/// What travels beside a plan rather than inside it: the census, and the files a
/// plan names.
///
/// Behind the same feature as [`architect`], because it yields that module's
/// `PlannedVoter` and every consumer — `validate_plan`, `to_workbook`, `build` —
/// is behind it too. Left ungated when it was written, on the theory that a plan
/// describes these things whether or not the build can render a template; that
/// theory was wrong in fact, since `validate_plan` lives in `architect`, and it
/// cost a feature combination that would not compile.
#[cfg(feature = "election_config_templates")]
pub mod sources;

/// A moment a plan names, and the instant the platform acts on. Ungated: the
/// scheduler's requirements are not a template concern.
pub mod time;
pub mod validate;

/// The browser's view of this module: thin wrappers over the same functions
/// `step-cli` and windmill call.
///
/// Gated the way `crate::wasm` is, so it appears in exactly the builds that have a
/// JavaScript side. What it exposes depends on the other features — checking an
/// existing bundle needs neither a template engine nor a spreadsheet parser, and a
/// front end that only does that should carry neither.
#[cfg(all(feature = "wasm", feature = "default_features"))]
pub mod wasm;

/// Reading `.xlsx`, behind its own feature so front ends with no workbook to read
/// do not carry a spreadsheet library.
#[cfg(feature = "election_config_xlsx")]
pub mod xlsx;

/// Writing `.xlsx`, behind the same feature as reading it: a front end that
/// carries the spreadsheet library at all can go both ways with it.
#[cfg(feature = "election_config_xlsx")]
pub mod xlsx_write;

/// Opening an `.xlsx` saved with a password, before it is read.
#[cfg(feature = "election_config_xlsx")]
pub mod xlsx_password;

/// Reading a workbook back as a plan — the inverse of `architect::to_workbook`.
#[cfg(feature = "election_config_templates")]
pub mod plan_from_workbook;

#[cfg(feature = "election_config_templates")]
mod workbook_photo;

/// Reading an election event exported from the Admin Portal back as a plan — the
/// inverse of what `build` writes. Gated with the emitter it inverts, and no
/// higher: reading one JSON document needs neither a zip nor a spreadsheet.
#[cfg(feature = "election_config_templates")]
pub mod plan_from_event;

/// One door for a delivery, a plan or a workbook. Needs both a zip reader and a
/// spreadsheet reader, so it is the one place both features are required at once.
#[cfg(all(
    feature = "election_config_archive",
    feature = "election_config_xlsx"
))]
pub mod open;

#[cfg(test)]
mod validate_tests;

// Every re-export below carries the same gate as the module it names. A
// re-export gated differently from its module is not a style question: `pub use
// build::…` without a gate does not compile at all once the module is absent,
// and `default_features` does not imply `election_config_templates` — so the
// crate was broken for every feature set windmill, harvest, velvet and the
// browser builds actually declare. `cargo build --workspace` hid it by unifying
// step-cli's features across the graph, which is why only CI saw it.
#[cfg(feature = "election_config_templates")]
pub use architect::{validate_plan, Blueprint};
#[cfg(feature = "election_config_templates")]
pub use archive::{layout, Artifact, Layout};
#[cfg(feature = "election_config_templates")]
pub use build::{
    build, BuildOptions, Bundle, CommunicationTemplate, JsonTable, PlainTable,
};
pub use emit::{json_csv, plain_csv, JsonField};
pub use ids::IdFactory;
pub use paths::{coerce_cell, deep_merge, expand, Cell};
pub use policy::{Policies as ContestPolicies, PolicyPatch, PolicyValue};
pub use presets::{AuthPreset, RealmPatch};
pub use problem::{
    Code, Problem, Rejected, Report as ValidationReport, Severity,
};
#[cfg(feature = "election_config_templates")]
pub use profile::{apply_profile, seed_new_plan, ClientProfile, Profile};
#[cfg(feature = "election_config_templates")]
pub use render::TemplateSet;
pub use report::{
    EReportEncryption, Report, ReportCronConfig, ReportFormat, ReportType,
};
pub use schema::ImportElectionEventSchema;
pub use sheet::{Origin, Row, Sheet, Workbook};
pub use time::Timestamp;
pub use validate::validate;
