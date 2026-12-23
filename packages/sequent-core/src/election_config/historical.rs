// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Reviewed historical seat/precinct SQL plus a supplemental workbook.
//! This versioned profile is deterministic, local and data-only. It deliberately
//! requires decisions the historical files cannot establish: ballot policy,
//! census eligibility and which records outside configured seats are in scope.
//!
//! The SQL may be in the legacy or the documented post-qualification schema
//! ([`SourceSchema`]). The workbook may be a full one, for one dump, or a
//! defaults workbook without an `Elections` sheet, whose elections and areas are
//! derived from the SQL so that one workbook serves any dump.
//!
//! In a full PostQualification workbook, `Elections.election_post` selects the
//! exact SQL polling place. An area may use `Areas.source_name` for the raw
//! historical lookup (barangay, or municipality when the barangay is the post)
//! and `description` for that exact polling place. Its `name` can then be the
//! reviewed jurisdiction or `JURISDICTION - POST`, independently of the SQL
//! spelling. Without `source_name` the legacy name-based join is unchanged.

use super::{
    problem::{Code, Problem, Report},
    sheet::{Origin, Row, Sheet, Workbook},
    sql_dump::{read_mysql_dump, SqlDump, SqlTable, SqlValue},
    xlsx::read_xlsx,
};
use chrono::{DateTime, FixedOffset, NaiveDateTime};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{btree_map::Entry, BTreeMap, BTreeSet};

#[path = "historical_defaults.rs"]
mod defaults;
#[path = "historical_schema.rs"]
mod schema;
#[path = "historical_sql_columns.rs"]
mod sql_columns;
pub use schema::SourceSchema;
pub(crate) use sql_columns::SqlColumnCredentials;

pub use super::historical_locations::PROFILE;
/// The default language of the built-in event and election templates, used for
/// a row whose workbook sets none.
const TEMPLATE_LANGUAGE: &str = "en";
const DEFAULT_LANGUAGE: &str =
    "presentation.language_conf.default_language_code";
const TABLES: &[&str] = &[
    "allbgy",
    "allmun",
    "allprov",
    "candidate",
    "canvass_center",
    "contest",
    "district_type",
    "geographical",
    "party_list",
    "polling_centers",
    "pop",
    "ref_typeboard",
    "seat",
    "trans_route",
    "voters",
];

#[derive(
    Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq,
)]
#[serde(rename_all = "kebab-case")]
pub enum CensusPolicy {
    #[default]
    RequireReviewedMapping,
    ConfigurationOnly,
    /// Import every source voter as the event census, joining each voter to an
    /// in-scope area through the same precinct crosswalk the areas are built from.
    /// Raw source location and status are preserved verbatim; no eligibility is
    /// inferred from them.
    PreserveSourceVoters,
}
#[derive(
    Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq,
)]
#[serde(rename_all = "kebab-case")]
pub enum BallotPolicy {
    #[default]
    RequireReview,
    SeatPluralityAtLarge,
}
#[derive(
    Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq,
)]
#[serde(rename_all = "kebab-case")]
pub enum ScopePolicy {
    #[default]
    RequireCompleteCoverage,
    ConfiguredSeatsOnly,
}
#[derive(
    Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq,
)]
#[serde(rename_all = "kebab-case")]
pub enum PostCoverage {
    #[default]
    RequireCompleteCoverage,
    WorkbookPostsOnly,
}
#[derive(
    Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq,
)]
#[serde(rename_all = "kebab-case")]
pub enum AffiliationPolicy {
    #[default]
    RequireKnownParty,
    PreserveUnresolvedCode,
}
/// What to do with text the dump may have narrowed. mysqldump converts every
/// value to its connection charset and writes `?` for a character that charset
/// cannot hold, so a `?` in a text column declared wider than that charset may
/// be a lost letter; the dump cannot say which.
#[derive(
    Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq,
)]
#[serde(rename_all = "kebab-case")]
pub enum ConnectionCharsetPolicy {
    /// Refuse such values: export again in a charset as wide as the columns.
    #[default]
    RequireLossless,
    /// Import them as written. Bound to the reviewed source files.
    AcceptReplacedCharacters,
}
impl ConnectionCharsetPolicy {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}
/// How a preserved source voter is joined to the area it votes in.
///
/// The join is a named contract rather than an implicit assumption, and the
/// chosen variant is recorded in the event's `import:provenance` decisions.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum VoterAreaJoin {
    /// `voters.(COUNTRY, EMBASSY, PRECINCT)` equals
    /// `pop.(PROV_CODE, MUN_CODE, PRECINCT)` of exactly one in-scope polling row.
    /// A voter matching no in-scope row, or a key shared by rows with different
    /// outcomes, is a visible per-row problem.
    PopulationPrecinctTuple,
    /// `voters.(MAILCOUNTRY, MAILEMBASSY)` equals `pop.(PROV_CODE, MUN_CODE)`,
    /// for the post-qualification schema, whose voters carry no precinct. Every
    /// source row for a voter's location must agree on its area and scope. A
    /// conflicting location is rejected for every voter using it, never guessed.
    MailCountryEmbassy,
    /// A reviewed post-qualification dump also identifies mail offices by
    /// `pop.(MUN_CODE, BRGY_CODE)`. If the ordinary mail key is absent, a
    /// unique in-scope office key with exact source geography can be used.
    /// Known conflicts are never overridden. Requires both source digests.
    PostQualificationMailOfficeCodes,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SourceDigests {
    pub sql_sha256: String,
    pub workbook_sha256: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ElectionMapping {
    pub workbook_row: usize,
    pub seat_rows: Vec<usize>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct AreaMapping {
    pub workbook_row: usize,
    pub precinct_rows: Vec<usize>,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ElectionContext {
    pub workbook_row: usize,
    pub center_rows: Vec<usize>,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrecinctSummary {
    pub source_row: usize,
    pub center_row: usize,
    pub workbook_area_rows: Vec<usize>,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SeatSummary {
    pub source_row: usize,
    pub candidate_rows: usize,
    pub eligible_amount: String,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct HistoricalOptions {
    #[serde(default)]
    pub census: CensusPolicy,
    /// Required when `census` preserves source voters; absent otherwise, so
    /// earlier reviewed decisions keep their exact encoding and digest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voter_area_join: Option<VoterAreaJoin>,
    #[serde(default)]
    pub ballot: BallotPolicy,
    #[serde(default)]
    pub scope: ScopePolicy,
    #[serde(default)]
    pub post_coverage: PostCoverage,
    #[serde(default)]
    pub precinct_coverage: PostCoverage,
    #[serde(default)]
    pub election_mappings: Vec<ElectionMapping>,
    #[serde(default)]
    pub area_mappings: Vec<AreaMapping>,
    pub source_digests: Option<SourceDigests>,
    #[serde(default)]
    pub affiliation: AffiliationPolicy,
    /// Absent unless accepted, so earlier reviewed decisions keep their exact
    /// encoding and digest.
    #[serde(
        default,
        skip_serializing_if = "ConnectionCharsetPolicy::is_default"
    )]
    pub connection_charset: ConnectionCharsetPolicy,
    /// Offset for timezone-less historical Excel dates. No implicit local timezone.
    pub schedule_offset_minutes: Option<i32>,
    /// Whether each resolved election gets an ERT test twin (see
    /// [`add_test_twins`]). Absent unless chosen, so earlier reviewed
    /// decisions keep their exact encoding and digest.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ert_test_elections: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub profile: String,
    pub source_schema: SourceSchema,
    pub sql_sha256: String,
    pub workbook_sha256: String,
    /// The workbook was a defaults workbook: elections and areas came from the
    /// SQL.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub defaults_workbook: bool,
    pub source_rows: BTreeMap<String, usize>,
    pub generated_rows: BTreeMap<String, usize>,
    pub selected_candidates: usize,
    pub outside_scope_candidates: usize,
    pub excluded_voters: usize,
    pub preserved_voters: usize,
    pub excluded_polling_centers: usize,
    pub excluded_precinct_rows: usize,
    pub election_contexts: Vec<ElectionContext>,
    pub seats: Vec<SeatSummary>,
    pub precincts: Vec<PrecinctSummary>,
    pub area_workbook_rows: Vec<usize>,
    pub decisions_sha256: String,
    pub unresolved_affiliations: usize,
    /// Binary cells remain in the unmodified source; never coerced to text.
    pub opaque_binary_values: usize,
    /// Official voters whose area holds elections of more than one Post and
    /// whose supplemental `authorized-election-ids` was therefore kept; every
    /// other official voter's is dropped, so the area decides (meta#15602).
    #[serde(skip_serializing_if = "is_zero")]
    pub multi_post_restricted_voters: usize,
}

fn is_zero(count: &usize) -> bool {
    *count == 0
}
#[derive(Debug)]
pub struct Adapted {
    pub workbook: Workbook,
    pub summary: Summary,
}
#[derive(Debug)]
pub struct Refused {
    pub summary: Summary,
    pub report: Report,
}

fn problem(
    table: &str,
    row: usize,
    column: &str,
    code: Code,
    message: &str,
) -> Problem {
    Problem::error(
        code,
        format!("SQL table {table} row {} column {column}", row + 1),
        message,
    )
}
/// How many characters a charset can hold, in order; `None` for one this
/// profile does not read.
fn charset_width(charset: &str) -> Option<u8> {
    match charset.to_ascii_lowercase().as_str() {
        "ascii" => Some(0),
        "latin1" => Some(1),
        "utf8" | "utf8mb3" => Some(2),
        "utf8mb4" => Some(3),
        _ => None,
    }
}
/// Text values that may have lost characters: a `?` in a text column declared
/// in a wider charset than the connection charset its rows were written in.
/// One problem per column, at its first such row. Binary columns are never
/// converted, and a dump without `SET NAMES` was not converted either.
fn replaced_characters(dump: &SqlDump) -> Report {
    const TEXT: [&str; 8] = [
        "char",
        "varchar",
        "tinytext",
        "text",
        "mediumtext",
        "longtext",
        "enum",
        "set",
    ];
    let mut report = Report::default();
    for (name, table) in &dump.tables {
        let Some(written) = table.data_charset.as_deref() else {
            continue;
        };
        let Some(width) = charset_width(written) else {
            continue;
        };
        for (index, column) in table.columns.iter().enumerate() {
            if !table
                .column_types
                .get(column)
                .is_some_and(|t| TEXT.contains(&t.as_str()))
            {
                continue;
            }
            let Some(declared) =
                table.column_charsets.get(column).or(table.charset.as_ref())
            else {
                continue;
            };
            if charset_width(declared).is_none_or(|w| w <= width) {
                continue;
            }
            let suspect: Vec<usize> = (0..table.rows.len())
                .filter(|&row| {
                    matches!(table.rows[row].get(index),
                        Some(SqlValue::Bytes(b)) if b.contains(&b'?'))
                })
                .collect();
            if let Some(&first) = suspect.first() {
                report.push(problem(
                    name,
                    first,
                    column,
                    Code::NotApproved,
                    &format!(
                        "{} value(s) contain '?', which mysqldump writes for characters a {written} connection cannot hold in this {} column; export again with --default-character-set=utf8mb4, or review and accept the replaced characters",
                        suspect.len(),
                        declared.to_ascii_lowercase(),
                    ),
                ));
            }
        }
    }
    report
}
fn fail(summary: Summary, p: Problem) -> Refused {
    let mut report = Report::default();
    report.push(p);
    Refused { summary, report }
}

/// Adapt the declared profile into the existing authoring model. Callers use the
/// same `build`, `validate` and `archive::zip` as every other native import.
pub fn adapt(
    sql: &[u8],
    xlsx: &[u8],
    options: &HistoricalOptions,
) -> Result<Adapted, Refused> {
    adapt_with_sql_column_credentials(sql, xlsx, options, None)
}

pub(crate) fn adapt_with_sql_column_credentials(
    sql: &[u8],
    xlsx: &[u8],
    options: &HistoricalOptions,
    credentials: Option<&SqlColumnCredentials>,
) -> Result<Adapted, Refused> {
    let mut summary = Summary {
        profile: PROFILE.into(),
        sql_sha256: format!("{:x}", Sha256::digest(sql)),
        workbook_sha256: format!("{:x}", Sha256::digest(xlsx)),
        ..Summary::default()
    };
    let mut dump = read_mysql_dump(sql).map_err(|e| {
        fail(
            summary.clone(),
            Problem::error(
                Code::Unreadable,
                format!("SQL line {}", e.line),
                e.code,
            ),
        )
    })?;
    summary.source_rows = dump
        .tables
        .iter()
        .map(|(name, table)| (name.clone(), table.rows.len()))
        .collect();
    summary.opaque_binary_values = dump
        .tables
        .values()
        .map(|t| {
            t.rows
                .iter()
                .flat_map(|r| r.iter())
                .filter(|v| matches!(v, SqlValue::Bytes(b) if std::str::from_utf8(b).is_err()))
                .count()
        })
        .sum();
    let mut workbook = read_workbook(xlsx, &summary)?;
    if let Some(sheet) = workbook.take_sheet(sql_columns::SHEET_KEY) {
        sql_columns::decrypt(&mut dump, &sheet, credentials)
            .map_err(|problem| fail(summary.clone(), problem))?;
    }
    if options.connection_charset == ConnectionCharsetPolicy::RequireLossless {
        let report = replaced_characters(&dump);
        if !report.problems.is_empty() {
            return Err(Refused {
                summary: summary.clone(),
                report,
            });
        }
    }
    let (dump, source_schema) =
        schema::normalize(dump).map_err(|p| fail(summary.clone(), p))?;
    summary.source_schema = source_schema;
    if options.voter_area_join
        == Some(VoterAreaJoin::PostQualificationMailOfficeCodes)
    {
        check_mail_office_decision(options, &summary)
            .map_err(|problem| fail(summary.clone(), problem))?;
    }
    let (workbook, derived) = if defaults::is_defaults(&workbook) {
        summary.defaults_workbook = true;
        let derived = defaults::derive(&dump, &workbook).map_err(|p| {
            fail(
                summary.clone(),
                schema::source_names(p.into(), source_schema)
                    .problems
                    .remove(0),
            )
        })?;
        (
            derived.workbook,
            Some((derived.areas_by_precinct, derived.schedule_rows)),
        )
    } else {
        (workbook, None)
    };
    // Enums, strings and numbers only: encoding them cannot fail.
    summary.decisions_sha256 = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(options).unwrap_or_default())
    );
    let dates = || {
        let dates = historical_dates(xlsx, options.schedule_offset_minutes)?;
        Ok(match &derived {
            // A derived schedule row takes the date of the row it came from.
            Some((_, rows)) => rows
                .iter()
                .enumerate()
                .filter_map(|(i, source)| {
                    dates.get(source).map(|date| (i + 2, date.clone()))
                })
                .collect(),
            None => dates,
        })
    };
    let result = map(
        &dump,
        &workbook,
        dates,
        derived.as_ref().map(|(areas, _)| areas),
        options,
        &mut summary,
    );
    result
        .map(|workbook| Adapted {
            workbook,
            summary: summary.clone(),
        })
        .map_err(|report| Refused {
            summary,
            report: schema::source_names(report, source_schema),
        })
}

fn check_mail_office_decision(
    options: &HistoricalOptions,
    summary: &Summary,
) -> Result<(), Problem> {
    if summary.source_schema != SourceSchema::PostQualification
        || options.census != CensusPolicy::PreserveSourceVoters
    {
        return Err(Problem::error(
            Code::InvalidValue,
            "historical decisions voterAreaJoin",
            "reviewed mail office codes require a post-qualification dump and preserve-source-voters",
        ));
    }
    let digests = options.source_digests.as_ref().ok_or_else(|| {
        Problem::error(
            Code::NotApproved,
            "historical decisions sourceDigests",
            "reviewed mail office codes must be bound to both source-file hashes",
        )
    })?;
    if digests.sql_sha256 != summary.sql_sha256
        || digests.workbook_sha256 != summary.workbook_sha256
    {
        return Err(Problem::error(
            Code::IntegrityMismatch,
            "historical decisions sourceDigests",
            "decisions describe different source bytes",
        ));
    }
    Ok(())
}

/// Read a supplemental workbook within the source limits.
fn read_workbook(xlsx: &[u8], summary: &Summary) -> Result<Workbook, Refused> {
    if xlsx.len() > 32 * 1024 * 1024 {
        return Err(fail(
            summary.clone(),
            Problem::error(
                Code::Unreadable,
                "workbook",
                "workbook exceeds the 32 MiB source limit",
            ),
        ));
    }
    let mut zipped =
        zip::ZipArchive::new(std::io::Cursor::new(xlsx)).map_err(|_| {
            fail(
                summary.clone(),
                Problem::error(
                    Code::Unreadable,
                    "workbook",
                    "workbook is not a readable ZIP container",
                ),
            )
        })?;
    if zipped.len() > 1024 {
        return Err(fail(
            summary.clone(),
            Problem::error(
                Code::Unreadable,
                "workbook",
                "workbook exceeds the member limit",
            ),
        ));
    }
    let mut expanded = 0u64;
    for i in 0..zipped.len() {
        let member = zipped.by_index(i).map_err(|_| {
            fail(
                summary.clone(),
                Problem::error(
                    Code::Unreadable,
                    "workbook",
                    "workbook ZIP metadata is invalid",
                ),
            )
        })?;
        expanded = expanded
            .checked_add(member.size())
            .filter(|n| *n <= 64 * 1024 * 1024)
            .ok_or_else(|| {
                fail(
                    summary.clone(),
                    Problem::error(
                        Code::Unreadable,
                        "workbook",
                        "workbook exceeds the 64 MiB expanded limit",
                    ),
                )
            })?;
    }
    read_xlsx(xlsx).map_err(|p| fail(summary.clone(), p))
}

struct Data<'a> {
    name: &'a str,
    table: &'a SqlTable,
}
impl<'a> Data<'a> {
    fn new(
        dump: &'a SqlDump,
        name: &'a str,
        columns: &[&str],
    ) -> Result<Self, Problem> {
        let table = dump.tables.get(name).ok_or_else(|| {
            problem(
                name,
                0,
                "schema",
                Code::MissingField,
                "required source table is absent",
            )
        })?;
        for column in columns {
            if !table.columns.iter().any(|c| c == column) {
                return Err(problem(
                    name,
                    0,
                    column,
                    Code::MissingField,
                    "required source column is absent",
                ));
            }
        }
        Ok(Self { name, table })
    }
    /// A PICTURE BLOB bypasses the connection charset entirely. Absence is
    /// normal in older schemas and in reconstructed demo dumps.
    fn picture(
        &self,
        row: usize,
        index: Option<usize>,
        budget: &mut super::workbook_photo::SqlBudget,
    ) -> Result<Option<super::workbook_photo::PreparedPhoto>, Problem> {
        let Some(raw) = index
            .and_then(|i| self.table.rows[row].get(i))
            .and_then(SqlValue::as_bytes)
        else {
            return Ok(None);
        };
        if raw.is_empty() {
            return Ok(None);
        }
        let invalid = |why: &str| {
            problem(self.name, row, "PICTURE", Code::InvalidValue, why)
                .id("candidate.sql-photo")
        };
        if !matches!(
            self.table.column_types.get("PICTURE").map(String::as_str),
            Some("tinyblob" | "blob" | "mediumblob" | "longblob")
        ) {
            return Err(invalid("nonempty PICTURE must be declared as a BLOB"));
        }
        budget.decode(raw).map(Some).map_err(invalid)
    }
    /// A name as the ballot shows it, unchanged; a blank one is refused rather
    /// than shown as `-`.
    fn name(&self, row: usize, column: &str) -> Result<String, Problem> {
        let name = self.text(row, column)?;
        if name.trim().is_empty() {
            return Err(problem(
                self.name,
                row,
                column,
                Code::MissingField,
                "source name is blank",
            ));
        }
        Ok(name)
    }
    fn text(&self, row: usize, column: &str) -> Result<String, Problem> {
        let index = self
            .table
            .columns
            .iter()
            .position(|c| c == column)
            .ok_or_else(|| {
                problem(
                    self.name,
                    row,
                    column,
                    Code::MissingField,
                    "source column is absent",
                )
            })?;
        let bytes = match self.table.rows.get(row).and_then(|r| r.get(index)) {
            Some(SqlValue::DecryptedText(text)) => return Ok(text.clone()),
            Some(SqlValue::Bytes(bytes)) => bytes,
            Some(SqlValue::Null) | None => {
                return Err(problem(
                    self.name,
                    row,
                    column,
                    Code::MissingField,
                    "source value is null",
                ));
            }
        };
        // mysqldump converts every value to its connection charset, so that is
        // what the bytes are in; the declared column charset only describes
        // storage. A dump that never declared one is read by the declaration.
        let charset = self
            .table
            .data_charset
            .as_ref()
            .or(self.table.column_charsets.get(column))
            .or(self.table.charset.as_ref())
            .map(String::as_str)
            .unwrap_or("ascii");
        let text = match charset.to_ascii_lowercase().as_str() {
            "utf8" | "utf8mb3" | "utf8mb4" | "ascii" => {
                std::str::from_utf8(bytes).map(str::to_owned).map_err(|_| {
                    problem(
                        self.name,
                        row,
                        column,
                        Code::InvalidValue,
                        "source text does not match its declared charset",
                    )
                })?
            }
            "latin1" => bytes.iter().map(|&b| latin1(b)).collect(),
            _ => {
                return Err(problem(
                    self.name,
                    row,
                    column,
                    Code::InvalidValue,
                    "source charset is unsupported by this profile",
                ))
            }
        };
        Ok(text)
    }
    fn optional(
        &self,
        row: usize,
        column: &str,
    ) -> Result<Option<String>, Problem> {
        let index = self
            .table
            .columns
            .iter()
            .position(|c| c == column)
            .ok_or_else(|| {
                problem(
                    self.name,
                    row,
                    column,
                    Code::MissingField,
                    "source column is absent",
                )
            })?;
        if self.table.rows[row][index] == SqlValue::Null {
            return Ok(None);
        }
        self.text(row, column).map(Some)
    }
    fn index(&self, column: &str) -> Result<BTreeMap<String, usize>, Problem> {
        let mut index = BTreeMap::new();
        for row in 0..self.table.rows.len() {
            if index.insert(self.text(row, column)?, row).is_some() {
                return Err(problem(
                    self.name,
                    row,
                    column,
                    Code::DuplicateId,
                    "source lookup key is duplicated",
                ));
            }
        }
        Ok(index)
    }
    fn lookup(
        &self,
        index: &BTreeMap<String, usize>,
        key: &str,
        row: usize,
        column: &str,
    ) -> Result<usize, Problem> {
        index.get(key).copied().ok_or_else(|| {
            problem(
                self.name,
                row,
                column,
                Code::DanglingReference,
                "source reference has no matching row",
            )
        })
    }
}

/// Resolve an explicit precinct cluster as written. When it is SQL NULL, some
/// COMELEC dumps still provide the exact barangay and its city in the geography
/// table. The barangay key has no extra zero; the transmission route key does.
fn precinct_barangay(
    populations: &Data<'_>,
    pop: usize,
    barangays: &Data<'_>,
    by_id: &BTreeMap<String, usize>,
) -> Result<usize, Problem> {
    const CLUSTER: &str = "CLUSTERPOLLCENTER";
    if let Some(explicit) = populations.optional(pop, CLUSTER)? {
        return barangays.lookup(by_id, &explicit, pop, CLUSTER);
    }

    let geography_code =
        |column| precinct_geography_code(populations, pop, column);
    let city = format!(
        "{}{}",
        geography_code("PROV_CODE")?,
        geography_code("MUN_CODE")?
    );
    let id = format!("{city}{}", geography_code("BRGY_CODE")?);
    // by_id already refuses every duplicate ID_BARANGAY in the source.
    let row = by_id.get(&id).copied().ok_or_else(|| {
        problem(
            "pop",
            pop,
            CLUSTER,
            Code::DanglingReference,
            "NULL precinct cluster has no exact allbgy.ID_BARANGAY match",
        )
    })?;
    if barangays.text(row, "ID_CITY")? != city {
        return Err(problem(
            "pop",
            pop,
            CLUSTER,
            Code::ConflictingColumns,
            "inferred barangay's allbgy.ID_CITY disagrees with the precinct city",
        ));
    }
    Ok(row)
}

fn precinct_geography_code(
    populations: &Data<'_>,
    pop: usize,
    column: &str,
) -> Result<String, Problem> {
    let value = populations.text(pop, column)?;
    if value.trim().is_empty() {
        return Err(problem(
            "pop",
            pop,
            column,
            Code::MissingField,
            "source geography code is blank",
        ));
    }
    Ok(value)
}

/// Find the source station without rewriting it. Only the post-qualification
/// schema can use a corroborated city + cluster OVCS route on a legacy miss.
fn precinct_route(
    populations: &Data<'_>,
    pop: usize,
    city: &str,
    routes: &Data<'_>,
    by_source: &BTreeMap<String, usize>,
    schema: SourceSchema,
) -> Result<usize, Problem> {
    let barangay = populations.text(pop, "BRGY_CODE")?;
    let legacy_key = format!("{city}0{barangay}");
    let legacy = routes.lookup(by_source, &legacy_key, pop, "TRANS_SOURCE_ID");
    if legacy.is_ok() || schema != SourceSchema::PostQualification {
        return legacy;
    }

    for column in ["PROV_CODE", "MUN_CODE", "BRGY_CODE"] {
        precinct_geography_code(populations, pop, column)?;
    }
    let cluster_number = |column| {
        let value = populations.text(pop, column)?;
        value
            .parse::<u16>()
            .ok()
            .filter(|number| {
                *number <= 9999 && value.bytes().all(|b| b.is_ascii_digit())
            })
            .ok_or_else(|| {
                problem(
                    "pop",
                    pop,
                    column,
                    Code::InvalidValue,
                    "expected a numeric cluster representable in four digits",
                )
            })
    };
    let conflicting = |column, message| {
        problem("pop", pop, column, Code::ConflictingColumns, message)
    };
    let cluster = cluster_number("CLUSTER")?;
    if cluster_number("GROUPNUMBER")? != cluster {
        return Err(conflicting(
            "GROUPNUMBER",
            "GROUPNUMBER disagrees with CLUSTER",
        ));
    }
    let cluster = format!("{cluster:04}");
    let precinct = populations.text(pop, "CLUSTEREDPRECINCT")?;
    let valid_length = match precinct.as_bytes() {
        [_, _, _, _] => true,
        [_, _, _, _, suffix] => suffix.is_ascii_uppercase(),
        _ => false,
    };
    if !valid_length || precinct.get(..4) != Some(cluster.as_str()) {
        return Err(conflicting(
            "CLUSTEREDPRECINCT",
            "CLUSTEREDPRECINCT must be the same four-digit cluster followed by at most one uppercase ASCII letter",
        ));
    }
    if populations.text(pop, "CODE")? != format!("{city}{barangay}{precinct}") {
        return Err(conflicting(
            "CODE",
            "CODE disagrees with the precinct geography and CLUSTEREDPRECINCT",
        ));
    }

    let key = format!("{city}{cluster}");
    let row = routes.lookup(by_source, &key, pop, "TRANS_SOURCE_ID")?;
    // The post-qualification schema normalizes TYPE to MACHINE_TYPE. A
    // city-only CCS row is neither looked up nor accepted as an OVCS route.
    if routes.text(row, "MACHINE_TYPE")? != "OVCS" {
        return Err(problem(
            "trans_route",
            row,
            "MACHINE_TYPE",
            Code::InvalidValue,
            "post-qualification cluster route must have type OVCS",
        ));
    }
    Ok(row)
}

fn latin1(byte: u8) -> char {
    // MySQL's latin1 uses Windows-1252 in the 0x80–0x9f range.
    const C1: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ',
        '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—',
        '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
    ];
    if (0x80..=0x9f).contains(&byte) {
        C1[(byte - 0x80) as usize]
    } else {
        char::from(byte)
    }
}
fn rows_sheet(name: &str, rows: Vec<Row>) -> Sheet {
    Sheet {
        name: name.into(),
        key: super::sheet::normalise_sheet_name(name),
        // Every row's columns: a derived area may carry one the first lacks.
        headers: rows.iter().fold(Vec::new(), |mut headers, r| {
            for (k, _) in &r.cells {
                if !headers.contains(k) {
                    headers.push(k.clone());
                }
            }
            headers
        }),
        rows,
    }
}
fn row(name: &str, number: usize, cells: Vec<(&str, Value)>) -> Row {
    Row {
        sheet: name.into(),
        number: number + 2,
        cells: cells.into_iter().map(|(k, v)| (k.into(), v)).collect(),
    }
}
/// The source contest whose candidates are party-list organizations, by its
/// exact `contest.POSTNAME` (COMELEC post code 11).
const PARTY_LIST_POSTNAME: &str = "PARTY LIST";

