// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Which area the voters of an identity provider vote in: the lookup tables of
//! the election event's lookup mappers whose target is the voter's area.
//!
//! Administrators read and replace a table as a CSV file. Replacing it moves
//! it from the mapper's settings, which Keycloak reads from its database on
//! every login, to the realm, which it keeps in memory.

use crate::postgres::area::get_event_areas;
use crate::postgres::document::get_document;
use crate::services::documents::{get_document_as_temp_file, upload_and_return_document};
use anyhow::{anyhow, Context, Result};
use deadpool_postgres::Transaction;
use keycloak::types::IdentityProviderMapperRepresentation;
use sequent_core::services::keycloak::{
    get_lookup_mappers, lookup_table_attribute, lookup_table_text, save_lookup_table,
    LookupKeyCase, LookupTable, LookupTableError, RealmLookupMappers, DEFAULT_LOOKUP_SEPARATOR,
    LOOKUP_SEPARATOR, LOOKUP_SOURCES, LOOKUP_TARGET, LOOKUP_TARGET_ATTRIBUTE,
    MULTIVALUED_DELIMITER,
};
use sequent_core::types::hasura::core::Area;
use sequent_core::types::keycloak::AREA_ID_ATTR_NAME;
use sequent_core::util::integrity_check::integrity_check;
use sequent_core::util::temp_path::write_into_named_temp_file;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use strum_macros::Display;
use tracing::{info, instrument};

const KEY_COLUMN: &str = "key";
const AREA_ID_COLUMN: &str = "area_id";
const AREA_NAME_COLUMN: &str = "area_name";
const LINE_BREAKS: [char; 2] = ['\n', '\r'];
const CSV_MEDIA_TYPE: &str = "text/csv";

const USERNAME_TARGET: &str = "USERNAME";

/// Errors reported for one file; the rest are only counted.
const MAX_REPORTED_ERRORS: usize = 50;
/// Areas without a key listed for one mapper; the rest are only counted.
const MAX_LISTED_AREAS: usize = 50;

/// Why a mapping can't be exported or imported until the administrator
/// changes something.
#[derive(Debug, Clone, PartialEq, Eq, Display)]
pub enum IdpAreaMappingRefusal {
    #[strum(to_string = "the area mapper no longer exists")]
    MissingMapper,
    #[strum(to_string = "the current table isn't valid: {0}")]
    InvalidTable(LookupTableError),
    #[strum(to_string = "the key '{0}' would become a range in the file")]
    RangeLikeKey(String),
    #[strum(
        to_string = "Keycloak must be upgraded first, its current version would give voters a wrong area"
    )]
    KeycloakTooOld,
}

impl std::error::Error for IdpAreaMappingRefusal {}

/// Where a mapper's table is kept.
#[allow(non_camel_case_types)]
#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdpAreaMappingStorage {
    /// In the mapper's settings.
    MAPPER,
    /// In a realm attribute.
    REALM,
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct IdpAreaMapping {
    pub idp_alias: String,
    pub mapper_id: String,
    pub mapper_name: String,
    /// Values sent by the identity provider that make up a key, in order.
    pub sources: Vec<String>,
    pub separator: String,
    pub storage: IdpAreaMappingStorage,
    /// Whether Keycloak can read the table once it's in the realm.
    pub realm_tables_supported: bool,
    pub key_count: usize,
    pub mapped_area_count: usize,
    pub unmapped_area_count: usize,
    /// Names of the first areas without a key.
    pub unmapped_areas: Vec<String>,
    /// Areas in the table that the election event doesn't have.
    pub unknown_area_count: usize,
    /// Why Keycloak refuses the table, which fails every login that uses it.
    pub error: Option<String>,
}

#[allow(non_camel_case_types)]
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdpAreaMappingExportContent {
    /// The whole table.
    MAPPING,
    /// The areas without a key, as rows whose key is empty.
    UNMAPPED_AREAS,
}

impl IdpAreaMappingExportContent {
    fn file_name(self) -> &'static str {
        match self {
            Self::MAPPING => "idp-area-mapping",
            Self::UNMAPPED_AREAS => "idp-areas-without-key",
        }
    }
}

