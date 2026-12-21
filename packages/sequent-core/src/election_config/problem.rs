// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What validation reports.
//!
//! Structured rather than a formatted string, because the same problem has to be
//! rendered three ways: a line in `step-cli`'s output, a row in a browser's
//! problem list, and an error from a server-side import. Each wants the pieces
//! arranged differently, and only the caller knows which.
//!
//! Every problem carries a machine-readable [`Code`] so a front end can group,
//! translate or link them without matching on English text.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

/// Whether a problem stops an import or merely deserves saying out loud.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// The bundle will not import, or will import into something broken.
    Error,
    /// The bundle imports, but something about it is very likely a mistake.
    ///
    /// A warning is not a lesser error: it is a statement that this file is
    /// self-consistent but probably not what its author meant. An election with
    /// no voting window imports perfectly and then never opens.
    Warning,
}

/// What kind of problem this is.
///
/// Stable identifiers: a front end may match on these, so renaming one is a
/// breaking change in a way that rewording a message is not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Code {
    /// A required field is absent or empty.
    MissingField,
    /// A value is not one the platform accepts.
    InvalidValue,
    /// A reference points at something not in the bundle.
    DanglingReference,
    /// Two entities share an identifier.
    DuplicateId,
    /// The area parent chain loops.
    AreaCycle,
    /// A contest's vote counts contradict each other or its candidate list.
    ContestArithmetic,
    /// `voting_type` and `counting_algorithm` disagree.
    TallyMismatch,
    /// Something that would be on a ballot is not, or vice versa.
    BallotCoverage,
    /// An entity is scoped to a permission label, which hides it.
    PermissionLabel,
    /// An election has no scheduled voting window.
    MissingSchedule,
    /// Two spreadsheet columns disagree about the shape of the same field.
    ///
    /// Raised while reading a source document rather than while validating a
    /// bundle: the bundle cannot be built at all until the author picks one.
    ConflictingColumns,
    /// The file could not be read as what it claims to be: not an archive, not
    /// JSON, or missing the document it must contain.
    ///
    /// Raised by an importer before there is a bundle to validate, so its path
    /// names the file rather than a field.
    Unreadable,
    /// The file was written by a version of the platform this one cannot read.
    IncompatibleVersion,
    /// The file is not the one its checksum describes.
    IntegrityMismatch,
    /// A configuration package has no signature where one is required.
    Unsigned,
    /// A configuration package's signature doesn't verify.
    BadSignature,
    /// A signer's or an approver's certificate isn't trusted, is revoked or
    /// isn't made for signing.
    UntrustedSigner,
    /// A configuration package doesn't have the approvals it needs.
    NotApproved,
    /// A configuration package is not newer than the last one imported.
    Rollback,
    /// The file is encrypted with a password and none was given.
    PasswordRequired,
    /// The password given does not open the file.
    WrongPassword,
    /// The file is encrypted in a way that cannot be opened here.
    UnsupportedEncryption,
}