/// The MIRU affiliation keys a party-list organization's candidate row
/// carries empty.
const PARTY_LIST_NO_AFFILIATION: [&str; 3] = [
    "annotations.miru:candidate-affiliation-id",
    "annotations.miru:candidate-affiliation-registered-name",
    "annotations.miru:candidate-affiliation-party",
];

/// Whether `postname` is the party-list contest; only its exact name.
fn is_party_list(postname: &str) -> bool {
    postname.trim() == PARTY_LIST_POSTNAME
}

/// Whether a source value is present but blank: not NULL, not a code.
fn explicitly_blank(value: Option<&str>) -> bool {
    value.is_some_and(|value| value.trim().is_empty())
}

fn set(row: &mut Row, column: &str, value: Value) {
    row.cells.retain(|(c, _)| c != column);
    row.cells.push((column.into(), value));
}
fn text(row: &Row, column: &str) -> Result<String, Problem> {
    match row.get(column) {
        Some(Value::String(s)) if !s.trim().is_empty() => Ok(s.clone()),
        Some(Value::Number(n)) => Ok(n.to_string()),
        _ => Err(Problem::error(
            Code::MissingField,
            row.origin(Some(column)).to_string(),
            "required workbook value is absent",
        )
        .at(&row.origin(Some(column)))),
    }
}
/// Where the importer keeps a text in one language: event, election, contest
/// and candidate rows have no plain `name` column since names moved into
/// `presentation`, and the Admin Portal edits descriptions there too.
fn localized(language: &str, field: &str) -> String {
    format!("presentation.i18n.{language}.{field}")
}
/// The language a row's portals fall back to.
fn default_language(row: &Row) -> String {
    text(row, DEFAULT_LANGUAGE).unwrap_or_else(|_| TEMPLATE_LANGUAGE.into())
}
/// Moves a workbook row's plain `name` into its default language and copies its
/// plain `description` there, keeping translations the row already has. A row
/// may carry both forms of either only when they agree, and must end up with a
/// name in its default language.
fn localize(row: &mut Row) -> Result<String, Problem> {
    let language = default_language(row);
    let name = localized(&language, "name");
    let origin = row.origin(Some("name"));
    adopt(row, "name", &name)?;
    row.cells.retain(|(column, _)| column != "name");
    if text(row, &name).is_err() {
        return Err(Problem::error(
            Code::MissingField,
            origin.to_string(),
            format!("a name is required in name or {name}"),
        )
        .at(&origin));
    }
    adopt(row, "description", &localized(&language, "description"))?;
    Ok(language)
}
fn adopt(row: &mut Row, plain: &str, column: &str) -> Result<(), Problem> {
    let Ok(value) = text(row, plain) else {
        return Ok(());
    };
    match text(row, column) {
        Ok(localized) if localized != value => {
            let origin = row.origin(Some(plain));
            Err(Problem::error(
                Code::ConflictingColumns,
                origin.to_string(),
                format!("{plain} and {column} differ; make them agree"),
            )
            .at(&origin))
        }
        Ok(_) => Ok(()),
        Err(_) => {
            set(row, column, json!(value));
            Ok(())
        }
    }
}
fn workbook_index(
    rows: &[Row],
    column: &str,
) -> Result<BTreeMap<String, usize>, Problem> {
    let mut index = BTreeMap::new();
    for (i, row) in rows.iter().enumerate() {
        if index.insert(text(row, column)?, i).is_some() {
            return Err(Problem::error(
                Code::DuplicateId,
                row.origin(Some(column)).to_string(),
                "workbook lookup value is duplicated",
            )
            .at(&row.origin(Some(column))));
        }
    }
    Ok(index)
}
/// A historical full workbook can state a display name independently of SQL.
/// The post is part of that lookup: the same raw area can serve two posts.
/// Without a source_name the original, exact name-only contract still applies.
#[derive(Default)]
struct FullAreaIndex {
    named: BTreeMap<String, usize>,
    qualified: BTreeMap<String, BTreeMap<String, usize>>,
}
impl FullAreaIndex {
    fn new(rows: &[Row], schema: SourceSchema) -> Result<Self, Problem> {
        let mut out = Self::default();
        for (i, r) in rows.iter().enumerate() {
            let name = text(r, "name")?;
            let qualified = r.get("source_name").is_some();
            let (duplicate, column) = if qualified {
                let origin = r.origin(Some("source_name"));
                if schema != SourceSchema::PostQualification {
                    return Err(Problem::error(
                        Code::InvalidValue,
                        origin.to_string(),
                        "source_name requires a full post-qualification workbook",
                    ).at(&origin));
                }
                let post = text(r, "description")?;
                if let Some((_, label)) = name.split_once(" - ") {
                    if format_embassy(label) != format_embassy(&post) {
                        let origin = r.origin(Some("name"));
                        return Err(Problem::error(
                            Code::ConflictingColumns, origin.to_string(),
                            "the post in the area display name differs from description",
                        ).at(&origin));
                    }
                }
                (
                    out.qualified
                        .entry(text(r, "source_name")?)
                        .or_default()
                        .insert(post, i)
                        .is_some(),
                    "source_name",
                )
            } else {
                (out.named.insert(name, i).is_some(), "name")
            };
            if duplicate {
                let origin = r.origin(Some(column));
                return Err(Problem::error(
                    Code::DuplicateId,
                    origin.to_string(),
                    "workbook area lookup value is duplicated",
                )
                .at(&origin));
            }
        }
        Ok(out)
    }
    fn lookup(
        &self,
        source: &str,
        post: &str,
    ) -> Result<Option<usize>, Problem> {
        let qualified =
            self.qualified.get(source).and_then(|posts| posts.get(post));
        match (qualified, self.named.get(source)) {
            (Some(_), Some(_)) => Err(Problem::error(
                Code::ConflictingColumns,
                "sheet Areas column source_name",
                "a qualified source_name/post and a legacy name both match this precinct",
            )),
            (a,b) => Ok(a.or(b).copied()),
        }
    }
}
fn historical_annotations(
    row: &mut Row,
    columns: &[(&str, &str)],
) -> Result<(), Problem> {
    for (source, target) in columns {
        if row.get(source).is_some() {
            let value = text(row, source)?;
            row.cells.retain(|(key, _)| key != source);
            set(row, target, json!(value));
        }
    }
    Ok(())
}
/// A template editor preview tab (meta#15637): `SampleData`, its compact
/// ballot alias `SampleDataBallot` (Beyond #1536), or `SampleData-<suffix>`
/// such as `SampleData-ballot-marked`, matched the way the editor names them
/// (trimmed, any case). It holds preview values only, so the conversion
/// neither refuses nor imports it; any other unknown tab, including a near
/// miss like `SampleDatas` or another `SampleData<word>`, is still refused.
fn is_template_sample_tab(name: &str) -> bool {
    let name = name.trim().to_lowercase();
    name == "sampledata"
        || name == "sampledataballot"
        || name
            .strip_prefix("sampledata-")
            .is_some_and(|suffix| !suffix.trim().is_empty())
}