#[allow(non_camel_case_types)]
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdpAreaMappingImportMode {
    /// Check the file and report what it would do.
    VALIDATE,
    /// Replace the table, unless the file has errors.
    APPLY,
}

#[allow(non_camel_case_types)]
#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdpAreaMappingErrorKind {
    MISSING_COLUMNS,
    MALFORMED_ROW,
    INVALID_KEY,
    CONFLICTING_KEY,
    OVERLAPPING_RANGE,
    UNKNOWN_AREA,
    EMPTY_FILE,
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct IdpAreaMappingError {
    pub line: Option<u64>,
    pub kind: IdpAreaMappingErrorKind,
    pub value: String,
}

/// What a file changes in the current table.
#[derive(Serialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct IdpAreaMappingChanges {
    pub added_key_count: usize,
    pub removed_key_count: usize,
    /// Keys that map to another area.
    pub moved_key_count: usize,
}

#[derive(Serialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct IdpAreaMappingImport {
    pub applied: bool,
    /// `None` when the current table can't be read.
    pub changes: Option<IdpAreaMappingChanges>,
    pub key_count: usize,
    pub mapped_area_count: usize,
    pub unmapped_area_count: usize,
    pub error_count: usize,
    pub errors: Vec<IdpAreaMappingError>,
}

fn config_value<'a>(mapper: &'a IdentityProviderMapperRepresentation, key: &str) -> &'a str {
    mapper
        .config
        .as_ref()
        .and_then(|config| config.get(key))
        .map(String::as_str)
        .unwrap_or_default()
}

fn sets_the_area(mapper: &IdentityProviderMapperRepresentation) -> bool {
    config_value(mapper, LOOKUP_TARGET) != USERNAME_TARGET
        && config_value(mapper, LOOKUP_TARGET_ATTRIBUTE) == AREA_ID_ATTR_NAME
}

/// The mapper's table. `None` when it has none and stores what the identity
/// provider sends.
fn mapper_table(
    mapper: &IdentityProviderMapperRepresentation,
    realm_tables: &HashMap<String, String>,
) -> Result<Option<LookupTable>, LookupTableError> {
    let empty = HashMap::new();
    let config = mapper.config.as_ref().unwrap_or(&empty);
    let case = LookupKeyCase::of(config)?;
    lookup_table_text(config, realm_tables)?
        .map(|text| LookupTable::parse(text, case))
        .transpose()
}

fn area_name(area: &Area) -> &str {
    area.name
        .as_deref()
        .filter(|name| !name.trim().is_empty())
        .unwrap_or(&area.id)
}

struct AreaCoverage<'a> {
    mapped_count: usize,
    /// The event's areas without a key, by name.
    unmapped: Vec<&'a Area>,
    /// Areas in the table that the event doesn't have.
    unknown_count: usize,
}

fn area_coverage<'a>(table: &LookupTable, areas: &'a [Area]) -> AreaCoverage<'a> {
    let used: HashSet<String> = table
        .rows()
        .iter()
        .map(|row| row.value.to_ascii_lowercase())
        .collect();
    let (mapped, mut unmapped): (Vec<_>, Vec<_>) = areas
        .iter()
        .partition(|area| used.contains(area.id.as_str()));
    unmapped.sort_by_key(|area| (area_name(area), &area.id));
    AreaCoverage {
        mapped_count: mapped.len(),
        unmapped,
        unknown_count: used.len() - mapped.len(),
    }
}

fn changes(current: &LookupTable, new: &LookupTable) -> IdpAreaMappingChanges {
    let areas_by_key = |table: &LookupTable| -> HashMap<String, String> {
        table
            .rows()
            .iter()
            .map(|row| (row.key.clone(), row.value.to_ascii_lowercase()))
            .collect()
    };
    let (current, new) = (areas_by_key(current), areas_by_key(new));
    let kept: Vec<_> = new
        .iter()
        .filter_map(|(key, area)| Some((area, current.get(key)?)))
        .collect();
    IdpAreaMappingChanges {
        added_key_count: new.len() - kept.len(),
        removed_key_count: current.len() - kept.len(),
        moved_key_count: kept.iter().filter(|(new, old)| new != old).count(),
    }
}