/// One thing wrong with a bundle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    pub severity: Severity,
    pub code: Code,

    /// Where in the bundle, as a dotted path — `contests[2].max_votes`.
    ///
    /// Indexed rather than named because a bundle is what is being validated;
    /// the tool that produced it maps this back to a wizard step or a
    /// spreadsheet cell, which only it can do.
    pub path: String,

    /// What is wrong, in one sentence, in English.
    pub message: String,

    /// A stable name for *this sentence*, so a front end can translate it.
    ///
    /// [`Code`] cannot do this job and it is worth saying why, because it looks as
    /// though it should. A code is a *category*: 38 of the plan checks share eleven
    /// of them, and adding [`Problem::path`] does not separate them either —
    /// `ContestArithmetic` produces four different sentences about the same contest,
    /// since the path names the contest rather than the complaint. So a front end
    /// matching on `code` groups problems correctly and translates them wrongly.
    ///
    /// Optional, and absent means "show the English". That is what every caller does
    /// today, so adding an id is opt-in per message rather than a change to 143 call
    /// sites, and a message that has not been given one degrades to exactly the
    /// behaviour it has now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,

    /// The specifics [`Problem::message`] names, for a translation to name too.
    ///
    /// Sixteen of the plan checks interpolate — `'{email}' is not an email address`,
    /// `'{username}' is also row {first}` — and no identifier can reconstruct those,
    /// so the values travel beside the sentence. Strings rather than numbers because
    /// this is display data: the front end substitutes them into a translated
    /// sentence and does no arithmetic on them.
    ///
    /// `BTreeMap` so two runs of the same check serialise identically, which is what
    /// lets a report be compared.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub details: BTreeMap<String, String>,

    /// The entity's `external_id` where it has one.
    ///
    /// The bundle's UUIDs are regenerated on import and mean nothing to whoever
    /// has to fix the source, whereas an `external_id` is what they typed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,

    /// Where in the source spreadsheet, structurally.
    ///
    /// [`Problem::path`] already says this, as a sentence — `sheet 'Voters' row 12
    /// column 'email'` — which is right for a log and useless to a screen that
    /// wants to group four hundred complaints by tab and point at a cell. Parsing
    /// that sentence back apart is the thing this exists to prevent.
    ///
    /// Only the checks that read a document set it. The plan checks and the bundle
    /// checks correctly leave it empty: they are about a plan or a bundle, and
    /// neither has a row 12.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Locator>,
}

/// A cell, or a sheet, in the document a problem came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Locator {
    pub sheet: String,

    /// The row as the spreadsheet numbers them, absent when the complaint is about
    /// the sheet rather than a row in it.
    ///
    /// [`crate::election_config::sheet::Origin`] spells that case `row: 0`, which
    /// is a convention a front end should not have to be taught. `Option` says it
    /// instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row: Option<usize>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<String>,
}

impl Problem {
    /// Point this at the cell it came from.
    pub fn at(
        mut self,
        origin: &crate::election_config::sheet::Origin,
    ) -> Self {
        self.at = Some(Locator {
            sheet: origin.sheet.clone(),
            row: (origin.row > 0).then_some(origin.row),
            column: origin.column.clone(),
        });
        self
    }
}

impl Problem {
    pub fn error(
        code: Code,
        path: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Problem {
            severity: Severity::Error,
            code,
            path: path.into(),
            message: message.into(),
            external_id: None,
            id: None,
            details: BTreeMap::new(),
            at: None,
        }
    }

    pub fn warning(
        code: Code,
        path: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Problem {
            severity: Severity::Warning,
            code,
            path: path.into(),
            message: message.into(),
            external_id: None,
            id: None,
            details: BTreeMap::new(),
            at: None,
        }
    }

    pub fn about(mut self, external_id: Option<&str>) -> Self {
        self.external_id = external_id.map(str::to_string);
        self
    }

    /// Name this sentence, so a front end can translate it.
    ///
    /// Ids read `<area>.<complaint>` — `trustees.too-few`, not `trustees` — because
    /// the area alone is the path, which is exactly what cannot tell two complaints
    /// apart. `every_named_problem_has_its_own_name` refuses two messages sharing one.
    pub fn id(mut self, id: &str) -> Self {
        self.id = Some(id.to_string());
        self
    }

    /// Carry a specific the sentence names, so a translation can name it too.
    pub fn detail(mut self, key: &str, value: impl fmt::Display) -> Self {
        self.details.insert(key.to_string(), value.to_string());
        self
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        write!(formatter, "{label}: {}: {}", self.path, self.message)
    }
}

/// Everything validation found, in the order it found it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub problems: Vec<Problem>,
}

/// An import refused because of what is in the file, with every reason why.
///
/// An error rather than a [`Report`] because it travels up an importer's
/// `Result` chain like any other failure: the task that failed logs its
/// [`Display`](fmt::Display) — the same English line the import always wrote —
/// while whoever answers the operator looks for this one in the chain and hands
/// the structured problems to a screen that can say them in the operator's
/// language. Nothing that only prints the error has to know it exists.
#[derive(Clone, PartialEq, Eq)]
pub struct Rejected {
    /// What was being imported, for the English summary: "election event
    /// bundle", "voters file".
    pub what: String,
    pub report: Report,
}