/// Sheets the dump has nothing to say about, carried to the build as they are:
/// the same sheets, with the same columns, as any import workbook's.
const PASSED_THROUGH: &[&str] = &[
    "templates",
    "reports",
    "adminusers",
    "permissions",
    "contacts",
    "trustees",
    "ceremony",
    "milestones",
    "messages",
    "notes",
    // The tenant's message templates (meta#15596): the build reads them the
    // same from a converted workbook as from any other (meta#15610).
    super::sheet::SHEET_MESSAGE_TEMPLATES,
    super::signing_sheet::SHEET_SIGNING_RULES,
    super::signing_sheet::SHEET_SIGNING_CHECKS,
    super::signing_sheet::SHEET_APPROVAL_MATRIX,
    super::signing_sheet::SHEET_SIGNING_NOTICES,
    // The delivery project plan, carried as the author wrote it; the build
    // validates it and emits `projects_tasks.json`. Never folded into the
    // generated `ScheduledEvents`: it schedules nothing in the election.
    super::project_tasks::SHEET_PROJECT_TASKS,
];
/// What a test twin's external id adds to its original's.
pub(crate) const TEST_TWIN_ID_SUFFIX: &str = ":test";
/// What a test twin's alias and display names are followed by.
pub(crate) const TEST_TWIN_NAME_SUFFIX: &str = " TEST";
/// The annotation naming the election a test twin copies: the machine-readable
/// classification of a twin, never its name.
pub(crate) const TEST_TWIN_OF: &str = "annotations.test_copy_of";
/// The suffix of the legacy TEST label `<LABEL>-TEST` that test twins
/// carried before meta#15602. Twins now carry their Post's own label; the
/// suffix is only read, so a package built before still finds its Post
/// (windmill's `post_scope::TEST_LABEL_SUFFIX`, which this must equal).
pub(crate) const TEST_TWIN_LABEL_SUFFIX: &str = "-TEST";
/// An election's permission label: one text, never a list.
const ELECTION_LABEL: &str = "permission_label";

/// Whether `label` is one permission label: no `|`, which separates an
/// administrator's labels in a package, no `"` or `\`, which the Hasura
/// claim's quoting of each label does not escape, and no control character.
/// A label that is not one could be read back as several. Windmill's
/// `post_scope::is_atomic_label` is the same rule at import.
pub(crate) fn is_atomic_label(label: &str) -> bool {
    !label
        .chars()
        .any(|c| matches!(c, '|' | '"' | '\\') || c.is_control())
}

fn twin_id(id: &str) -> String {
    format!("{id}{TEST_TWIN_ID_SUFFIX}")
}

fn suffixed(value: &Value) -> Value {
    match value {
        Value::String(text) if !text.trim().is_empty() => {
            json!(format!("{text}{TEST_TWIN_NAME_SUFFIX}"))
        }
        other => other.clone(),
    }
}

/// A twin election's names: its alias, and each language's name and alias,
/// whether written as dotted columns or inside a `presentation` document.
fn twin_names(election: &mut Row) -> Result<(), Problem> {
    for (column, value) in election.cells.iter_mut() {
        let name = column == "alias"
            || (column.starts_with("presentation.i18n.")
                && (column.ends_with(".name") || column.ends_with(".alias")));
        if name {
            *value = suffixed(value);
        }
    }
    let Some(presentation) = election.get("presentation").cloned() else {
        return Ok(());
    };
    let (mut document, as_text) = match presentation {
        Value::String(text) if text.trim().is_empty() => return Ok(()),
        Value::String(text) => (
            serde_json::from_str::<Value>(&text).map_err(|_| {
                let origin = election.origin(Some("presentation"));
                Problem::error(
                    Code::InvalidValue,
                    origin.to_string(),
                    "the election's presentation is not a JSON document",
                )
                .at(&origin)
            })?,
            true,
        ),
        Value::Null => return Ok(()),
        other => (other, false),
    };
    if let Some(i18n) = document.get_mut("i18n").and_then(Value::as_object_mut)
    {
        for texts in i18n.values_mut().filter_map(Value::as_object_mut) {
            for key in ["name", "alias"] {
                if let Some(value) = texts.get_mut(key) {
                    *value = suffixed(value);
                }
            }
        }
    }
    let written = if as_text {
        json!(document.to_string())
    } else {
        document
    };
    set(election, "presentation", written);
    Ok(())
}

/// A twin election's permission label: its original's, trimmed, unchanged.
/// A TEST election carries its Post's own label, never a label of its own,
/// so whoever administers the Post sees both elections and no separate TEST
/// label exists to grant (meta#15602). An unlabelled election's twin stays
/// unlabelled. A label that is not one atomic label ([`is_atomic_label`]) is
/// refused: it could be read back as several.
fn twin_label(election: &mut Row) -> Result<(), Problem> {
    const ONE_TEXT: &str = "an election's permission label is one text";
    let origin = election.origin(Some(ELECTION_LABEL));
    let invalid = |message: &str| {
        Problem::error(Code::InvalidValue, origin.to_string(), message)
            .at(&origin)
    };
    let label = match election.get(ELECTION_LABEL) {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => Some(text.trim().to_string()),
        Some(Value::Number(number)) => Some(number.to_string()),
        Some(_) => return Err(invalid(ONE_TEXT)),
    };
    let Some(label) = label.filter(|label| !label.is_empty()) else {
        return Ok(());
    };
    if !is_atomic_label(&label) {
        return Err(invalid(
            "an election's permission label is one label: it may not hold '|', '\"' or '\\', which separate or quote labels, or a control character",
        ));
    }
    set(election, ELECTION_LABEL, json!(label));
    Ok(())
}

/// Adds an ERT test twin of every resolved election, after the canonical
/// Post, area and seat resolution so the source's raw rows are never
/// duplicated. Each twin is the resolved graph again under deterministic ids:
/// election `E` becomes `E:test`, named with [`TEST_TWIN_NAME_SUFFIX`] and
/// annotated [`TEST_TWIN_OF`]; each of its contests `C` becomes `C:test`
/// with the same area links, and each candidate moves with its contest.
/// Each election's schedule rows are copied to its twin, and a schedule row
/// of no election is the event's: it stays once. Each twin carries its
/// original's label, the Post's ([`twin_label`]), so no administrator needs
/// another label to see it (meta#15602).
fn add_test_twins(
    elections: &mut BTreeMap<String, Row>,
    contests: &mut BTreeMap<String, Row>,
    candidates: &mut BTreeMap<String, Row>,
    links: &mut BTreeMap<(String, String), Row>,
    schedules: &mut Vec<Row>,
) -> Result<(), Problem> {
    let collision = |id: &str| {
        Problem::error(
            Code::DuplicateId,
            "ERT test elections",
            format!("the test twin id '{id}' is already a configured id"),
        )
    };
    let originals: Vec<(String, Row)> = elections
        .iter()
        .map(|(id, row)| (id.clone(), row.clone()))
        .collect();
    let mut contest_twins = BTreeMap::new();
    for (id, original) in &originals {
        if original.get(TEST_TWIN_OF).is_some() {
            let origin = original.origin(Some(TEST_TWIN_OF));
            return Err(Problem::error(
                Code::ConflictingColumns,
                origin.to_string(),
                "test twins are generated; an election may not declare one",
            )
            .at(&origin));
        }
        let twin = twin_id(id);
        if elections.contains_key(&twin) {
            return Err(collision(&twin));
        }
        let mut row = original.clone();
        set(&mut row, "external_id", json!(twin));
        twin_names(&mut row)?;
        twin_label(&mut row)?;
        set(&mut row, TEST_TWIN_OF, json!(id));
        elections.insert(twin, row);
    }
    let election_twins: BTreeMap<String, String> = originals
        .iter()
        .map(|(id, _)| (id.clone(), twin_id(id)))
        .collect();
    let original_contests: Vec<(String, Row)> = contests
        .iter()
        .map(|(id, row)| (id.clone(), row.clone()))
        .collect();
    for (id, original) in original_contests {
        let Some(election) = original
            .text("election.external_id")
            .and_then(|election| election_twins.get(election))
        else {
            continue;
        };
        let twin = twin_id(&id);
        if contests.contains_key(&twin) {
            return Err(collision(&twin));
        }
        let mut row = original.clone();
        set(&mut row, "external_id", json!(twin));
        set(&mut row, "election.external_id", json!(election));
        contests.insert(twin.clone(), row);
        contest_twins.insert(id, twin);
    }
    let original_candidates: Vec<Row> = candidates.values().cloned().collect();
    for original in original_candidates {
        let (Some(contest), Some(id)) = (
            original.text("contest.external_id"),
            original.text("external_id"),
        ) else {
            continue;
        };
        let Some(twin_contest) = contest_twins.get(contest) else {
            continue;
        };
        let twin = match id.strip_prefix(contest) {
            Some(rest) => format!("{twin_contest}{rest}"),
            None => twin_id(id),
        };
        if candidates.contains_key(&twin) {
            return Err(collision(&twin));
        }
        let mut row = original.clone();
        set(&mut row, "external_id", json!(twin));
        set(&mut row, "contest.external_id", json!(twin_contest));
        candidates.insert(twin, row);
    }
    let original_links: Vec<((String, String), Row)> = links
        .iter()
        .map(|(key, row)| (key.clone(), row.clone()))
        .collect();
    for ((area, contest), original) in original_links {
        let Some(twin_contest) = contest_twins.get(&contest) else {
            continue;
        };
        let mut row = original.clone();
        set(&mut row, "contest.external_id", json!(twin_contest));
        links.insert((area, twin_contest.clone()), row);
    }
    let mut twinned = Vec::with_capacity(schedules.len() * 2);
    for original in schedules.drain(..) {
        let twin = original
            .text("election.external_id")
            .and_then(|election| election_twins.get(election))
            .map(|twin| {
                let mut row = original.clone();
                set(&mut row, "election.external_id", json!(twin));
                row
            });
        twinned.push(original);
        twinned.extend(twin);
    }
    *schedules = twinned;
    Ok(())
}

/// The Post an election belongs to: its permission label without the TEST
/// suffix (windmill's `post_scope`), else, unlabelled, its own external id
/// without the test twin's suffix. An official election and its test twin
/// are always one Post.
fn election_post(id: &str, election: Option<&Row>) -> String {
    let label = election
        .and_then(|row| row.get(ELECTION_LABEL))
        .map(|value| match value {
            Value::String(text) => text.trim().to_string(),
            Value::Number(number) => number.to_string(),
            _ => String::new(),
        })
        .filter(|label| !label.is_empty());
    match label {
        Some(label) => label
            .strip_suffix(TEST_TWIN_LABEL_SUFFIX)
            .filter(|post| !post.trim().is_empty())
            .map(str::to_string)
            .unwrap_or(label),
        None => id
            .strip_suffix(TEST_TWIN_ID_SUFFIX)
            .unwrap_or(id)
            .to_string(),
    }
}

/// An official voter of the source is never assigned an election
/// (meta#15602): enrolling only verifies who they are, and their area gives
/// them every election of its Post, the official one and its TEST twin. So
/// the `authorized-election-ids` a supplemental Voters row would carry onto
/// an official voter is dropped, unless the voter's area holds elections of
/// more than one Post: there the restriction is what picks the Post, so it is
/// kept as written and counted in [`Summary::multi_post_restricted_voters`].
/// Synthetic ERT voters are never passed here; their restriction is kept.
fn area_voter_restrictions(
    voters: &mut [Row],
    elections: &BTreeMap<String, Row>,
    contests: &BTreeMap<String, Row>,
    links: &BTreeMap<(String, String), Row>,
    summary: &mut Summary,
) {
    let mut posts_of_area: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for (area, contest) in links.keys() {
        let Some(election) = contests
            .get(contest)
            .and_then(|row| row.text("election.external_id"))
        else {
            continue;
        };
        posts_of_area
            .entry(area.as_str())
            .or_default()
            .insert(election_post(election, elections.get(election)));
    }
    for voter in voters.iter_mut() {
        let Some(value) = voter.get("authorized-election-ids") else {
            continue;
        };
        // A restriction naming an election this build has none of is kept,
        // so the build refuses it rather than this dropping a mistake.
        let known =
            super::sheet::voter_election_keys(value).is_ok_and(|keys| {
                keys.iter().all(|key| elections.contains_key(*key))
            });
        if !known {
            continue;
        }
        let area = voter.text("area.external_id").unwrap_or_default();
        let posts = posts_of_area.get(area).map_or(0, BTreeSet::len);
        if posts > 1 {
            summary.multi_post_restricted_voters += 1;
            continue;
        }
        voter
            .cells
            .retain(|(column, _)| column != "authorized-election-ids");
    }
}

/// Each election a synthetic ERT voter names exists and has a contest in its
/// own area, so it is never given an election it could not be given a ballot
/// of. It may name the real ERT election, its TEST twin or both (meta#15703);
/// a blank cell is no restriction, so the voter's area decides and gives it
/// both elections of the area's Post.
fn check_ert_eligibility(
    voters: &[Row],
    twins_generated: bool,
    elections: &BTreeMap<String, Row>,
    contests: &BTreeMap<String, Row>,
    links: &BTreeMap<(String, String), Row>,
) -> Result<(), Problem> {
    if !twins_generated {
        let origin = voters[0].origin(Some(ERT_FLAG_COLUMN));
        return Err(Problem::error(
            Code::NotApproved,
            origin.to_string(),
            "synthetic ERT voters need the ERT test elections; choose ertTestElections",
        )
        .at(&origin));
    }
    for voter in voters {
        let area = voter.text("area.external_id").unwrap_or_default();
        // Absent or blank: no restriction, the area decides (both elections).
        let value = voter
            .get("authorized-election-ids")
            .filter(|value| !value_is_blank(value))
            .cloned()
            .unwrap_or(Value::Array(vec![]));
        let keys = if value.as_array().is_some_and(|items| items.is_empty()) {
            Vec::new()
        } else {
            super::sheet::voter_election_keys(&value).map_err(|why| {
                ert_problem(voter, "authorized-election-ids", why)
            })?
        };
        for key in keys {
            if !elections.contains_key(key) {
                return Err(ert_problem(
                    voter,
                    "authorized-election-ids",
                    &format!("'{key}' is not an election of this event"),
                ));
            }
            let in_area = links.keys().any(|(linked_area, contest)| {
                linked_area == area
                    && contests
                        .get(contest)
                        .and_then(|row| row.text("election.external_id"))
                        == Some(key)
            });
            if !in_area {
                return Err(ert_problem(
                    voter,
                    "authorized-election-ids",
                    &format!("the election '{key}' has no contest in the voter's area"),
                ));
            }
        }
    }
    Ok(())
}