fn describe(
    mapper: &IdentityProviderMapperRepresentation,
    realm: &RealmLookupMappers,
    areas: &[Area],
) -> IdpAreaMapping {
    let (table, error) = match mapper_table(mapper, &realm.attributes) {
        Ok(table) => (table.unwrap_or_default(), None),
        Err(error) => (LookupTable::default(), Some(error.to_string())),
    };
    let coverage = area_coverage(&table, areas);
    let separator = config_value(mapper, LOOKUP_SEPARATOR);
    IdpAreaMapping {
        idp_alias: mapper.identity_provider_alias.clone().unwrap_or_default(),
        mapper_id: mapper.id.clone().unwrap_or_default(),
        mapper_name: mapper.name.clone().unwrap_or_default(),
        sources: config_value(mapper, LOOKUP_SOURCES)
            .split(MULTIVALUED_DELIMITER)
            .map(str::trim)
            .filter(|source| !source.is_empty())
            .map(str::to_string)
            .collect(),
        separator: if separator.is_empty() {
            DEFAULT_LOOKUP_SEPARATOR.to_string()
        } else {
            separator.to_string()
        },
        storage: match mapper.config.as_ref().and_then(lookup_table_attribute) {
            Some(_) => IdpAreaMappingStorage::REALM,
            None => IdpAreaMappingStorage::MAPPER,
        },
        realm_tables_supported: realm.realm_tables_supported,
        key_count: table.rows().len(),
        mapped_area_count: coverage.mapped_count,
        unmapped_area_count: coverage.unmapped.len(),
        unmapped_areas: coverage
            .unmapped
            .iter()
            .take(MAX_LISTED_AREAS)
            .map(|area| area_name(area).replace(LINE_BREAKS, " "))
            .collect(),
        unknown_area_count: coverage.unknown_count,
        error,
    }
}

/// Writes rows of a key, an area id and an area name.
fn write_csv<'a>(rows: impl Iterator<Item = (&'a str, &'a str, &'a str)>) -> Result<Vec<u8>> {
    let mut writer = csv::Writer::from_writer(vec![]);
    writer.write_record([KEY_COLUMN, AREA_ID_COLUMN, AREA_NAME_COLUMN])?;
    for (key, area_id, name) in rows {
        writer.write_record([key, area_id, &name.replace(LINE_BREAKS, " ")])?;
    }
    writer
        .into_inner()
        .map_err(|error| anyhow!("Error writing the CSV file: {error}"))
}

fn mapping_csv(table: &LookupTable, areas: &[Area]) -> Result<Vec<u8>> {
    if let Some(key) = table.range_like_key() {
        return Err(IdpAreaMappingRefusal::RangeLikeKey(key.to_string()).into());
    }
    let names: HashMap<&str, &str> = areas
        .iter()
        .map(|area| (area.id.as_str(), area.name.as_deref().unwrap_or_default()))
        .collect();
    write_csv(table.rows().iter().map(|row| {
        let name = names.get(row.value.to_ascii_lowercase().as_str());
        (
            row.key.as_str(),
            row.value.as_str(),
            name.copied().unwrap_or_default(),
        )
    }))
}

fn unmapped_areas_csv(table: &LookupTable, areas: &[Area]) -> Result<Vec<u8>> {
    write_csv(
        area_coverage(table, areas)
            .unmapped
            .into_iter()
            .map(|area| {
                (
                    "",
                    area.id.as_str(),
                    area.name.as_deref().unwrap_or_default(),
                )
            }),
    )
}

/// Line where a record starts. The reader's position is before the line
/// breaks that separate it from the previous one.
fn record_line(data: &[u8], position: Option<&csv::Position>) -> Option<u64> {
    let position = position?;
    let line_breaks = data
        .get(usize::try_from(position.byte()).ok()?..)?
        .iter()
        .take_while(|byte| matches!(byte, b'\r' | b'\n'))
        .filter(|byte| **byte == b'\n')
        .count();
    Some(position.line() + u64::try_from(line_breaks).ok()?)
}

/// An unclosed quote takes the next rows into the field.
fn has_unclosed_quote(record: &csv::StringRecord) -> bool {
    record.iter().any(|field| field.contains(LINE_BREAKS))
}