impl Rejected {
    pub fn new(what: impl Into<String>, report: Report) -> Self {
        Rejected {
            what: what.into(),
            report,
        }
    }

    /// Refuse a file for one reason.
    pub fn one(what: impl Into<String>, problem: Problem) -> Self {
        Rejected::new(
            what,
            Report {
                problems: vec![problem],
            },
        )
    }
}

impl fmt::Display for Rejected {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let count = self.report.errors().count().max(1);
        let noun = if count == 1 { "problem" } else { "problems" };
        write!(
            formatter,
            "The {} cannot be imported; {count} {noun} found:",
            self.what
        )?;
        for problem in self.report.errors() {
            write!(formatter, "\n  {problem}")?;
        }
        Ok(())
    }
}

/// The same as `Display`, because an importer formats its errors with `{:?}`
/// and a derived `Debug` would put a struct dump in front of an operator.
impl fmt::Debug for Rejected {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, formatter)
    }
}

impl std::error::Error for Rejected {}

impl From<Problem> for Report {
    fn from(problem: Problem) -> Self {
        Report::from_problem(problem)
    }
}

impl Report {
    pub fn from_problem(problem: Problem) -> Self {
        Report {
            problems: vec![problem],
        }
    }

    pub fn push(&mut self, problem: Problem) {
        self.problems.push(problem);
    }

    /// Whether the bundle should be refused.
    pub fn has_errors(&self) -> bool {
        self.problems
            .iter()
            .any(|problem| problem.severity == Severity::Error)
    }

    pub fn errors(&self) -> impl Iterator<Item = &Problem> {
        self.iter_severity(Severity::Error)
    }

    pub fn warnings(&self) -> impl Iterator<Item = &Problem> {
        self.iter_severity(Severity::Warning)
    }

    fn iter_severity(
        &self,
        severity: Severity,
    ) -> impl Iterator<Item = &Problem> {
        self.problems
            .iter()
            .filter(move |problem| problem.severity == severity)
    }

    pub fn is_empty(&self) -> bool {
        self.problems.is_empty()
    }
}