/// The Voters column that marks a row as a synthetic ERT test voter. Only an
/// explicit TRUE does: the flag is never inferred from a name or an address.
pub(crate) const ERT_FLAG_COLUMN: &str = "ert";
/// The area of a synthetic ERT row, by its configured area name. An official
/// voter's area comes from SQL, so no other row may state one.
pub(crate) const ERT_AREA_COLUMN: &str = "area_name";
/// The enrollment-lookup identity a synthetic ERT row may optionally carry
/// (meta#15635), under the canonical keys the official census uses and the
/// approval matrix compares. Each is generated test data, never a registry
/// person's; an official voter's identity comes from SQL alone, so only an
/// `ert = TRUE` row may state one. `dateOfBirth` is strictly `YYYY-MM-DD`.
pub(crate) const ERT_IDENTITY_COLUMNS: &[&str] = &[
    "first_name",
    ERT_OPTIONAL_IDENTITY_COLUMN,
    "last_name",
    "dateOfBirth",
];
/// The one identity column a furnished ERT identity may leave blank. It is
/// still emitted (blank) for such a row, so the ERT census keeps the column
/// the enrollment lookup reads.
pub(crate) const ERT_OPTIONAL_IDENTITY_COLUMN: &str = "middleName";
/// Account columns a synthetic ERT row may carry, besides the optional
/// [`ERT_IDENTITY_COLUMNS`]. No ID card and no free location: the embassy and
/// country are derived from the area and its configured Post. A row may restate
/// [`ERT_COUNTRY_COLUMN`], but only as exactly the derived value.
const ERT_ROW_COLUMNS: &[&str] = &[
    "username",
    "email",
    "email_verified",
    "enabled",
    "authorized-election-ids",
    ERT_FLAG_COLUMN,
    ERT_AREA_COLUMN,
    ERT_COUNTRY_COLUMN,
];
/// The `country` attribute an ERT voter gets, derived from its area exactly as an
/// official voter's (`voter_location`), so it matches the realm's country list.
const ERT_COUNTRY_COLUMN: &str = "country";

/// Whether `text` is a real calendar date written exactly `YYYY-MM-DD`, the
/// form the Scanovate store and the approval matrix use.
fn is_iso_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 10
        && bytes.iter().enumerate().all(|(i, b)| match i {
            4 | 7 => *b == b'-',
            _ => b.is_ascii_digit(),
        })
        && chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d").is_ok()
}

/// A synthetic ERT row's optional identity: each nonblank value, trimmed,
/// after checking it is text (and `dateOfBirth` a strict ISO date). Blank
/// values are accepted and carry nothing.
fn ert_identity(given: &Row) -> Result<Vec<(&'static str, Value)>, Problem> {
    let mut identity = Vec::new();
    for column in ERT_IDENTITY_COLUMNS {
        let Some(value) =
            given.get(column).filter(|value| !value_is_blank(value))
        else {
            continue;
        };
        let Some(text) = value.as_str().map(str::trim) else {
            return Err(ert_problem(
                given,
                column,
                &format!("a synthetic ERT voter's {column} must be text"),
            ));
        };
        if text.chars().any(char::is_control) {
            return Err(ert_problem(
                given,
                column,
                &format!(
                    "a synthetic ERT voter's {column} may not hold a control character"
                ),
            ));
        }
        if *column == "dateOfBirth" && !is_iso_date(text) {
            return Err(ert_problem(
                given,
                column,
                "a synthetic ERT voter's dateOfBirth must be a real date written YYYY-MM-DD",
            ));
        }
        identity.push((*column, json!(text)));
    }
    Ok(identity)
}
/// Domains reserved for examples (RFC 2606, RFC 6761): an address there is
/// nobody's, so a synthetic ERT voter carries no personal data.
const SYNTHETIC_EMAIL_DOMAINS: &[&str] = &[
    "example.test",
    "example.invalid",
    "example.com",
    "example.org",
    "example.net",
];

fn value_is_blank(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.trim().is_empty(),
        _ => false,
    }
}

/// Whether a Voters row is flagged as a synthetic ERT test voter. Only TRUE
/// or FALSE (a spreadsheet boolean, or that word) and blank are read; any
/// other value is refused rather than guessed.
fn ert_flag(row: &Row) -> Result<bool, Problem> {
    match row.get(ERT_FLAG_COLUMN) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(flag)) => Ok(*flag),
        Some(Value::String(text)) => {
            match text.trim().to_ascii_lowercase().as_str() {
                "" | "false" => Ok(false),
                "true" => Ok(true),
                _ => Err(ert_problem(
                    row,
                    ERT_FLAG_COLUMN,
                    "ert must be TRUE, FALSE or blank",
                )),
            }
        }
        Some(_) => Err(ert_problem(
            row,
            ERT_FLAG_COLUMN,
            "ert must be TRUE, FALSE or blank",
        )),
    }
}

fn ert_problem(row: &Row, column: &str, message: &str) -> Problem {
    let origin = row.origin(Some(column));
    Problem::error(Code::InvalidValue, origin.to_string(), message).at(&origin)
}

/// The synthetic ERT test voters of the Voters sheet: each row flagged
/// `ert = TRUE`, checked and resolved to its configured area. They are the
/// ERT event's census alone, never merged into the official one.
///
/// A flagged row needs a username no SQL voter has and that no other ERT row
/// repeats, and an `area_name` that names exactly one configured area. Its
/// area gives it every election linked there, its Post's election and that
/// election's TEST twin, so `authorized-election-ids` is left blank; a stated
/// list narrows that and must name elections of the area. It carries no ID
/// card, and an email only at a reserved example domain. It may carry a
/// generated identity ([`ERT_IDENTITY_COLUMNS`]) for the enrollment lookup; a
/// row that does gets the `embassy` of its area's configured Post
/// (`description`), formatted as the official census's is, so the lookup
/// compares like with like. The embassy is never read from the row, nor parsed
/// from `area_name`, and a row without identity is emitted exactly as before.
fn ert_voter_rows(
    sheet: Option<&Sheet>,
    official: &[Row],
    areas: &BTreeMap<String, Row>,
) -> Result<Vec<Row>, Problem> {
    let Some(sheet) = sheet else {
        return Ok(Vec::new());
    };
    let official: BTreeSet<String> = official
        .iter()
        .filter_map(|voter| text(voter, "username").ok())
        .collect();
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for given in &sheet.rows {
        if !ert_flag(given)? {
            continue;
        }
        for (column, value) in &given.cells {
            if !ERT_ROW_COLUMNS.contains(&column.as_str())
                && !ERT_IDENTITY_COLUMNS.contains(&column.as_str())
                && !value_is_blank(value)
            {
                return Err(ert_problem(
                    given,
                    column,
                    "a synthetic ERT row carries only username, email, email_verified, enabled, authorized-election-ids, ert, area_name, country and the optional first_name, middleName, last_name and dateOfBirth",
                ));
            }
        }
        let identity = ert_identity(given)?;
        let username = text(given, "username")?.trim().to_string();
        if official.contains(&username) {
            return Err(ert_problem(
                given,
                "username",
                "a synthetic ERT voter's username is an official SQL voter's",
            ));
        }
        if !seen.insert(username.clone()) {
            let origin = given.origin(Some("username"));
            return Err(Problem::error(
                Code::DuplicateId,
                origin.to_string(),
                "synthetic ERT voter username is duplicated",
            )
            .at(&origin));
        }
        let area_name = text(given, ERT_AREA_COLUMN)?.trim().to_string();
        let matching: Vec<&String> = areas
            .iter()
            .filter(|(_, area)| {
                text(area, "name").is_ok_and(|name| name.trim() == area_name)
            })
            .map(|(id, _)| id)
            .collect();
        let area_id = match matching.as_slice() {
            [id] => (*id).clone(),
            [] => {
                return Err(ert_problem(
                    given,
                    ERT_AREA_COLUMN,
                    "area_name names no configured area",
                ))
            }
            _ => {
                return Err(ert_problem(
                    given,
                    ERT_AREA_COLUMN,
                    "area_name names more than one configured area",
                ))
            }
        };
        // Blank means the area decides, exactly as for an official voter: the
        // area's contests put the ballots in front of the voter. A stated list
        // narrows it further and must still be valid.
        let eligibility = given
            .get("authorized-election-ids")
            .filter(|value| !value_is_blank(value));
        if eligibility.is_some_and(|eligibility| {
            super::sheet::voter_election_keys(eligibility).is_err()
        }) {
            return Err(ert_problem(
                given,
                "authorized-election-ids",
                "invalid authorized-election-ids",
            ));
        }
        if let Some(email) =
            given.get("email").filter(|value| !value_is_blank(value))
        {
            let synthetic = email
                .as_str()
                .and_then(|email| email.trim().rsplit_once('@'))
                .is_some_and(|(local, domain)| {
                    !local.is_empty()
                        && SYNTHETIC_EMAIL_DOMAINS
                            .contains(&domain.to_ascii_lowercase().as_str())
                });
            if !synthetic {
                return Err(ert_problem(
                    given,
                    "email",
                    "a synthetic ERT voter's email must be at a reserved example domain such as example.test",
                ));
            }
        }
        let mut voter = row(
            "Voters",
            given.number.saturating_sub(2),
            vec![
                ("username", json!(username)),
                ("area.external_id", json!(area_id)),
            ],
        );
        if let Some(eligibility) = eligibility {
            set(&mut voter, "authorized-election-ids", eligibility.clone());
        }
        voter.sheet = given.sheet.clone();
        voter.number = given.number;
        for column in ["email", "email_verified", "enabled"] {
            if let Some(value) =
                given.get(column).filter(|value| !value_is_blank(value))
            {
                set(&mut voter, column, value.clone());
            }
        }
        let post = areas
            .get(&area_id)
            .and_then(|area| area.text("description"))
            .map(format_embassy)
            .unwrap_or_default();
        // The country is derived like an official voter's, never chosen by the
        // row: a stated value must be exactly the derived one.
        let country = areas
            .get(&area_id)
            .filter(|_| !post.is_empty())
            .map(|area| voter_location(area).0);
        if let Some(stated) = given
            .get(ERT_COUNTRY_COLUMN)
            .filter(|value| !value_is_blank(value))
        {
            let stated = stated.as_str().map(str::trim);
            match &country {
                None => {
                    return Err(ert_problem(
                        given,
                        ERT_COUNTRY_COLUMN,
                        "a synthetic ERT voter's country is derived from its area's configured Post (the area description), and this area has none",
                    ))
                }
                Some(derived) if stated != Some(derived.as_str()) => {
                    return Err(ert_problem(
                        given,
                        ERT_COUNTRY_COLUMN,
                        &format!(
                            "a synthetic ERT voter's country is derived from its area; leave it blank or state exactly '{derived}'"
                        ),
                    ))
                }
                Some(_) => {}
            }
        }
        if let Some(country) = country {
            set(&mut voter, ERT_COUNTRY_COLUMN, json!(country));
        }
        if !identity.is_empty() {
            if post.is_empty() {
                return Err(ert_problem(
                    given,
                    ERT_AREA_COLUMN,
                    "a synthetic ERT voter with an identity needs its area's configured Post (the area description) for its embassy",
                ));
            }
            // The middle name is optional, but the enrollment lookup reads its
            // column: a furnished identity states it, blank when not given.
            set(&mut voter, ERT_OPTIONAL_IDENTITY_COLUMN, json!(""));
            for (column, value) in identity {
                set(&mut voter, column, value);
            }
            set(&mut voter, "embassy", json!(post));
        }
        out.push(voter);
    }
    Ok(out)
}

/// Account fields absent from the SQL census. Identity and area stay source-owned.
fn apply_voter_rows(
    sheet: Option<&Sheet>,
    voters: &mut [Row],
    census: CensusPolicy,
) -> Result<(), Problem> {
    let Some(sheet) = sheet else {
        return Ok(());
    };
    const ALLOWED: &[&str] = &[
        "username",
        "email",
        "email_verified",
        "enabled",
        "authorized-election-ids",
        "sequent.read-only.id-card-type",
        "sequent.read-only.id-card-number",
        "sequent.read-only.id-card-number-validated",
        ERT_FLAG_COLUMN,
        ERT_AREA_COLUMN,
    ];
    for column in &sheet.headers {
        if !column.is_empty()
            && !ALLOWED.contains(&column.as_str())
            && !ERT_IDENTITY_COLUMNS.contains(&column.as_str())
        {
            let origin = Origin::column(&sheet.name, column);
            return Err(Problem::error(
                Code::ConflictingColumns, origin.to_string(),
                "historical Voters accepts only username, email, email_verified, enabled, authorized-election-ids, the reviewed id-card-type, id-card-number, id-card-number-validated attributes, and ert with area_name and an optional first_name, middleName, last_name and dateOfBirth for synthetic ERT rows; an official voter's identity and area come from SQL",
            ).at(&origin));
        }
    }
    let supplemental = sheet
        .rows
        .iter()
        .any(|row| !matches!(ert_flag(row), Ok(true)));
    if supplemental && census != CensusPolicy::PreserveSourceVoters {
        return Err(Problem::error(
            Code::NotApproved,
            "sheet Voters",
            "a supplemental voter account requires preserve-source-voters",
        ));
    }
    let index = workbook_index(voters, "username")?;
    let mut seen = BTreeSet::new();
    for given in &sheet.rows {
        // Synthetic ERT rows are partitioned out before the merge: they
        // never supplement, or become, an official census account.
        if ert_flag(given)? {
            continue;
        }
        if given
            .get(ERT_AREA_COLUMN)
            .is_some_and(|value| !value_is_blank(value))
        {
            let origin = given.origin(Some(ERT_AREA_COLUMN));
            return Err(Problem::error(
                Code::ConflictingColumns,
                origin.to_string(),
                "area_name is only for synthetic ERT rows (ert = TRUE); an official voter's area comes from SQL",
            )
            .at(&origin));
        }
        // The identity columns exist for synthetic ERT rows only: an
        // official row may leave them blank, never state one.
        if let Some(column) = ERT_IDENTITY_COLUMNS.iter().find(|column| {
            given
                .get(column)
                .is_some_and(|value| !value_is_blank(value))
        }) {
            let origin = given.origin(Some(*column));
            return Err(Problem::error(
                Code::ConflictingColumns,
                origin.to_string(),
                format!("{column} is only for synthetic ERT rows (ert = TRUE); an official voter's identity comes from SQL"),
            )
            .at(&origin));
        }
        let username = text(given, "username")?;
        let origin = given.origin(Some("username"));
        if !seen.insert(username.clone()) {
            return Err(Problem::error(
                Code::DuplicateId,
                origin.to_string(),
                "supplemental voter username is duplicated",
            )
            .at(&origin));
        }
        let Some(&at) = index.get(&username) else {
            return Err(Problem::error(
                Code::DanglingReference,
                origin.to_string(),
                "supplemental voter username has no source census row",
            )
            .at(&origin));
        };
        for (column, value) in &given.cells {
            if column == "username"
                || column == ERT_FLAG_COLUMN
                || column == ERT_AREA_COLUMN
                || ERT_IDENTITY_COLUMNS.contains(&column.as_str())
            {
                continue;
            }
            let valid = match column.as_str() {
                "email"
                | "sequent.read-only.id-card-type"
                | "sequent.read-only.id-card-number" => {
                    matches!(value, Value::String(_) | Value::Null)
                }
                "sequent.read-only.id-card-number-validated" => matches!(
                    value,
                    Value::String(_) | Value::Bool(_) | Value::Null
                ),
                "enabled" | "email_verified" => match value {
                    Value::Bool(_) => true,
                    Value::String(text) => matches!(
                        text.trim().to_lowercase().as_str(),
                        "true" | "false" | "yes" | "no" | "x" | "1" | "0"
                    ),
                    Value::Number(number) => {
                        number.as_i64().is_some_and(|n| n == 0 || n == 1)
                    }
                    _ => false,
                },
                // References are validated against the generated elections by the builder.
                "authorized-election-ids" => {
                    super::sheet::voter_election_keys(value).is_ok()
                }
                _ => false,
            };
            if !valid {
                let origin = given.origin(Some(column));
                return Err(Problem::error(
                    Code::InvalidValue,
                    origin.to_string(),
                    "invalid supplemental voter account value",
                )
                .at(&origin));
            }
            set(&mut voters[at], column, value.clone());
        }
    }
    Ok(())
}