/// Reads a CSV file with the columns `key` and `area_id`. Others are ignored.
fn read_csv(
    data: &[u8],
    areas: &[Area],
    case: LookupKeyCase,
) -> (LookupTable, Vec<IdpAreaMappingError>) {
    let mut table = LookupTable::new(case);
    let mut errors = vec![];
    let mut reader = csv::ReaderBuilder::new().flexible(true).from_reader(data);
    let headers = reader.headers().cloned().unwrap_or_default();
    if has_unclosed_quote(&headers) {
        errors.push(IdpAreaMappingError {
            line: Some(1),
            kind: IdpAreaMappingErrorKind::MALFORMED_ROW,
            value: String::new(),
        });
        return (table, errors);
    }
    let column = |name: &str| {
        headers
            .iter()
            // Spreadsheets start the file with a byte order mark.
            .position(|header| header.trim_start_matches('\u{feff}').trim() == name)
    };
    let (Some(key_column), Some(id_column)) = (column(KEY_COLUMN), column(AREA_ID_COLUMN)) else {
        errors.push(IdpAreaMappingError {
            line: Some(1),
            kind: IdpAreaMappingErrorKind::MISSING_COLUMNS,
            value: String::new(),
        });
        return (table, errors);
    };

    let area_ids: HashSet<&str> = areas.iter().map(|area| area.id.as_str()).collect();
    let mut row_lines = vec![];
    for record in reader.records() {
        let record = match record {
            Ok(record) => record,
            Err(error) => {
                errors.push(IdpAreaMappingError {
                    line: record_line(data, error.position()),
                    kind: IdpAreaMappingErrorKind::MALFORMED_ROW,
                    value: String::new(),
                });
                continue;
            }
        };
        let line = record_line(data, record.position());
        if has_unclosed_quote(&record) {
            errors.push(IdpAreaMappingError {
                line,
                kind: IdpAreaMappingErrorKind::MALFORMED_ROW,
                value: String::new(),
            });
            continue;
        }
        let key = record.get(key_column).unwrap_or_default();
        let area_id = record.get(id_column).unwrap_or_default().trim();
        let added = add_key(&mut table, &area_ids, key, area_id);
        if let Err((kind, value)) = added {
            errors.push(IdpAreaMappingError { line, kind, value });
        }
        // A repeated key adds no row.
        row_lines.resize(table.rows().len(), line);
    }

    for row in table.finish() {
        errors.push(IdpAreaMappingError {
            line: row_lines[row],
            kind: IdpAreaMappingErrorKind::OVERLAPPING_RANGE,
            value: table.rows()[row].key.clone(),
        });
    }
    errors.sort_by_key(|error| error.line);
    if errors.is_empty() && table.is_empty() {
        errors.push(IdpAreaMappingError {
            line: None,
            kind: IdpAreaMappingErrorKind::EMPTY_FILE,
            value: String::new(),
        });
    }
    (table, errors)
}

fn add_key(
    table: &mut LookupTable,
    area_ids: &HashSet<&str>,
    key: &str,
    area_id: &str,
) -> Result<(), (IdpAreaMappingErrorKind, String)> {
    let area = area_id.to_ascii_lowercase();
    if !area.is_empty() && !area_ids.contains(area.as_str()) {
        return Err((IdpAreaMappingErrorKind::UNKNOWN_AREA, area_id.to_string()));
    }
    // The table's own format separates keys with commas and rows with lines.
    let not_allowed = |c: char| c == ',' || (c.is_control() && c != '\t');
    if key.contains(not_allowed) {
        return Err((IdpAreaMappingErrorKind::INVALID_KEY, key.to_string()));
    }
    table.add(key, &area).map_err(|error| match error {
        LookupTableError::ConflictingKey(key) => (IdpAreaMappingErrorKind::CONFLICTING_KEY, key),
        LookupTableError::InvalidKey(key) => (IdpAreaMappingErrorKind::INVALID_KEY, key),
        _ => (IdpAreaMappingErrorKind::MALFORMED_ROW, key.to_string()),
    })
}