impl fmt::Display for Report {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for problem in &self.problems {
            writeln!(formatter, "  {problem}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::election_config::sheet::Origin;

    #[test]
    fn a_report_with_only_warnings_is_importable() {
        // The distinction is the point: a warning must not block a build.
        let mut report = Report::default();
        report.push(Problem::warning(
            Code::MissingSchedule,
            "elections[0]",
            "no window",
        ));
        assert!(!report.has_errors());
        assert_eq!(report.warnings().count(), 1);
        assert_eq!(report.errors().count(), 0);
    }

    #[test]
    fn one_error_condemns_the_report() {
        let mut report = Report::default();
        report.push(Problem::warning(Code::MissingSchedule, "a", "b"));
        report.push(Problem::error(Code::MissingField, "c", "d"));
        assert!(report.has_errors());
    }

    #[test]
    fn a_problem_reads_as_a_line() {
        let problem = Problem::error(
            Code::DanglingReference,
            "candidates[3].contest_id",
            "no contest with that id is in the bundle",
        );
        assert_eq!(
            problem.to_string(),
            "error: candidates[3].contest_id: no contest with that id is in the bundle"
        );
    }

    #[test]
    fn the_code_survives_serialization() {
        // A front end matches on this rather than on the English.
        let problem = Problem::error(Code::TallyMismatch, "p", "m")
            .about(Some("president"));
        let json = serde_json::to_value(&problem).unwrap();
        assert_eq!(json["code"], "tally_mismatch");
        assert_eq!(json["severity"], "error");
        assert_eq!(json["external_id"], "president");
    }

    #[test]
    fn an_absent_external_id_is_omitted_rather_than_null() {
        let problem = Problem::error(Code::MissingField, "p", "m");
        let json = serde_json::to_value(&problem).unwrap();
        assert!(json.get("external_id").is_none());
    }

    #[test]
    fn a_locator_carries_the_sheet_the_row_and_the_column() {
        let origin = Origin {
            sheet: "Voters".to_string(),
            row: 12,
            column: Some("email".to_string()),
        };
        let problem = Problem::error(Code::MissingField, "p", "m").at(&origin);
        let json = serde_json::to_value(&problem).unwrap();

        assert_eq!(json["at"]["sheet"], "Voters");
        assert_eq!(json["at"]["row"], 12);
        assert_eq!(json["at"]["column"], "email");
    }

    #[test]
    fn a_problem_about_a_whole_sheet_has_no_row() {
        // `Origin` spells this `row: 0`, which a front end would have to be
        // taught. An absent row says it instead, and a screen that points at
        // "row 0" of a spreadsheet is pointing at the headers.
        let problem = Problem::error(Code::ConflictingColumns, "p", "m")
            .at(&Origin::sheet("Voters"));
        let json = serde_json::to_value(&problem).unwrap();

        assert_eq!(json["at"]["sheet"], "Voters");
        assert!(json["at"].get("row").is_none());
    }

    #[test]
    fn a_problem_with_no_locator_serialises_exactly_as_it_did() {
        // The whole field is additive: a plan check and a bundle check are about
        // a plan and a bundle, and neither has a row 12. Their JSON has to be
        // byte-identical to what it was, or every consumer of a report sees a
        // shape change for a feature they do not use.
        let problem = Problem::error(Code::MissingField, "p", "m");
        let json = serde_json::to_value(&problem).unwrap();
        assert!(json.get("at").is_none());
    }

    #[test]
    fn a_rejection_reads_as_the_importer_always_wrote_it() {
        // Every log line and every caller that only prints the error keeps the
        // exact text it had before the problems became structured.
        let mut report = Report::default();
        report.push(Problem::warning(Code::MissingSchedule, "w", "ignored"));
        report.push(Problem::error(
            Code::DanglingReference,
            "contests[0].election_id",
            "points at an election that is not in the bundle",
        ));
        let rejected = Rejected::new("election event bundle", report);
        assert_eq!(
            rejected.to_string(),
            "The election event bundle cannot be imported; 1 problem found:\n  \
             error: contests[0].election_id: points at an election that is not in the bundle"
        );
        assert_eq!(format!("{rejected:?}"), rejected.to_string());
    }

    #[test]
    fn a_file_refused_for_one_reason_says_so_in_the_singular() {
        let rejected = Rejected::one(
            "voters file",
            Problem::error(
                Code::Unreadable,
                "row 3",
                "row 3 could not be read",
            ),
        );
        assert_eq!(rejected.report.problems.len(), 1);
        assert_eq!(
            rejected.to_string(),
            "The voters file cannot be imported; 1 problem found:\n  \
             error: row 3: row 3 could not be read"
        );
        let error: &dyn std::error::Error = &rejected;
        assert!(error.source().is_none());
    }

    #[test]
    fn the_new_codes_serialise_in_snake_case() {
        for (code, name) in [
            (Code::Unreadable, "unreadable"),
            (Code::IncompatibleVersion, "incompatible_version"),
            (Code::IntegrityMismatch, "integrity_mismatch"),
            (Code::PasswordRequired, "password_required"),
            (Code::WrongPassword, "wrong_password"),
            (Code::UnsupportedEncryption, "unsupported_encryption"),
        ] {
            assert_eq!(serde_json::to_value(code).unwrap(), name);
        }
    }

    #[test]
    fn an_old_report_without_a_locator_still_reads() {
        let json = serde_json::json!({
            "severity": "error",
            "code": "missing_field",
            "path": "contests[0].name",
            "message": "it needs a name",
        });
        let problem: Problem = serde_json::from_value(json).unwrap();
        assert!(problem.at.is_none());
    }
}