/// What a `Contests` row may not change: the identity, the election and the
/// counting the source's seats decide.
const SOURCE_CONTEST_COLUMNS: &[&str] = &[
    "external_id",
    "election.external_id",
    "min_votes",
    "max_votes",
    "winning_candidates_num",
    "voting_type",
    "counting_algorithm",
];
/// Give contests the columns the dump lacks, such as a description. A row
/// without a `name` is every contest's; one with a `name` is the contest the
/// source names so (its `CONTEST`), after the defaults. A name no contest has is
/// not an error, so one workbook serves every dump. `{max_votes}` in a value is
/// the contest's seat count.
fn apply_contest_rows(
    given: &[Row],
    contests: &mut BTreeMap<String, Row>,
) -> Result<(), Problem> {
    for given in given {
        for (column, _) in &given.cells {
            if SOURCE_CONTEST_COLUMNS.contains(&column.as_str())
                || column.starts_with("annotations.miru:")
            {
                return Err(Problem::error(
                    Code::ConflictingColumns,
                    given.origin(Some(column)).to_string(),
                    "this contest column comes from the SQL source",
                ));
            }
        }
    }
    let (defaults, named): (Vec<&Row>, Vec<&Row>) =
        given.iter().partition(|r| r.get("name").is_none());
    for contest in contests.values_mut() {
        let source_name = contest
            .text("annotations.miru:contest-name")
            .unwrap_or_default()
            .to_string();
        let max_votes = contest
            .get("max_votes")
            .map(|v| v.to_string())
            .unwrap_or_default();
        let rows = defaults.iter().chain(
            named
                .iter()
                .filter(|r| r.text("name") == Some(source_name.as_str())),
        );
        for given in rows {
            for (column, value) in &given.cells {
                if column == "name" {
                    continue;
                }
                let value = match value {
                    Value::String(text) => {
                        json!(text.replace("{max_votes}", &max_votes))
                    }
                    other => other.clone(),
                };
                set(contest, column, value);
            }
        }
    }
    Ok(())
}
/// Optional display-only supplements, keyed by the exact SQL CAND_CODE.
/// Never replace source identity, affiliation or contest membership. A typo or
/// duplicate is refused instead of silently dropping an operator's changes.
fn apply_candidate_rows(
    given: &[Row],
    candidates: &mut BTreeMap<String, Row>,
    placement_budget: &mut super::workbook_photo::Budget,
) -> Result<(), Problem> {
    let mut seen = BTreeSet::new();
    let mut source_budget = super::workbook_photo::Budget::default();
    for given in given {
        let id = text(given, "source_candidate_id")?;
        if !seen.insert(id.clone()) {
            return Err(Problem::error(
                Code::DuplicateId,
                given.origin(Some("source_candidate_id")).to_string(),
                "candidate supplement is declared more than once",
            ));
        }
        for (column, _) in &given.cells {
            if column != "source_candidate_id"
                && !["presentation", "description", "labels"]
                    .contains(&column.as_str())
                && column != "image_data_url"
                && !column.starts_with("presentation.")
                && !column.starts_with("description.")
            {
                return Err(Problem::error(Code::ConflictingColumns,
                    given.origin(Some(column)).to_string(),
                    "candidate supplements may only set presentation, description, labels or image_data_url"));
            }
        }
        let mut prepared = None;
        let mut matched = false;
        for candidate in candidates.values_mut().filter(|candidate| {
            candidate.text("annotations.miru:candidate-id") == Some(id.as_str())
        }) {
            matched = true;
            for (column, value) in &given.cells {
                if column == super::workbook_photo::COLUMN {
                    if !super::workbook_photo::present(value) {
                        continue;
                    }
                    if candidate.get(column).is_some() {
                        let origin = given.origin(Some(column));
                        return Err(Problem::error(Code::ConflictingColumns, origin.to_string(), "both SQL PICTURE and Excel image_data_url are populated; leave exactly one photo source for this candidate").at(&origin).id("candidate.photo-source-conflict"));
                    }
                    if prepared.is_none() {
                        prepared = source_budget.prepare_cell(given)?;
                    }
                    if let Some(photo) = &prepared {
                        placement_budget.charge_picture(photo).map_err(
                            |why| super::workbook_photo::problem(given, why),
                        )?;
                        set(candidate, column, json!(photo.url));
                    }
                    continue;
                }
                if column != "source_candidate_id" {
                    set(candidate, column, value.clone());
                }
            }
        }
        if !matched {
            return Err(Problem::error(
                Code::DanglingReference,
                given.origin(Some("source_candidate_id")).to_string(),
                "candidate supplement has no in-scope SQL candidate",
            ));
        }
    }
    Ok(())
}

/// A `Reports` row names its election by alias, as a schedule does, since the
/// author never sees the external ids the source decides.
fn reports_by_alias(
    sheet: &Sheet,
    aliases: &BTreeMap<String, String>,
) -> Result<Sheet, Problem> {
    let mut sheet = sheet.clone();
    for report in &mut sheet.rows {
        let Some(alias) = report.text("election_alias").map(str::to_string)
        else {
            continue;
        };
        let id = aliases.get(&alias).ok_or_else(|| {
            Problem::error(
                Code::DanglingReference,
                report.origin(Some("election_alias")).to_string(),
                "report alias has no configured election",
            )
        })?;
        report.cells.retain(|(c, _)| c != "election_alias");
        set(report, "election.external_id", json!(id));
    }
    sheet.headers = rows_sheet(&sheet.name, sheet.rows.clone()).headers;
    Ok(sheet)
}
fn sheet_row<'a>(
    rows: &'a [Row],
    index: &BTreeMap<String, usize>,
    key: &str,
    sheet: &str,
    column: &str,
) -> Result<&'a Row, Problem> {
    index.get(key).and_then(|i| rows.get(*i)).ok_or_else(|| {
        Problem::error(
            Code::DanglingReference,
            format!("sheet {sheet} column {column}"),
            "source value has no supplemental workbook match",
        )
    })
}

/// A COMELEC seat may name VICE-PRESIDENT without the hyphen. Use that
/// spelling only for the lookup and only if no exact contest name exists.
fn seat_contest_lookup_name<'a>(
    name: &'a str,
    contests_by_name: &BTreeMap<String, usize>,
) -> &'a str {
    match name {
        "VICE PRESIDENT" if !contests_by_name.contains_key(name) => {
            "VICE-PRESIDENT"
        }
        _ => name,
    }
}

/// Resolve every candidate's contest and seat against the whole source, before
/// any seat is selected. Scope policy filters valid rows; it must never be what
/// a broken reference hides behind. Codes are source configuration, not personal
/// records, so the offending reference is named.
fn check_candidate_references(
    candidates: &Data,
    seats: &Data,
    seats_by_district: &BTreeMap<String, usize>,
    contests: &Data,
    contests_by_name: &BTreeMap<String, usize>,
) -> Result<(), Problem> {
    let unresolved =
        |row: usize, column: &str, value: &str, target: &str, message: &str| {
            problem("candidate", row, column, Code::DanglingReference, message)
                .detail("reference", value)
                .detail("target", target)
        };
    // By contest row, so a seat's contest is read once and cannot fail later.
    let postcodes = (0..contests.table.rows.len())
        .map(|i| contests.text(i, "POSTCODE"))
        .collect::<Result<Vec<_>, _>>()?;
    for candidate in 0..candidates.table.rows.len() {
        let postcode = candidates.text(candidate, "POST_CODE")?;
        if !postcodes.contains(&postcode) {
            return Err(unresolved(
                candidate,
                "POST_CODE",
                &postcode,
                "contest.POSTCODE",
                &format!("contest {postcode} does not exist in the source contest table"),
            ));
        }
        let district = candidates.text(candidate, "DISTRICTCODE")?;
        let Some(&seat) = seats_by_district.get(&district) else {
            return Err(unresolved(
                candidate,
                "DISTRICTCODE",
                &district,
                "seat.DISTRICTCODE",
                &format!(
                    "seat {district} does not exist in the source seat table"
                ),
            ));
        };
        let name = seats.text(seat, "CONTEST")?;
        let key = seat_contest_lookup_name(&name, contests_by_name);
        let contest = contests_by_name.get(key).copied().ok_or_else(|| {
            problem(
                "seat",
                seat,
                "CONTEST",
                Code::DanglingReference,
                &format!("seat contest {name} does not exist in the source contest table, so candidate row {} cannot be placed", candidate + 1),
            )
            .detail("reference", &name)
            .detail("target", "contest.POSTNAME")
        })?;
        let seat_postcode = &postcodes[contest];
        if *seat_postcode != postcode {
            return Err(problem(
                "candidate",
                candidate,
                "DISTRICTCODE",
                Code::ConflictingColumns,
                &format!("seat {district} belongs to contest {seat_postcode}, not to the candidate's POST_CODE {postcode}"),
            )
            .detail("reference", &district)
            .detail("target", "seat.DISTRICTCODE")
            .detail("contest", &postcode)
            .detail("seatContest", &seat_postcode));
        }
    }
    Ok(())
}