fn find_area_mapper<'a>(
    realm: &'a RealmLookupMappers,
    idp_alias: &str,
    mapper_id: &str,
) -> Result<&'a IdentityProviderMapperRepresentation> {
    realm
        .mappers
        .iter()
        .find(|mapper| {
            mapper.identity_provider_alias.as_deref() == Some(idp_alias)
                && mapper.id.as_deref() == Some(mapper_id)
                && sets_the_area(mapper)
        })
        .ok_or_else(|| IdpAreaMappingRefusal::MissingMapper.into())
}

#[instrument(skip(hasura_transaction), err)]
pub async fn get_idp_area_mappings(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<Vec<IdpAreaMapping>> {
    let realm = get_lookup_mappers(tenant_id, election_event_id).await?;
    let mappers: Vec<_> = realm
        .mappers
        .iter()
        .filter(|mapper| sets_the_area(mapper))
        .collect();
    if mappers.is_empty() {
        return Ok(vec![]);
    }
    let areas = get_event_areas(hasura_transaction, tenant_id, election_event_id).await?;
    Ok(mappers
        .into_iter()
        .map(|mapper| describe(mapper, &realm, &areas))
        .collect())
}

/// Writes the table, or the areas it has no key for, to a CSV document and
/// returns its id.
#[instrument(skip(hasura_transaction), err)]
pub async fn export_idp_area_mapping(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    idp_alias: &str,
    mapper_id: &str,
    content: IdpAreaMappingExportContent,
) -> Result<String> {
    let realm = get_lookup_mappers(tenant_id, election_event_id).await?;
    let mapper = find_area_mapper(&realm, idp_alias, mapper_id)?;
    let table = mapper_table(mapper, &realm.attributes)
        .map_err(IdpAreaMappingRefusal::InvalidTable)?
        .unwrap_or_default();
    let areas = get_event_areas(hasura_transaction, tenant_id, election_event_id).await?;
    let csv = match content {
        IdpAreaMappingExportContent::MAPPING => mapping_csv(&table, &areas)?,
        IdpAreaMappingExportContent::UNMAPPED_AREAS => unmapped_areas_csv(&table, &areas)?,
    };
    let file_name = content.file_name();
    let (_file, path, size) = write_into_named_temp_file(&csv, file_name, ".csv")
        .with_context(|| "Error writing the CSV file")?;
    let document = upload_and_return_document(
        hasura_transaction,
        &path,
        size,
        CSV_MEDIA_TYPE,
        tenant_id,
        Some(election_event_id.to_string()),
        &format!("{file_name}.csv"),
        None,
        false,
    )
    .await?;
    Ok(document.id)
}

/// Checks a CSV document and, in `APPLY` mode, replaces the table with it.
/// Refused when Keycloak couldn't read the new table.
#[instrument(skip(hasura_transaction), err)]
#[allow(clippy::too_many_arguments)]
pub async fn import_idp_area_mapping(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    idp_alias: &str,
    mapper_id: &str,
    document_id: &str,
    sha256: Option<String>,
    mode: IdpAreaMappingImportMode,
) -> Result<IdpAreaMappingImport> {
    let document = get_document(hasura_transaction, tenant_id, None, document_id)
        .await?
        .filter(|document| {
            document
                .election_event_id
                .as_deref()
                .is_none_or(|event| event == election_event_id)
        })
        .ok_or_else(|| anyhow!("Document {document_id} not found"))?;
    let file = get_document_as_temp_file(tenant_id, &document).await?;
    if let Some(hash) = sha256.filter(|hash| !hash.is_empty()) {
        integrity_check(&file, hash).with_context(|| "The file doesn't match its hash")?;
    }

    let realm = get_lookup_mappers(tenant_id, election_event_id).await?;
    let mapper = find_area_mapper(&realm, idp_alias, mapper_id)?;
    if !realm.realm_tables_supported {
        return Err(IdpAreaMappingRefusal::KeycloakTooOld.into());
    }
    let areas = get_event_areas(hasura_transaction, tenant_id, election_event_id).await?;
    let case = mapper
        .config
        .as_ref()
        .map(LookupKeyCase::of)
        .transpose()?
        .unwrap_or_default();
    let (table, mut errors) = read_csv(&std::fs::read(file.path())?, &areas, case);

    let apply = mode == IdpAreaMappingImportMode::APPLY && errors.is_empty();
    if apply {
        save_lookup_table(
            tenant_id,
            election_event_id,
            mapper,
            &realm.mappers,
            &table.to_text(),
        )
        .await?;
        info!(
            "Replaced the area mapping of {idp_alias}/{mapper_id} with {} keys",
            table.rows().len()
        );
    }
    let coverage = area_coverage(&table, &areas);
    let changes = mapper_table(mapper, &realm.attributes)
        .ok()
        .map(|current| changes(&current.unwrap_or_default(), &table));
    let error_count = errors.len();
    errors.truncate(MAX_REPORTED_ERRORS);
    Ok(IdpAreaMappingImport {
        applied: apply,
        changes,
        key_count: table.rows().len(),
        mapped_area_count: coverage.mapped_count,
        unmapped_area_count: coverage.unmapped.len(),
        error_count,
        errors,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use IdpAreaMappingErrorKind::*;

    const NORTH: &str = "2e4c79f5-be4f-4ab3-8c9b-acc000000001";
    const SOUTH: &str = "2e4c79f5-be4f-4ab3-8c9b-acc000000002";
    const FOREIGN: &str = "dda7b96c-9a29-494a-8b86-02b000000003";

    fn area(id: &str, name: &str) -> Area {
        Area {
            id: id.to_string(),
            tenant_id: String::new(),
            election_event_id: String::new(),
            created_at: None,
            last_updated_at: None,
            labels: None,
            annotations: None,
            name: Some(name.to_string()),
            description: None,
            r#type: None,
            parent_id: None,
            presentation: None,
        }
    }

    fn areas() -> Vec<Area> {
        vec![area(NORTH, "North, upper"), area(SOUTH, "South\nlower")]
    }

    fn strings(entries: &[(&str, &str)]) -> HashMap<String, String> {
        entries
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    fn mapper(name: &str, config: &[(&str, &str)]) -> IdentityProviderMapperRepresentation {
        let mut settings = strings(&[
            ("sources", "region##precinct"),
            ("target.attribute", "area-id"),
        ]);
        settings.extend(strings(config));
        IdentityProviderMapperRepresentation {
            id: Some(format!("{name}-id")),
            name: Some(name.to_string()),
            identity_provider_alias: Some("saml".to_string()),
            config: Some(settings),
            ..Default::default()
        }
    }

    fn realm(tables: &[(&str, &str)]) -> RealmLookupMappers {
        RealmLookupMappers {
            attributes: strings(tables),
            realm_tables_supported: true,
            ..Default::default()
        }
    }

    fn read(
        csv: &str,
    ) -> (
        LookupTable,
        Vec<(Option<u64>, IdpAreaMappingErrorKind, String)>,
    ) {
        let (table, errors) = read_csv(csv.as_bytes(), &areas(), LookupKeyCase::NONE);
        (
            table,
            errors
                .into_iter()
                .map(|error| (error.line, error.kind, error.value))
                .collect(),
        )
    }

    #[test]
    fn reads_areas_by_id() {
        let (table, errors) = read(&format!(
            "\u{feff}key,area_id,area_name\n\
             09:0001..0420,{},\n\
             09:0500,{SOUTH},\n\
             10:0001\u{a0}, {NORTH} ,Another name\n",
            NORTH.to_uppercase()
        ));
        assert_eq!(errors, []);
        assert_eq!(
            table.to_text(),
            format!("{NORTH} = 09:0001..0420, 10:0001\u{a0}\n{SOUTH} = 09:0500\n")
        );
    }

    #[test]
    fn an_exported_table_can_be_imported_back() {
        let text = format!("{NORTH} = 09:0001..0420, 7\n{SOUTH} = 8");
        let table = LookupTable::parse(&text, LookupKeyCase::NONE).unwrap();
        let csv = String::from_utf8(mapping_csv(&table, &areas()).unwrap()).unwrap();
        assert_eq!(
            csv,
            format!(
                "key,area_id,area_name\n\
                 09:0001..0420,{NORTH},\"North, upper\"\n\
                 7,{NORTH},\"North, upper\"\n\
                 8,{SOUTH},South lower\n"
            )
        );
        let (imported, errors) = read(&csv);
        assert_eq!(errors, []);
        assert_eq!(imported.rows(), table.rows());
    }

    #[test]
    fn keys_joined_with_a_tab_can_be_imported_back() {
        let table =
            LookupTable::parse(&format!("{NORTH} = 09\t0150"), LookupKeyCase::NONE).unwrap();
        let csv = String::from_utf8(mapping_csv(&table, &areas()).unwrap()).unwrap();
        let (imported, errors) = read(&csv);
        assert_eq!(errors, []);
        assert_eq!(imported.rows(), table.rows());
        assert_eq!(
            read(&format!("key,area_id\n1\u{0}2,{NORTH}\n")).1[0].1,
            INVALID_KEY
        );
    }

    #[test]
    fn an_unclosed_quote_does_not_hide_the_rows_after_it() {
        let in_row = format!("key,area_id,area_name\n1,{NORTH},\"North\n2,{SOUTH},South\n");
        let in_header = format!("key,area_id,\"area_name\n1,{NORTH},\"North\"\n2,{SOUTH},South\n");
        assert_eq!(read(&in_row).1, [(Some(2), MALFORMED_ROW, String::new())]);
        assert_eq!(
            read(&in_header).1,
            [(Some(1), MALFORMED_ROW, String::new())]
        );
        for csv in [in_row, in_header] {
            let errors = read(&csv.replace('\n', "\r")).1;
            assert_eq!(errors.len(), 1);
            assert_eq!(errors[0].1, MALFORMED_ROW);
        }
    }

    #[test]
    fn refuses_to_export_a_single_key_that_would_become_a_range() {
        let table = LookupTable::parse(&format!("1..9,{NORTH}"), LookupKeyCase::NONE).unwrap();
        let error = mapping_csv(&table, &areas()).unwrap_err();
        assert_eq!(
            error.downcast_ref(),
            Some(&IdpAreaMappingRefusal::RangeLikeKey("1..9".to_string()))
        );
        assert!(error.to_string().contains("'1..9'"));
    }

    #[test]
    fn lists_the_areas_without_a_key_by_name() {
        let mut areas = areas();
        areas.push(area(FOREIGN, "East"));
        let table = LookupTable::parse(
            &format!("{} = 1", NORTH.to_uppercase()),
            LookupKeyCase::NONE,
        )
        .unwrap();
        assert_eq!(
            String::from_utf8(unmapped_areas_csv(&table, &areas).unwrap()).unwrap(),
            format!("key,area_id,area_name\n,{FOREIGN},East\n,{SOUTH},South lower\n")
        );

        let many: Vec<_> = (0..MAX_LISTED_AREAS + 10)
            .map(|number| area(&format!("area-{number:03}"), ""))
            .collect();
        let mapping = describe(&mapper("area", &[]), &realm(&[]), &many);
        assert_eq!(mapping.unmapped_area_count, MAX_LISTED_AREAS + 10);
        assert_eq!(mapping.unmapped_areas.len(), MAX_LISTED_AREAS);
        assert_eq!(mapping.unmapped_areas[0], "area-000");
    }

    #[test]
    fn counts_the_keys_a_file_changes() {
        let table = |text: &str| LookupTable::parse(text, LookupKeyCase::NONE).unwrap();
        let current = table(&format!("{NORTH} = 0150, 0151, 1..5\n{SOUTH} = 0160"));
        assert_eq!(
            changes(&current, &current),
            IdpAreaMappingChanges::default()
        );
        assert_eq!(
            changes(
                &current,
                &table(&format!("{} = 150, 0151, 0160, 1..5", NORTH.to_uppercase()))
            ),
            IdpAreaMappingChanges {
                added_key_count: 1,
                removed_key_count: 1,
                moved_key_count: 1,
            }
        );
    }

    #[test]
    fn reports_every_wrong_row_with_its_line() {
        let csv = format!(
            "key,area_id,area_name\n\
             1,{FOREIGN},\n\
             2,,South\n\
             4,,\n\
             ,{SOUTH},\n\
             6,{SOUTH},\n\
             6,{NORTH},\n\
             \"7,8\",{SOUTH},\n\
             10..20,{SOUTH},\n\
             15..30,{NORTH},\n\
             a..b,{SOUTH},\n"
        );
        let expected: Vec<(Option<u64>, IdpAreaMappingErrorKind, String)> = [
            (2, UNKNOWN_AREA, FOREIGN),
            (3, MALFORMED_ROW, "2"),
            (4, MALFORMED_ROW, "4"),
            (5, MALFORMED_ROW, ""),
            (7, CONFLICTING_KEY, "6"),
            (8, INVALID_KEY, "7,8"),
            (10, OVERLAPPING_RANGE, "15..30"),
            (11, INVALID_KEY, "a..b"),
        ]
        .into_iter()
        .map(|(line, kind, value)| (Some(line), kind, value.to_string()))
        .collect();
        assert_eq!(read(&csv).1, expected);
        assert_eq!(read(&csv.replace('\n', "\r\n")).1, expected);
    }

    #[test]
    fn counts_blank_lines_and_rows_that_are_not_text() {
        for line_break in ["\n", "\r\n"] {
            let csv = format!("key,area_id\n1,{NORTH}\n\n\n5,{FOREIGN}\n?,{NORTH}\n7,\n")
                .replace('\n', line_break)
                .into_bytes()
                .into_iter()
                .map(|byte| if byte == b'?' { 0xff } else { byte })
                .collect::<Vec<_>>();
            let (_, errors) = read_csv(&csv, &areas(), LookupKeyCase::NONE);
            let lines: Vec<_> = errors.iter().map(|error| error.line).collect();
            assert_eq!(lines, [Some(5), Some(6), Some(7)], "{line_break:?}");
        }
    }

    #[test]
    fn refuses_files_without_the_columns_or_without_rows() {
        for csv in [
            "",
            "key;area_id\n1;x\n",
            "area_id\nx\n",
            "key,area_name\n1,South\n",
        ] {
            assert_eq!(read(csv).1[0].1, MISSING_COLUMNS, "{csv:?}");
        }
        assert_eq!(read("key,area_id\n").1[0].1, EMPTY_FILE);
    }

    #[test]
    fn describes_where_a_table_is_and_what_it_covers() {
        let realm = realm(&[(
            "idp-lookup-table.areas",
            &format!("{NORTH} = 1..5, 7\n{FOREIGN} = 8"),
        )]);
        let mapping = describe(
            &mapper("area", &[("lookup.table.name", "areas")]),
            &realm,
            &areas(),
        );
        assert_eq!(
            mapping,
            IdpAreaMapping {
                idp_alias: "saml".to_string(),
                mapper_id: "area-id".to_string(),
                mapper_name: "area".to_string(),
                sources: vec!["region".to_string(), "precinct".to_string()],
                separator: ":".to_string(),
                storage: IdpAreaMappingStorage::REALM,
                realm_tables_supported: true,
                key_count: 3,
                mapped_area_count: 1,
                unmapped_area_count: 1,
                unmapped_areas: vec!["South lower".to_string()],
                unknown_area_count: 1,
                error: None,
            }
        );

        let inline = describe(
            &mapper("area", &[("lookup.table", &format!("{SOUTH} = 1"))]),
            &realm,
            &areas(),
        );
        assert_eq!(inline.storage, IdpAreaMappingStorage::MAPPER);
        assert_eq!((inline.key_count, inline.error), (1, None));

        let missing = describe(
            &mapper("area", &[("lookup.table.name", "other")]),
            &realm,
            &areas(),
        );
        assert!(missing.error.is_some());
    }

    #[test]
    fn only_mappers_that_set_the_area_are_managed() {
        assert!(sets_the_area(&mapper("area", &[])));
        assert!(sets_the_area(&mapper(
            "area",
            &[("target", "USER_ATTRIBUTE")]
        )));
        assert!(!sets_the_area(&mapper("voter", &[("target", "USERNAME")])));
        assert!(!sets_the_area(&mapper(
            "tenant",
            &[("target.attribute", "tenant-id")]
        )));
    }
}