/// `dates` reads the schedule's instants, by schedule row number. `derived` is the
/// area row of each `pop` row when the workbook was derived from the SQL; its
/// areas are then joined by row, since a derived area's name need not be unique.
fn map(
    dump: &SqlDump,
    workbook: &Workbook,
    dates: impl FnOnce() -> Result<BTreeMap<usize, String>, Problem>,
    derived: Option<&BTreeMap<usize, usize>>,
    options: &HistoricalOptions,
    summary: &mut Summary,
) -> Result<Workbook, Report> {
    for name in TABLES {
        Data::new(dump, name, &[])?;
    }
    if dump.tables.keys().any(|n| {
        !TABLES.contains(&n.as_str())
            && !schema::OPTIONAL_TABLES.contains(&n.as_str())
    }) {
        return Err(Problem::error(
            Code::InvalidValue,
            "SQL schema",
            "unrecognized table in the declared source profile",
        )
        .into());
    }
    // Verify every declared primary/unique key without emitting its contents.
    for (name, table) in &dump.tables {
        for column in &table.primary_key {
            let index =
                table.columns.iter().position(|c| c == column).ok_or_else(
                    || {
                        problem(
                            name,
                            0,
                            column,
                            Code::MissingField,
                            "primary key column is absent",
                        )
                    },
                )?;
            for (row, values) in table.rows.iter().enumerate() {
                if values.get(index) == Some(&SqlValue::Null) {
                    return Err(problem(
                        name,
                        row,
                        column,
                        Code::MissingField,
                        "primary key is null",
                    )
                    .into());
                }
            }
        }
        for key in &table.unique_keys {
            let columns = key
                .iter()
                .map(|k| {
                    table.columns.iter().position(|c| c == k).ok_or_else(|| {
                        problem(
                            name,
                            0,
                            k,
                            Code::MissingField,
                            "key names an absent column",
                        )
                    })
                })
                .collect::<Result<Vec<_>, _>>()?;
            let mut seen = BTreeSet::new();
            for (i, row) in table.rows.iter().enumerate() {
                let values: Vec<Vec<u8>> = columns
                    .iter()
                    .filter_map(|&c| row[c].as_bytes().map(<[u8]>::to_vec))
                    .collect();
                if values.len() == columns.len() && !seen.insert(values) {
                    return Err(problem(
                        name,
                        i,
                        "key",
                        Code::DuplicateId,
                        "declared source key is duplicated",
                    )
                    .into());
                }
            }
        }
    }
    let voter_count = dump.tables.get("voters").map_or(0, |t| t.rows.len());
    match options.census {
        // Voters are imported as the census below (see build_source_voter_rows);
        // none are excluded.
        CensusPolicy::PreserveSourceVoters => {
            if options.voter_area_join.is_none() {
                return Err(Problem::error(Code::NotApproved,"historical voter area join","preserving source voters requires an explicit voter area join decision").into());
            }
        }
        CensusPolicy::ConfigurationOnly => {
            summary.excluded_voters = voter_count
        }
        CensusPolicy::RequireReviewedMapping => {
            if voter_count > 0 {
                return Err(Problem::error(Code::NotApproved,"SQL table voters","this profile does not define historical eligibility; explicitly choose configuration-only to drop them, or preserve-source-voters to import them through an independently reviewed census workflow").into());
            }
        }
    }
    if options.ballot != BallotPolicy::SeatPluralityAtLarge {
        return Err(Problem::error(Code::NotApproved,"historical ballot policy","review and explicitly select seat-plurality-at-large semantics before generating ballots").into());
    }
    for sheet in workbook.sheets() {
        if ![
            "electionevent",
            "elections",
            "areas",
            "contests",
            "candidates",
            "scheduledevents",
            "ccsservers",
            "parameters",
            "voters",
        ]
        .contains(&sheet.key.as_str())
            && !PASSED_THROUGH.contains(&sheet.key.as_str())
            && !is_template_sample_tab(&sheet.name)
        {
            return Err(Problem::error(
                Code::InvalidValue,
                format!("sheet {}", sheet.name),
                "unrecognized supplemental sheet",
            )
            .into());
        }
    }
    if workbook.rows("electionevent").len() != 1 {
        return Err(Problem::error(
            Code::InvalidValue,
            "sheet ElectionEvent",
            "exactly one event row is required",
        )
        .into());
    }
    let mut event = workbook.rows("electionevent")[0].clone();
    localize(&mut event)?;
    let event_key = text(&event, "annotations.miru_election_event_id")?;
    set(
        &mut event,
        "external_id",
        json!(format!("legacy-seat-v1:{event_key}")),
    );
    historical_annotations(
        &mut event,
        &[
            (
                "annotations.miru_election_event_id",
                "annotations.miru:election-event-id",
            ),
            (
                "annotations.miru_election_event_name",
                "annotations.miru:election-event-name",
            ),
        ],
    )?;
    if let Some(logo) = event.get("logo_url").cloned() {
        event.cells.retain(|(c, _)| c != "logo_url");
        set(&mut event, "presentation.logo_url", logo);
    }
    let populations = Data::new(
        dump,
        "pop",
        &[
            "CLUSTERPOLLCENTER",
            "POLLCENTER_CODE",
            "PROV_CODE",
            "MUN_CODE",
            "BRGY_CODE",
        ],
    )?;
    let centers = Data::new(dump, "polling_centers", &["ID", "POLLING_PLACE"])?;
    let barangays = Data::new(dump, "allbgy", &["ID_BARANGAY", "AREANAME"])?;
    let municipalities = Data::new(dump, "allmun", &["ID_CITY", "AREANAME"])?;
    let routes =
        Data::new(dump, "trans_route", &["TRANS_SOURCE_ID", "TRANS_DEST_ID"])?;
    let seats = Data::new(
        dump,
        "seat",
        &["DISTRICTCODE", "CONTEST", "ELIGIBLEAMOUNT", "GEOCODE"],
    )?;
    let contests =
        Data::new(dump, "contest", &["POSTCODE", "POSTNAME", "SORT_ORDER"])?;
    let candidates = Data::new(
        dump,
        "candidate",
        &[
            "CAND_CODE",
            "NAMEONBALLOT",
            "POST_CODE",
            "DISTRICTCODE",
            "NOMINATEDBY",
        ],
    )?;
    let parties = Data::new(
        dump,
        "party_list",
        &["CODE_PARTY", "SHORT_NAME", "NAME_PARTY"],
    )?;
    let geography = Data::new(dump, "geographical", &["GEOCODE"])?;
    let ci = centers.index("ID")?;
    let bi = barangays.index("ID_BARANGAY")?;
    let mi = municipalities.index("ID_CITY")?;
    let ri = routes.index("TRANS_SOURCE_ID")?;
    let ti = contests.index("POSTNAME")?;
    let pi = parties.index("CODE_PARTY")?;
    let gi = geography.index("GEOCODE")?;
    let si = seats.index("DISTRICTCODE")?;
    candidates.index("CAND_CODE")?;
    check_candidate_references(&candidates, &seats, &si, &contests, &ti)?;
    let erows = workbook.rows("elections");
    workbook_index(erows, "alias")?;
    let mut ei: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, r) in erows.iter().enumerate() {
        ei.entry(text(r, "election_post")?).or_default().push(i);
    }
    summary.election_contexts = erows
        .iter()
        .map(|r| {
            let post = text(r, "election_post")?;
            let centers = (0..centers.table.rows.len())
                .filter_map(|i| match centers.text(i, "POLLING_PLACE") {
                    Ok(p) if p == post => Some(i + 1),
                    _ => None,
                })
                .collect();
            Ok(ElectionContext {
                workbook_row: r.number,
                center_rows: centers,
            })
        })
        .collect::<Result<_, Problem>>()?;
    if summary
        .election_contexts
        .iter()
        .any(|context| context.center_rows.len() > 1)
    {
        return Err(Problem::error(Code::NotApproved,"sheet Elections election_post","one workbook context matches multiple SQL centers; provide unambiguous post identities before associating schedules").into());
    }
    summary.seats = (0..seats.table.rows.len())
        .map(|i| {
            let district = seats.text(i, "DISTRICTCODE")?;
            let count = (0..candidates.table.rows.len())
                .map(|c| candidates.text(c, "DISTRICTCODE"))
                .collect::<Result<Vec<_>, _>>()?
                .iter()
                .filter(|d| **d == district)
                .count();
            Ok(SeatSummary {
                source_row: i + 1,
                candidate_rows: count,
                eligible_amount: seats.text(i, "ELIGIBLEAMOUNT")?,
            })
        })
        .collect::<Result<_, Problem>>()?;
    summary.excluded_polling_centers = (0..centers.table.rows.len())
        .map(|i| centers.text(i, "POLLING_PLACE"))
        .collect::<Result<Vec<_>, _>>()?
        .iter()
        .filter(|p| !ei.contains_key(*p))
        .count();
    let arows = workbook.rows("areas");
    let ai = match derived {
        Some(_) => FullAreaIndex::default(),
        None => FullAreaIndex::new(arows, summary.source_schema)?,
    };
    summary.area_workbook_rows = arows.iter().map(|r| r.number).collect();
    summary.precincts = (0..populations.table.rows.len())
        .map(|pop| {
            let center = centers.lookup(
                &ci,
                &populations.text(pop, "POLLCENTER_CODE")?,
                pop,
                "POLLCENTER_CODE",
            )?;
            let bgy = precinct_barangay(&populations, pop, &barangays, &bi)?;
            let city = format!(
                "{}{}",
                populations.text(pop, "PROV_CODE")?,
                populations.text(pop, "MUN_CODE")?
            );
            let municipality =
                municipalities.lookup(&mi, &city, pop, "ID_CITY")?;
            let barangay = barangays.text(bgy, "AREANAME")?;
            let name = if barangay == centers.text(center, "POLLING_PLACE")? {
                municipalities.text(municipality, "AREANAME")?
            } else {
                barangay
            };
            let workbook_area_rows = match derived {
                Some(areas) => areas
                    .get(&pop)
                    .map(|&i| vec![arows[i].number])
                    .unwrap_or_default(),
                None => ai
                    .lookup(&name, &centers.text(center, "POLLING_PLACE")?)?
                    .map(|i| arows[i].number)
                    .into_iter()
                    .collect(),
            };
            Ok(PrecinctSummary {
                source_row: pop + 1,
                center_row: center + 1,
                workbook_area_rows,
            })
        })
        .collect::<Result<_, Problem>>()?;
    let mut associations: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    if derived.is_some()
        && (!options.election_mappings.is_empty()
            || !options.area_mappings.is_empty())
    {
        return Err(Problem::error(
            Code::InvalidValue,
            "historical decisions electionMappings + areaMappings",
            "associations name workbook rows, and a defaults workbook has no election or area rows",
        )
        .into());
    }
    if !options.election_mappings.is_empty()
        || !options.area_mappings.is_empty()
        || options.post_coverage == PostCoverage::WorkbookPostsOnly
        || options.precinct_coverage == PostCoverage::WorkbookPostsOnly
        || options.affiliation == AffiliationPolicy::PreserveUnresolvedCode
        || options.connection_charset
            == ConnectionCharsetPolicy::AcceptReplacedCharacters
    {
        let digests=options.source_digests.as_ref().ok_or_else(||Problem::error(Code::NotApproved,"historical decisions sourceDigests","explicit associations, limited coverage and accepted exceptions must be bound to both source-file hashes"))?;
        if digests.sql_sha256 != summary.sql_sha256
            || digests.workbook_sha256 != summary.workbook_sha256
        {
            return Err(Problem::error(
                Code::IntegrityMismatch,
                "historical decisions sourceDigests",
                "decisions describe different source bytes",
            )
            .into());
        }
    }
    for mapping in &options.election_mappings {
        if !erows.iter().any(|r| r.number == mapping.workbook_row)
            || mapping.seat_rows.is_empty()
        {
            return Err(Problem::error(
                Code::InvalidValue,
                "historical decisions electionMappings",
                "each mapping must name an existing workbook row and at least one SQL seat row",
            ).into());
        }
        let mut seen = BTreeSet::new();
        let mut indices = Vec::new();
        for &n in &mapping.seat_rows {
            if n == 0 || n > seats.table.rows.len() || !seen.insert(n) {
                return Err(Problem::error(
                    Code::InvalidValue,
                    "historical decisions electionMappings",
                    "seat row is out of range or repeated",
                )
                .into());
            }
            indices.push(n - 1);
        }
        if associations.insert(mapping.workbook_row, indices).is_some() {
            return Err(Problem::error(
                Code::DuplicateId,
                "historical decisions electionMappings",
                "workbook row is mapped twice",
            )
            .into());
        }
    }
    if associations.is_empty() && ei.values().any(|group| group.len() > 1) {
        return Err(Problem::error(Code::NotApproved,"sheet Elections election_post + alias","distinct election contexts share a post; specify the SQL seat rows for each workbook row, bound to source hashes").into());
    }
    if !associations.is_empty() && associations.len() != erows.len() {
        return Err(Problem::error(
            Code::BallotCoverage,
            "historical decisions electionMappings",
            "every workbook election row must have an explicit association",
        )
        .into());
    }
    // A derived workbook has a context for every center a precinct uses, so the
    // centers it leaves out place no voters and are only counted.
    if summary.excluded_polling_centers > 0
        && derived.is_none()
        && options.post_coverage != PostCoverage::WorkbookPostsOnly
    {
        return Err(Problem::error(Code::BallotCoverage,"sheet Elections election_post","SQL polling centers have no workbook context; provide coverage or explicitly choose workbook-posts-only with source hashes").into());
    }
    let mut used_workbook_rows = BTreeSet::new();

    let mut area_associations = derived.cloned().unwrap_or_default();
    for mapping in &options.area_mappings {
        let workbook_index = arows
            .iter()
            .position(|r| r.number == mapping.workbook_row)
            .ok_or_else(|| {
                Problem::error(
                    Code::InvalidValue,
                    "historical decisions areaMappings",
                    "area workbook row is absent",
                )
            })?;
        if mapping.precinct_rows.is_empty() {
            return Err(Problem::error(
                Code::InvalidValue,
                "historical decisions areaMappings",
                "area mapping has no precinct rows",
            )
            .into());
        }
        for &n in &mapping.precinct_rows {
            if n == 0
                || n > populations.table.rows.len()
                || area_associations.insert(n - 1, workbook_index).is_some()
            {
                return Err(Problem::error(
                    Code::InvalidValue,
                    "historical decisions areaMappings",
                    "precinct row is out of range or mapped twice",
                )
                .into());
            }
        }
    }
    let servers = workbook.rows("ccsservers");
    let si = workbook_index(servers, "tag")?;
    let mut output_elections = BTreeMap::new();
    let mut output_areas = BTreeMap::new();
    let mut output_contests = BTreeMap::new();
    let mut output_candidates = BTreeMap::new();
    let mut output_links = BTreeMap::new();
    let mut used_candidates = BTreeSet::new();
    let picture_index = candidates
        .table
        .columns
        .iter()
        .position(|column| column == "PICTURE");
    let mut sql_pictures = BTreeMap::new();
    let mut source_photo_budget = super::workbook_photo::SqlBudget::default();
    let mut placement_budget = super::workbook_photo::Budget::default();
    let mut unresolved_affiliations = BTreeSet::new();
    let mut precinct_area_index =
        VoterAreaIndex::new(summary.source_schema, options.voter_area_join);
    for pop in 0..populations.table.rows.len() {
        // Only the voter-preserving census needs this crosswalk (and, for the
        // precinct join, the source PRECINCT column); other policies leave the
        // pop schema untouched.
        let precinct_key = match (options.census, options.voter_area_join) {
            (CensusPolicy::PreserveSourceVoters, Some(join)) => Some((
                populations.text(pop, "PROV_CODE")?,
                populations.text(pop, "MUN_CODE")?,
                match join {
                    VoterAreaJoin::PopulationPrecinctTuple => {
                        populations.text(pop, "PRECINCT")?
                    }
                    VoterAreaJoin::MailCountryEmbassy
                    | VoterAreaJoin::PostQualificationMailOfficeCodes => {
                        String::new()
                    }
                },
            )),
            _ => None,
        };
        let center = centers.lookup(
            &ci,
            &populations.text(pop, "POLLCENTER_CODE")?,
            pop,
            "POLLCENTER_CODE",
        )?;
        let bgy = precinct_barangay(&populations, pop, &barangays, &bi)?;
        let city_code = format!(
            "{}{}",
            populations.text(pop, "PROV_CODE")?,
            populations.text(pop, "MUN_CODE")?
        );
        let office =
            match (precinct_area_index.use_office_codes, precinct_key.as_ref())
            {
                (true, Some((province, municipality, _))) => mail_office_key(
                    &populations,
                    pop,
                    province,
                    municipality,
                    &city_code,
                    &barangays,
                    bgy,
                )?,
                _ => None,
            };
        let municipality =
            municipalities.lookup(&mi, &city_code, pop, "ID_CITY")?;
        let route = precinct_route(
            &populations,
            pop,
            &city_code,
            &routes,
            &ri,
            summary.source_schema,
        )?;
        let route_code = routes.text(route, "TRANS_SOURCE_ID")?;
        let post = centers.text(center, "POLLING_PLACE")?;
        let barangay = barangays.text(bgy, "AREANAME")?;
        let area_name = if barangay == post {
            municipalities.text(municipality, "AREANAME")?
        } else {
            barangay
        };
        let Some(contexts) = ei.get(&post) else {
            if let Some(key) = &precinct_key {
                precinct_area_index.record(key, office.as_ref(), None, pop)?;
            }
            summary.excluded_precinct_rows += 1;
            continue;
        };
        let automatic = ai.lookup(&area_name, &post)?;
        if !area_associations.contains_key(&pop)
            && automatic.is_none()
            && options.precinct_coverage == PostCoverage::WorkbookPostsOnly
        {
            if let Some(key) = &precinct_key {
                precinct_area_index.record(key, office.as_ref(), None, pop)?;
            }
            summary.excluded_precinct_rows += 1;
            continue;
        }
        let mut area = if let Some(&index) = area_associations.get(&pop) {
            if arows[index].get("source_name").is_some()
                && automatic != Some(index)
            {
                return Err(Problem::error(
                    Code::ConflictingColumns,
                    "historical decisions areaMappings",
                    "explicit area mapping disagrees with source_name and post",
                )
                .into());
            }
            arows[index].clone()
        } else {
            let index = automatic.ok_or_else(|| {
                Problem::error(
                    Code::DanglingReference,
                    "sheet Areas column name",
                    "source value has no supplemental workbook match",
                )
            })?;
            arows[index].clone()
        };
        area.cells.retain(|(column, _)| column != "source_name");
        // Names are workbook lookup keys only. Stable ids come from source codes.
        let area_id =
            format!("barangay:{}", barangays.text(bgy, "ID_BARANGAY")?);
        set(&mut area, "external_id", json!(area_id));
        if let Some(key) = &precinct_key {
            let (country, embassy) = voter_location(&area);
            precinct_area_index.record(
                key,
                office.as_ref(),
                Some(VoterArea {
                    external_id: area_id.clone(),
                    country,
                    embassy,
                }),
                pop,
            )?;
        }
        set(
            &mut area,
            "annotations.miru:area-station-id",
            json!(route_code),
        );
        set(
            &mut area,
            "annotations.legacy_destination_id",
            json!(routes.text(route, "TRANS_DEST_ID")?),
        );
        if let Some(tags) = area.get("annotations.miru_ccs_server_tags") {
            let tags = match tags {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                _ => {
                    return Err(Problem::error(
                        Code::InvalidValue,
                        area.origin(Some("annotations.miru_ccs_server_tags"))
                            .to_string(),
                        "CCS tags must be scalar references",
                    )
                    .into())
                }
            };
            let mut resolved = Vec::new();
            for tag in tags.split(',').map(str::trim) {
                let server = sheet_row(servers, &si, tag, "CcsServers", "tag")?;
                let send_logs = match server.get("send_logs") {
                    Some(Value::Bool(v)) => *v,
                    Some(Value::String(v))
                        if v.eq_ignore_ascii_case("true") =>
                    {
                        true
                    }
                    Some(Value::String(v))
                        if v.eq_ignore_ascii_case("false") =>
                    {
                        false
                    }
                    _ => {
                        return Err(Problem::error(
                            Code::InvalidValue,
                            server.origin(Some("send_logs")).to_string(),
                            "send_logs must be true or false",
                        )
                        .into())
                    }
                };
                resolved.push(json!({"name":text(server,"name")?,"tag":tag.parse::<i64>().map_err(|_|Problem::error(Code::InvalidValue,"sheet CcsServers column tag","CCS tag must be an integer"))?.to_string(),"address":text(server,"address")?,"public_key_pem":text(server,"public_key")?,"send_logs":send_logs}));
            }
            set(
                &mut area,
                "annotations.miru:area-ccs-servers",
                json!(super::canonical::compact(&json!(resolved)).map_err(
                    |_| {
                        Problem::error(
                            Code::InvalidValue,
                            "sheet CcsServers",
                            "could not serialize CCS metadata",
                        )
                    }
                )?),
            );
        }
        if let Some(trustees) = area
            .get("annotations.miru_trustee_servers")
            .and_then(Value::as_str)
        {
            let trustees: Vec<_> = trustees.split(',').map(str::trim).collect();
            let encoded = serde_json::to_string(&trustees).map_err(|_| {
                Problem::error(
                    Code::InvalidValue,
                    "sheet Areas",
                    "could not serialize trustee metadata",
                )
            })?;
            set(
                &mut area,
                "annotations.miru:area-trustee-users",
                json!(encoded),
            );
        }
        for (_, value) in area
            .cells
            .iter_mut()
            .filter(|(key, _)| key.starts_with("annotations."))
        {
            if !value.is_string() {
                *value = json!(value.to_string());
            }
        }
        if let Some(previous) =
            output_areas.insert(area_id.clone(), area.clone())
        {
            if previous.cells != area.cells {
                return Err(Problem::error(
                    Code::ConflictingColumns,
                    "sheet Areas",
                    "precinct rows provide conflicting area metadata",
                )
                .into());
            }
        }
        for &context_index in contexts {
            let original_election = &erows[context_index];
            used_workbook_rows.insert(original_election.number);
            let election_id = format!(
                "center:{}:context:{}",
                centers.text(center, "ID")?,
                text(original_election, "alias")?
            );
            let mut election = original_election.clone();
            let language = localize(&mut election)?;
            election.cells.retain(|(c, _)| c != "election_post");
            set(&mut election, "external_id", json!(election_id));
            historical_annotations(
                &mut election,
                &[
                    (
                        "annotations.miru_election_id",
                        "annotations.miru:election-id",
                    ),
                    (
                        "annotations.miru_election_name",
                        "annotations.miru:election-name",
                    ),
                ],
            )?;
            output_elections.insert(election_id.clone(), election);
            let selected_seats = associations
                .get(&original_election.number)
                .cloned()
                .unwrap_or_else(|| (0..seats.table.rows.len()).collect());
            for seat in selected_seats {
                geography.lookup(
                    &gi,
                    &seats.text(seat, "GEOCODE")?,
                    seat,
                    "GEOCODE",
                )?;
                let name = seats.text(seat, "CONTEST")?;
                let contest = contests.lookup(
                    &ti,
                    seat_contest_lookup_name(&name, &ti),
                    seat,
                    "CONTEST",
                )?;
                let district = seats.text(seat, "DISTRICTCODE")?;
                let postcode = contests.text(contest, "POSTCODE")?;
                let postname = contests.text(contest, "POSTNAME")?;
                let party_list = is_party_list(&postname);
                let contest_id = format!("{election_id}:seat:{district}");
                let eligible = seats
                    .text(seat, "ELIGIBLEAMOUNT")?
                    .parse::<u64>()
                    .map_err(|_| {
                        problem(
                            "seat",
                            seat,
                            "ELIGIBLEAMOUNT",
                            Code::InvalidValue,
                            "seat count must be a positive integer",
                        )
                    })?;
                if eligible == 0 {
                    return Err(problem(
                        "seat",
                        seat,
                        "ELIGIBLEAMOUNT",
                        Code::InvalidValue,
                        "seat count must be positive",
                    )
                    .into());
                }
                let order = contests
                    .text(contest, "SORT_ORDER")?
                    .parse::<u64>()
                    .map_err(|_| {
                        problem(
                            "contest",
                            contest,
                            "SORT_ORDER",
                            Code::InvalidValue,
                            "ballot order must be an integer",
                        )
                    })?;
                output_contests.insert(
                    contest_id.clone(),
                    row(
                        "Contests",
                        seat,
                        vec![
                            ("external_id", json!(contest_id)),
                            ("election.external_id", json!(election_id)),
                            (
                                &localized(&language, "name"),
                                json!(seats.name(seat, "CONTEST")?),
                            ),
                            ("min_votes", json!(0)),
                            ("max_votes", json!(eligible)),
                            ("winning_candidates_num", json!(eligible)),
                            ("voting_type", json!("non-preferential")),
                            ("counting_algorithm", json!("plurality-at-large")),
                            ("presentation.sort_order", json!(order)),
                            ("annotations.miru:contest-id", json!(district)),
                            ("annotations.miru:contest-name", json!(name)),
                        ],
                    ),
                );
                output_links.insert(
                    (area_id.clone(), contest_id.clone()),
                    row(
                        "AreaContests",
                        seat,
                        vec![
                            ("area.external_id", json!(area_id)),
                            ("contest.external_id", json!(contest_id)),
                        ],
                    ),
                );
                let mut candidate_order = 0;
                for candidate in 0..candidates.table.rows.len() {
                    if candidates.text(candidate, "POST_CODE")? != postcode
                        || candidates.text(candidate, "DISTRICTCODE")?
                            != district
                    {
                        continue;
                    }
                    let code = candidates.text(candidate, "CAND_CODE")?;
                    if used_candidates.insert(code.clone()) {
                        if let Some(photo) = candidates.picture(
                            candidate,
                            picture_index,
                            &mut source_photo_budget,
                        )? {
                            sql_pictures.insert(code.clone(), photo);
                        }
                    }
                    let photo = sql_pictures.get(&code);
                    if let Some(photo) = photo {
                        placement_budget.charge_picture(photo).map_err(
                            |why| {
                                problem(
                                    "candidate",
                                    candidate,
                                    "PICTURE",
                                    Code::InvalidValue,
                                    why,
                                )
                                .id("candidate.sql-photo")
                            },
                        )?;
                    }
                    candidate_order += 1;
                    let mut candidate_row = row(
                        "Candidates",
                        candidate,
                        vec![
                            (
                                "external_id",
                                json!(format!("{contest_id}:candidate:{code}")),
                            ),
                            ("contest.external_id", json!(contest_id)),
                            (
                                &localized(&language, "name"),
                                json!(candidates
                                    .name(candidate, "NAMEONBALLOT")?),
                            ),
                            ("presentation.sort_order", json!(candidate_order)),
                            ("annotations.miru:candidate-id", json!(code)),
                            (
                                "annotations.miru:candidate-name",
                                json!(candidates
                                    .text(candidate, "NAMEONBALLOT")?),
                            ),
                            (
                                "annotations.miru:candidate-setting",
                                json!("candidate"),
                            ),
                        ],
                    );
                    if let Some(photo) = photo {
                        set(
                            &mut candidate_row,
                            super::workbook_photo::COLUMN,
                            json!(photo.url),
                        );
                    }
                    let nominated_by =
                        candidates.optional(candidate, "NOMINATEDBY")?;
                    if party_list && explicitly_blank(nominated_by.as_deref()) {
                        // A party-list organization is the nominee itself:
                        // the source leaves NOMINATEDBY explicitly blank.
                        // MIRU's EML template omits <Affiliation> for an
                        // empty affiliation id, so the three keys are
                        // present and empty, never a party made up for it.
                        // NULL, or blank on another contest, stays without.
                        for key in PARTY_LIST_NO_AFFILIATION {
                            set(&mut candidate_row, key, json!(""));
                        }
                    }
                    if let Some(party) =
                        nominated_by.filter(|s| !s.trim().is_empty())
                    {
                        if let Some(&party_row) = pi.get(&party) {
                            let registered =
                                parties.name(party_row, "NAME_PARTY")?;
                            let short = parties
                                .optional(party_row, "SHORT_NAME")?
                                .filter(|name| !name.trim().is_empty());
                            set(
                                &mut candidate_row,
                                "annotations.miru:candidate-affiliation-id",
                                json!(party),
                            );
                            set(
                                &mut candidate_row,
                                "annotations.miru:candidate-affiliation-registered-name",
                                json!(registered),
                            );
                            set(
                                &mut candidate_row,
                                "annotations.miru:candidate-affiliation-party",
                                json!(short.as_deref().unwrap_or(&registered)),
                            );
                        } else {
                            unresolved_affiliations.insert(code.clone());
                            summary.unresolved_affiliations =
                                unresolved_affiliations.len();
                            if options.affiliation
                                != AffiliationPolicy::PreserveUnresolvedCode
                            {
                                return Err(problem("candidate",candidate,"NOMINATEDBY",Code::DanglingReference,"affiliation has no party row; explicitly preserve the unresolved code or provide an authoritative reference").into());
                            }
                            set(
                                &mut candidate_row,
                                "annotations.miru:candidate-affiliation-id",
                                json!(party),
                            );
                        }
                    }
                    output_candidates.insert(
                        format!("{contest_id}:candidate:{code}"),
                        candidate_row,
                    );
                }
            }
        }
    }
    summary.selected_candidates = used_candidates.len();
    summary.outside_scope_candidates =
        candidates.table.rows.len() - used_candidates.len();
    if summary.outside_scope_candidates > 0
        && options.scope != ScopePolicy::ConfiguredSeatsOnly
    {
        return Err(Problem::error(
            Code::NotApproved,
            "SQL table candidate",
            "candidate rows lie outside configured seats; review source scope explicitly",
        ).into());
    }
    if used_workbook_rows.len() != erows.len()
        || output_areas.len() != arows.len()
    {
        return Err(Problem::error(
            Code::BallotCoverage,
            "supplemental workbook",
            "election/area workbook rows and source-derived coverage differ",
        )
        .into());
    }
    let dates = dates()?;
    let mut schedules = Vec::new();
    for (i, original) in workbook.rows("scheduledevents").iter().enumerate() {
        // A row naming no election is the whole event's, as on the platform's
        // own sheet: the enrollment close (END_ENROLLMENT_PERIOD) can only be
        // that, because Step closes enrollment for every election at once.
        let alias = original
            .text("election_alias")
            .map(str::trim)
            .unwrap_or_default()
            .to_string();
        let election = if alias.is_empty() {
            None
        } else {
            Some(
                output_elections
                    .values()
                    .find(|r| r.text("alias") == Some(&alias))
                    .ok_or_else(|| {
                        Problem::error(
                            Code::DanglingReference,
                            original.origin(Some("election_alias")).to_string(),
                            "schedule alias has no configured election",
                        )
                    })?,
            )
        };
        let date = dates.get(&original.number).ok_or_else(|| {
            Problem::error(
                Code::MissingField,
                original.origin(Some("date")).to_string(),
                "schedule date is absent",
            )
        })?;
        let mut cells = Vec::with_capacity(4);
        if let Some(target) =
            super::schedule_scope::ScheduleTarget::from_row(original)?
        {
            cells.push(("election_event_type", json!(target.as_str())));
        }
        if let Some(election) = election {
            cells.push((
                "election.external_id",
                json!(text(election, "external_id")?),
            ));
        }
        cells.push(("event_type", json!(text(original, "type")?)));
        cells.push(("scheduled_datetime", json!(date)));
        schedules.push(row("ScheduledEvents", i, cells));
    }
    let mut voter_rows = match (options.census, options.voter_area_join) {
        (CensusPolicy::PreserveSourceVoters, Some(join)) => {
            build_source_voter_rows(dump, join, &precinct_area_index, summary)?
        }
        _ => Vec::new(),
    };
    let ert_voters =
        ert_voter_rows(workbook.sheet("voters"), &voter_rows, &output_areas)?;
    apply_voter_rows(
        workbook.sheet("voters"),
        &mut voter_rows,
        options.census,
    )?;

    let provenance = json!({
        "profile": PROFILE,
        "sourceSchema": summary.source_schema,
        "sqlSha256": summary.sql_sha256,
        "workbookSha256": summary.workbook_sha256,
        "defaultsWorkbook": summary.defaults_workbook,
        "decisionsSha256": summary.decisions_sha256,
        "sourceRows": summary.source_rows,
        "selectedCandidates": summary.selected_candidates,
        "excludedVoters": summary.excluded_voters,
        "preservedVoters": summary.preserved_voters,
        "excludedPollingCenters": summary.excluded_polling_centers,
        "excludedPrecinctRows": summary.excluded_precinct_rows,
        "unresolvedAffiliations": summary.unresolved_affiliations,
        "opaqueBinaryValuesRetainedInSource": summary.opaque_binary_values,
        "decisions": options
    });
    let provenance = super::canonical::compact(&provenance).map_err(|_| {
        Problem::error(
            Code::InvalidValue,
            "historical provenance",
            "could not encode conversion provenance",
        )
    })?;
    set(
        &mut event,
        "annotations.import:provenance",
        json!(provenance),
    );
    // A historical event predates `ballot_identity`, and the platform has
    // always read an event that names none as voter-id: the conversion keeps
    // that mode rather than letting the build treat it as a new, pseudonymous
    // configuration. A mode the supplemental workbook names is kept.
    let named = event
        .get("presentation.ballot_identity")
        .is_some_and(|mode| match mode {
            Value::Null => false,
            Value::String(text) => !text.trim().is_empty(),
            _ => true,
        });
    if !named {
        set(
            &mut event,
            "presentation.ballot_identity",
            json!(crate::types::vote_privacy::BallotIdentity::VoterId),
        );
    }
    apply_contest_rows(workbook.rows("contests"), &mut output_contests)?;
    apply_candidate_rows(
        workbook.rows("candidates"),
        &mut output_candidates,
        &mut placement_budget,
    )?;
    if options.ert_test_elections {
        add_test_twins(
            &mut output_elections,
            &mut output_contests,
            &mut output_candidates,
            &mut output_links,
            &mut schedules,
        )?;
    }
    area_voter_restrictions(
        &mut voter_rows,
        &output_elections,
        &output_contests,
        &output_links,
        summary,
    );
    if options.ert_test_elections && ert_voters.is_empty() {
        // The ERT event is never given the official roster instead.
        return Err(Problem::error(
            Code::NotApproved,
            "sheet Voters",
            "the ERT event needs its synthetic test voters: mark them in Voters with ert = TRUE and area_name; real voters are never its roster",
        )
        .id("ert.roster-missing")
        .into());
    }
    if !ert_voters.is_empty() {
        check_ert_eligibility(
            &ert_voters,
            options.ert_test_elections,
            &output_elections,
            &output_contests,
            &output_links,
        )?;
    }
    let aliases: BTreeMap<String, String> = output_elections
        .values()
        .filter_map(|r| {
            Some((
                r.text("alias")?.to_string(),
                r.text("external_id")?.to_string(),
            ))
        })
        .collect();
    let mut sheets = vec![
        rows_sheet("ElectionEvent", vec![event]),
        rows_sheet("Elections", output_elections.into_values().collect()),
        rows_sheet("Areas", output_areas.into_values().collect()),
        rows_sheet("Contests", output_contests.into_values().collect()),
        rows_sheet("Candidates", output_candidates.into_values().collect()),
        rows_sheet("AreaContests", output_links.into_values().collect()),
        rows_sheet("ScheduledEvents", schedules),
    ];
    if !voter_rows.is_empty() {
        sheets.push(rows_sheet("Voters", voter_rows));
    }
    if !ert_voters.is_empty() {
        sheets.push(rows_sheet("ErtVoters", ert_voters));
    }
    // What the dump cannot hold about the realm (its display name, the login
    // stylesheet) is the build's to check, the same as for any workbook.
    if let Some(parameters) = workbook.sheet("parameters") {
        sheets.push(parameters.clone());
    }
    for key in PASSED_THROUGH {
        if let Some(sheet) = workbook.sheet(key) {
            sheets.push(match *key {
                "reports" => reports_by_alias(sheet, &aliases)?,
                _ => sheet.clone(),
            });
        }
    }
    summary.generated_rows = sheets
        .iter()
        .map(|s| (s.name.clone(), s.rows.len()))
        .collect();
    Ok(Workbook::new(sheets)?)
}

/// The area a source voter joins, with the canonical COMELEC location values the
/// registration selects and the enrollment approval matrix compare, derived from
/// the area the same way the registration option lists are (see `format_embassy`).
#[derive(Debug, Clone, PartialEq, Eq)]
struct VoterArea {
    external_id: String,
    /// The `country` attribute value: `"<country>/<embassy>"`, matching a
    /// `country_list` option.
    country: String,
    /// The `embassy` attribute value, matching an `embassy_list` option.
    embassy: String,
}

use super::historical_locations::{format_embassy, format_place, location};
/// Derive the canonical `(country, embassy)` attribute values from a resolved area
/// row, matching the registration option lists (`gen_keycloak_context`): the embassy
/// is `format_embassy(area.description)` and the country is
/// `format_embassy(area.name)` up to a dash, joined to the embassy with `/`.
fn voter_location(area: &Row) -> (String, String) {
    location(
        area.text("name").unwrap_or(""),
        area.text("description").unwrap_or(""),
    )
}

type VoterLocation = (String, String, String);

struct MailOfficeKey {
    location: VoterLocation,
    proven: bool,
}

/// A source office key only earns a mapping if the same selected barangay has
/// the exact geographic ID and independently names the same city. Keep
/// unproven keys visible for collision detection, never as usable mappings.
fn mail_office_key(
    populations: &Data<'_>,
    pop: usize,
    province: &str,
    municipality: &str,
    city: &str,
    barangays: &Data<'_>,
    bgy: usize,
) -> Result<Option<MailOfficeKey>, Problem> {
    let barangay = populations.text(pop, "BRGY_CODE")?;
    if [province, municipality, &barangay]
        .iter()
        .any(|part| part.trim().is_empty())
    {
        return Ok(None);
    }
    let proven = barangays.text(bgy, "ID_BARANGAY")?
        == format!("{city}{barangay}")
        && barangays
            .table
            .columns
            .iter()
            .any(|column| column == "ID_CITY")
        && barangays.optional(bgy, "ID_CITY")?.as_deref() == Some(city);
    Ok(Some(MailOfficeKey {
        location: (municipality.to_owned(), barangay, String::new()),
        proven,
    }))
}

#[derive(Clone, PartialEq, Eq)]
enum VoterAreaMatch {
    InScope(VoterArea),
    OutOfScope,
    Ambiguous,
    Unproven,
}

/// Records all source rows, including excluded ones, before looking up voters.
/// For the coarser post-qualification mail key, keep disagreements as unusable
/// keys and report them only for voters who use them. Other joins stay strict
/// even for unused keys.
struct VoterAreaIndex {
    locations: BTreeMap<VoterLocation, VoterAreaMatch>,
    offices: BTreeMap<VoterLocation, VoterAreaMatch>,
    defer_mail_conflicts: bool,
    use_office_codes: bool,
}

impl VoterAreaIndex {
    fn new(schema: SourceSchema, join: Option<VoterAreaJoin>) -> Self {
        Self {
            locations: BTreeMap::new(),
            offices: BTreeMap::new(),
            defer_mail_conflicts: schema == SourceSchema::PostQualification
                && matches!(
                    join,
                    Some(
                        VoterAreaJoin::MailCountryEmbassy
                            | VoterAreaJoin::PostQualificationMailOfficeCodes
                    )
                ),
            use_office_codes: join
                == Some(VoterAreaJoin::PostQualificationMailOfficeCodes),
        }
    }

    fn record(
        &mut self,
        key: &VoterLocation,
        office: Option<&MailOfficeKey>,
        area: Option<VoterArea>,
        row: usize,
    ) -> Result<(), Problem> {
        let outcome =
            area.map_or(VoterAreaMatch::OutOfScope, VoterAreaMatch::InScope);
        if let Some(office) = office {
            let office_outcome = if office.proven {
                outcome.clone()
            } else {
                VoterAreaMatch::Unproven
            };
            Self::insert(
                &mut self.offices,
                &office.location,
                office_outcome,
                true,
                row,
            )?;
        }
        Self::insert(
            &mut self.locations,
            key,
            outcome,
            self.defer_mail_conflicts,
            row,
        )
    }

    fn insert(
        index: &mut BTreeMap<VoterLocation, VoterAreaMatch>,
        key: &VoterLocation,
        outcome: VoterAreaMatch,
        defer_conflicts: bool,
        row: usize,
    ) -> Result<(), Problem> {
        match index.entry(key.clone()) {
            Entry::Vacant(entry) => {
                entry.insert(outcome);
            }
            Entry::Occupied(mut entry) if entry.get() != &outcome => {
                if !defer_conflicts {
                    return Err(problem(
                        "pop",
                        row,
                        "PRECINCT",
                        Code::DuplicateId,
                        "a voter location (province, municipality and, by precinct, the precinct) maps to two different areas or scopes",
                    ));
                }
                // Do not let a later agreeing row pick one side of a conflict.
                entry.insert(VoterAreaMatch::Ambiguous);
            }
            Entry::Occupied(_) => {}
        }
        Ok(())
    }

    fn area(
        &self,
        key: &VoterLocation,
        voter_row: usize,
        column: &str,
        unmatched: &str,
    ) -> Result<&VoterArea, Problem> {
        use VoterAreaMatch::{Ambiguous, InScope, OutOfScope};
        let direct = self.locations.get(key);
        let office = self.offices.get(key);
        let rejected =
            |code, message| problem("voters", voter_row, column, code, message);
        let disagree = "the ordinary mail key and the reviewed office key disagree on the voter area or scope";
        match (direct, office) {
            (Some(Ambiguous), _) | (_, Some(Ambiguous)) => Err(rejected(
                Code::DuplicateId,
                "voter mail location maps to different areas or scopes in the source; resolve the conflicting source mappings before import",
            )),
            (Some(InScope(direct)), Some(InScope(office))) if direct != office => {
                Err(rejected(Code::ConflictingColumns, disagree))
            }
            (Some(InScope(_)), Some(OutOfScope)) | (Some(OutOfScope), Some(InScope(_))) => {
                Err(rejected(Code::ConflictingColumns, disagree))
            }
            // The office key fills an absent ordinary key, never an excluded
            // or conflicting one. A single unproven office key cannot assign a voter.
            (Some(InScope(area)), _) | (None, Some(InScope(area))) => Ok(area),
            _ => Err(rejected(Code::DanglingReference, unmatched)),
        }
    }
}

/// Build the census rows for `CensusPolicy::PreserveSourceVoters`.
///
/// Every source voter is preserved and written under the canonical COMELEC user
/// attribute keys that enrollment matching reads (the registration user profile in
/// keycloak.hbs and `approvalMatrix.json`, which compares
/// firstName/middleName/lastName/dateOfBirth/embassy):
/// - `username` ← source `ID`; `first_name`/`last_name` ← `FIRSTNAME`/`LASTNAME`
///   (build_voters maps these to Keycloak `firstName`/`lastName`);
/// - `middleName` ← `MATERNALNAME` (Philippine naming: the mother's maiden surname
///   is the middle name — an explicit, documented mapping);
/// - `suffix` ← `SUFFIX`;
/// - `dateOfBirth` ← `DOBYEAR`/`DOBMONTH`/`DOBDAY` composed as `yyyy-MM-dd` (the
///   Scanovate store format); when all three parts are absent the date stays blank;
/// - `sex` ← `SEX` when supplied, as the `M` or `F` code read by reporting;
/// - `country`/`embassy` are the display values the registration selects use and the
///   matrix compares, derived from the voter's resolved area the same way the option
///   lists are (`embassy = format_embassy(area.description)`,
///   `country = format_embassy(area.name)` up to a dash, joined to the embassy) — so
///   they match. The raw source post/country codes are kept as
///   `source_country`/`source_embassy` for audit.
/// Alongside the canonical fields, the raw source values are kept for audit:
/// `source_maternal_name`, `source_suffix`, `source_dob_year`/`_month`/`_day`,
/// `source_country`/`source_embassy` (the SQL codes) and, from a legacy dump,
/// `source_precinct`. A legacy abroad status is kept raw as `source_abroad_status`
/// with no eligibility inference; a post-qualification dump has neither column.
/// A supplied date of birth that is incomplete or not a real calendar date, and an
/// area with no embassy/country label, each raise a visible per-row problem rather
/// than a silent blank. Email, mobile and password are intentionally left unset;
/// enrollment collects them later, so the build is told not to warn about them. Source columns outside this mapping are not carried.
///
/// Each voter joins to an area through the crosswalk recorded while the areas were
/// built, keyed as the join decides: `(COUNTRY, EMBASSY, PRECINCT)` against
/// `(PROV_CODE, MUN_CODE, PRECINCT)`, or the post-qualification
/// `(MAILCOUNTRY, MAILEMBASSY)` against `(PROV_CODE, MUN_CODE)`. Only the
/// separately reviewed office-code mode also checks `(MUN_CODE, BRGY_CODE)`.
/// A voter whose location has no in-scope area raises a visible per-row error
/// rather than being silently dropped.
fn build_source_voter_rows(
    dump: &SqlDump,
    join: VoterAreaJoin,
    precinct_area_index: &VoterAreaIndex,
    summary: &mut Summary,
) -> Result<Vec<Row>, Report> {
    let columns: &[&str] = match join {
        VoterAreaJoin::PopulationPrecinctTuple => &[
            "ID",
            "FIRSTNAME",
            "LASTNAME",
            "COUNTRY",
            "EMBASSY",
            "PRECINCT",
            "ABROADSTATUS",
        ],
        VoterAreaJoin::MailCountryEmbassy
        | VoterAreaJoin::PostQualificationMailOfficeCodes => {
            &["ID", "FIRSTNAME", "LASTNAME", "MAILCOUNTRY", "MAILEMBASSY"]
        }
    };
    let voters = Data::new(dump, "voters", columns)?;
    let mut rows = Vec::with_capacity(voters.table.rows.len());
    let mut report = Report::default();
    let mut usernames = BTreeSet::new();
    // Every row is checked, so the refusal names each failing voter rather than
    // only the first one.
    for v in 0..voters.table.rows.len() {
        match source_voter_row(
            &voters,
            v,
            join,
            precinct_area_index,
            &mut usernames,
        ) {
            Ok(voter) => rows.push(voter),
            Err(p) => report.push(p),
        }
    }
    if report.has_errors() {
        return Err(report);
    }
    summary.preserved_voters = rows.len();
    Ok(rows)
}

/// One source voter as a census row, or the first problem in that row.
fn source_voter_row(
    voters: &Data<'_>,
    v: usize,
    join: VoterAreaJoin,
    precinct_area_index: &VoterAreaIndex,
    usernames: &mut BTreeSet<String>,
) -> Result<Row, Problem> {
    {
        let username = voters.name(v, "ID")?;
        if !usernames.insert(username.clone()) {
            return Err(problem(
                "voters",
                v,
                "ID",
                Code::DuplicateId,
                "voter id is duplicated",
            ));
        }
        let (country_column, embassy_column, precinct_column, message) =
            match join {
                VoterAreaJoin::PopulationPrecinctTuple => (
                    "COUNTRY",
                    "EMBASSY",
                    Some("PRECINCT"),
                    "voter (country, embassy, precinct) has no in-scope area; the matching source polling row is absent or out of scope",
                ),
                VoterAreaJoin::MailCountryEmbassy => (
                    "MAILCOUNTRY",
                    "MAILEMBASSY",
                    None,
                    "voter (mail country, mail embassy) has no in-scope area; the matching source polling row is absent or out of scope",
                ),
                VoterAreaJoin::PostQualificationMailOfficeCodes => (
                    "MAILCOUNTRY",
                    "MAILEMBASSY",
                    None,
                    "voter mail location has no verified in-scope ordinary or office key in the source",
                ),
            };
        let country = voters.text(v, country_column)?;
        let embassy = voters.text(v, embassy_column)?;
        let precinct = precinct_column
            .map(|column| voters.text(v, column))
            .transpose()?
            .unwrap_or_default();
        let area = precinct_area_index.area(
            &(country.clone(), embassy.clone(), precinct.clone()),
            v,
            precinct_column.unwrap_or(embassy_column),
            message,
        )?;
        // The area must carry a usable embassy/country label, or enrollment matching
        // would compare against a blank value. Surface it instead of emitting one.
        if area.embassy.is_empty()
            || area.country.split('/').next().unwrap_or("").is_empty()
        {
            return Err(problem(
                "voters",
                v,
                "EMBASSY",
                Code::MissingField,
                "the voter's area has no embassy/country label (its source name or description is blank)",
            ));
        }
        // Optional source columns: carry the value when present, blank when the row
        // (or, for other clients, the whole column) is absent. build_voters drops a
        // column that is blank for every voter.
        let optional = |column: &str| -> Result<String, Problem> {
            if voters.table.columns.iter().any(|c| c == column) {
                Ok(voters.optional(v, column)?.unwrap_or_default())
            } else {
                Ok(String::new())
            }
        };
        let (dob_year, dob_month, dob_day) = (
            optional("DOBYEAR")?,
            optional("DOBMONTH")?,
            optional("DOBDAY")?,
        );
        let date_of_birth =
            compose_date_of_birth(&dob_year, &dob_month, &dob_day)
                .map_err(|(column, reason)| {
                    problem("voters", v, column, Code::InvalidValue, reason)
                })?
                .unwrap_or_default();
        let mut columns = vec![
            ("username", json!(username)),
            ("area.external_id", json!(area.external_id)),
            // Canonical COMELEC identity attributes, named exactly as the
            // registration user profile and the enrollment approval matrix read
            // them (keycloak.hbs user profile; approvalMatrix.json compares
            // firstName/middleName/lastName/dateOfBirth/embassy). first_name and
            // last_name become Keycloak firstName/lastName in build_voters.
            ("first_name", json!(voters.text(v, "FIRSTNAME")?)),
            ("last_name", json!(voters.text(v, "LASTNAME")?)),
            ("middleName", json!(optional("MATERNALNAME")?)),
            ("suffix", json!(optional("SUFFIX")?)),
            ("dateOfBirth", json!(date_of_birth)),
            // Location under the canonical keys the registration selects and the
            // matrix compare. The values are derived from the voter's resolved
            // area the same way the registration option lists are, so they match.
            ("country", json!(area.country)),
            ("embassy", json!(area.embassy)),
            // Raw source values kept for audit (parent asked for raw preservation):
            // the identity components as supplied, the post/country codes and
            // precinct as they appear in the SQL, and the abroad status verbatim
            // (never turned into eligibility). build_voters drops any all-blank one.
            ("source_maternal_name", json!(optional("MATERNALNAME")?)),
            ("source_suffix", json!(optional("SUFFIX")?)),
            ("source_dob_year", json!(dob_year)),
            ("source_dob_month", json!(dob_month)),
            ("source_dob_day", json!(dob_day)),
            ("source_country", json!(country)),
            ("source_embassy", json!(embassy)),
        ];
        match optional("SEX")?.trim() {
            "" => {}
            sex @ ("M" | "F") => columns.push(("sex", json!(sex))),
            _ => {
                return Err(problem(
                    "voters",
                    v,
                    "SEX",
                    Code::InvalidValue,
                    "voter sex must be M or F when supplied",
                ));
            }
        }
        // Legacy only: a post-qualification dump has neither column, and an
        // always-blank one would only be dropped again with a warning.
        if precinct_column.is_some() {
            columns.push(("source_precinct", json!(precinct)));
        }
        if voters.table.columns.iter().any(|c| c == "ABROADSTATUS") {
            columns.push((
                "source_abroad_status",
                json!(optional("ABROADSTATUS")?),
            ));
        }
        Ok(row("Voters", v, columns))
    }
}

/// Compose a `dateOfBirth` in the `yyyy-MM-dd` form the Scanovate authenticator
/// stores (`storeDateFormat`) and the approval matrix compares.
///
/// If all parts are absent the census leaves the date unset. A partially
/// supplied or invalid date reports the source column and a safe explanation.
fn compose_date_of_birth(
    year: &str,
    month: &str,
    day: &str,
) -> Result<Option<String>, (&'static str, &'static str)> {
    let (year, month, day) = (year.trim(), month.trim(), day.trim());
    if year.is_empty() && month.is_empty() && day.is_empty() {
        return Ok(None);
    }
    let part_error = |text: &str, column: &'static str| {
        let reason = if text.is_empty() {
            "voter date of birth component is missing"
        } else {
            "voter date of birth component must be numeric"
        };
        (column, reason)
    };
    let year = year
        .parse::<i32>()
        .map_err(|_| part_error(year, "DOBYEAR"))?;
    if !(1..=9999).contains(&year) {
        return Err((
            "DOBYEAR",
            "voter date of birth year must be between 1 and 9999",
        ));
    }
    let month = month
        .parse::<u32>()
        .map_err(|_| part_error(month, "DOBMONTH"))?;
    if !(1..=12).contains(&month) {
        return Err((
            "DOBMONTH",
            "voter date of birth month must be between 1 and 12",
        ));
    }
    let day = day.parse::<u32>().map_err(|_| part_error(day, "DOBDAY"))?;
    chrono::NaiveDate::from_ymd_opt(year, month, day)
        .map(|date| Some(date.format("%Y-%m-%d").to_string()))
        .ok_or(("DOBDAY", "voter date of birth is not a real calendar date"))
}

/// A timezone-less date at the reviewed UTC offset. There is no implicit one.
fn offset_instant(
    naive: NaiveDateTime,
    offset: Option<i32>,
    at: &str,
) -> Result<String, Problem> {
    // Within ±14 hours every offset is valid and every local time has exactly
    // one instant, so the reviewed offset is the only thing that can be missing.
    let zone = offset
        .filter(|n| (-840..=840).contains(n))
        .and_then(|n| FixedOffset::east_opt(n * 60))
        .ok_or_else(|| {
            Problem::error(
                Code::NotApproved,
                at,
                "timezone-less dates require an explicit UTC offset in minutes",
            )
        })?;
    Ok(
        DateTime::<FixedOffset>::from_naive_utc_and_offset(naive - zone, zone)
            .to_rfc3339(),
    )
}

fn historical_dates(
    bytes: &[u8],
    offset: Option<i32>,
) -> Result<BTreeMap<usize, String>, Problem> {
    use calamine::{Data, Reader, Xlsx};
    use std::io::Cursor;
    let mut book: Xlsx<_> = Xlsx::new(Cursor::new(bytes)).map_err(|_| {
        Problem::error(Code::Unreadable, "workbook", "cannot read date cells")
    })?;
    let name = book
        .sheet_names()
        .iter()
        .find(|n| super::sheet::normalise_sheet_name(n) == "scheduledevents")
        .cloned()
        .ok_or_else(|| {
            Problem::error(
                Code::MissingField,
                "sheet ScheduledEvents",
                "schedule sheet is required",
            )
        })?;
    let range = book.worksheet_range(&name).map_err(|_| {
        Problem::error(
            Code::Unreadable,
            "sheet ScheduledEvents",
            "cannot read schedule dates",
        )
    })?;
    let column = range
        .rows()
        .next()
        .and_then(|r| {
            r.iter()
                .position(|v| matches!(v,Data::String(s) if s.trim()=="date"))
        })
        .ok_or_else(|| {
            Problem::error(
                Code::MissingField,
                "sheet ScheduledEvents column date",
                "date column is required",
            )
        })?;
    let mut dates = BTreeMap::new();
    for (i, row) in range.rows().enumerate().skip(1) {
        let Some(value) = row.get(column) else {
            continue;
        };
        if matches!(value, Data::Empty) {
            continue;
        }
        let at = format!("sheet ScheduledEvents row {} column date", i + 1);
        let naive = match value {
            Data::DateTime(excel) if !excel.is_duration() => {
                excel.as_datetime()
            }
            Data::String(s) | Data::DateTimeIso(s) => {
                if let Ok(date) = DateTime::parse_from_rfc3339(s) {
                    dates.insert(i + 1, date.to_rfc3339());
                    continue;
                }
                ["%Y-%m-%d %H:%M:%S", "%Y-%m-%dT%H:%M:%S"]
                    .iter()
                    .find_map(|f| NaiveDateTime::parse_from_str(s, f).ok())
            }
            _ => None,
        }
        .ok_or_else(|| {
            Problem::error(
                Code::InvalidValue,
                &at,
                "date must be an instant or an Excel date",
            )
        })?;
        dates.insert(i + 1, offset_instant(naive, offset, &at)?);
    }
    Ok(dates)
}

#[cfg(test)]
#[path = "historical_tests.rs"]
mod tests;
