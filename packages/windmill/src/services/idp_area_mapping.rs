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
use std::io::Read;
use tracing::{info, instrument};

const KEY_COLUMN: &str = "key";
const AREA_ID_COLUMN: &str = "area_id";
const AREA_NAME_COLUMN: &str = "area_name";
const CSV_MEDIA_TYPE: &str = "text/csv";
const EXPORT_FILE_NAME: &str = "idp-area-mapping";

const USERNAME_TARGET: &str = "USERNAME";

/// Keycloak refuses admin requests over 10 MiB, and the realm that carries the
/// table has other settings too.
const MAX_TABLE_BYTES: usize = 8 * 1024 * 1024;
/// Errors reported for one file; the rest are only counted.
const MAX_REPORTED_ERRORS: usize = 50;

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
    pub key_count: usize,
    pub mapped_area_count: usize,
    pub unmapped_area_count: usize,
    /// Areas in the table that the election event doesn't have.
    pub unknown_area_count: usize,
    /// Why Keycloak refuses the table, which fails every login that uses it.
    pub error: Option<String>,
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
    AMBIGUOUS_AREA_NAME,
    AREA_NAME_MISMATCH,
    EMPTY_FILE,
    FILE_TOO_LARGE,
    /// Another mapper uses the same table and couldn't read the new one.
    SHARED_TABLE,
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct IdpAreaMappingError {
    pub line: Option<u64>,
    pub kind: IdpAreaMappingErrorKind,
    pub value: String,
}

#[derive(Serialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct IdpAreaMappingImport {
    pub applied: bool,
    pub key_count: usize,
    pub mapped_area_count: usize,
    pub unmapped_area_count: usize,
    pub error_count: usize,
    pub errors: Vec<IdpAreaMappingError>,
}

/// Area of a key; empty when the table has no row for it.
#[derive(Serialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct IdpAreaMappingMatch {
    pub area_id: Option<String>,
    pub area_name: Option<String>,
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

/// Mapped, unmapped and unknown areas of a table.
fn count_areas(table: &LookupTable, areas: &[Area]) -> (usize, usize, usize) {
    let event: HashSet<&str> = areas.iter().map(|area| area.id.as_str()).collect();
    let used: HashSet<String> = table
        .rows()
        .iter()
        .map(|row| row.value.to_ascii_lowercase())
        .collect();
    let mapped = used
        .iter()
        .filter(|area| event.contains(area.as_str()))
        .count();
    (mapped, event.len() - mapped, used.len() - mapped)
}

fn describe(
    mapper: &IdentityProviderMapperRepresentation,
    realm_tables: &HashMap<String, String>,
    areas: &[Area],
) -> IdpAreaMapping {
    let (table, error) = match mapper_table(mapper, realm_tables) {
        Ok(table) => (table.unwrap_or_default(), None),
        Err(error) => (LookupTable::default(), Some(error.to_string())),
    };
    let (mapped_area_count, unmapped_area_count, unknown_area_count) = count_areas(&table, areas);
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
        key_count: table.rows().len(),
        mapped_area_count,
        unmapped_area_count,
        unknown_area_count,
        error,
    }
}

fn to_csv(table: &LookupTable, areas: &[Area]) -> Result<Vec<u8>> {
    let names: HashMap<&str, &str> = areas
        .iter()
        .map(|area| (area.id.as_str(), area.name.as_deref().unwrap_or_default()))
        .collect();
    let mut writer = csv::Writer::from_writer(vec![]);
    writer.write_record([KEY_COLUMN, AREA_ID_COLUMN, AREA_NAME_COLUMN])?;
    for row in table.rows() {
        let area_id = row.value.to_ascii_lowercase();
        let name = names.get(area_id.as_str()).copied().unwrap_or_default();
        writer.write_record([row.key.as_str(), row.value.as_str(), name])?;
    }
    writer
        .into_inner()
        .map_err(|error| anyhow!("Error writing the CSV file: {error}"))
}

/// Finds the event's area that a row names by id, name or both.
struct AreaFinder<'a> {
    by_id: HashMap<&'a str, &'a str>,
    by_name: HashMap<&'a str, Vec<&'a str>>,
}

impl<'a> AreaFinder<'a> {
    fn new(areas: &'a [Area]) -> Self {
        let mut by_id = HashMap::new();
        let mut by_name: HashMap<&str, Vec<&str>> = HashMap::new();
        for area in areas {
            let name = area.name.as_deref().unwrap_or_default().trim();
            by_id.insert(area.id.as_str(), name);
            by_name.entry(name).or_default().push(&area.id);
        }
        Self { by_id, by_name }
    }

    fn find(&self, id: &str, name: &str) -> Result<&'a str, (IdpAreaMappingErrorKind, String)> {
        let unknown = |value: &str| (IdpAreaMappingErrorKind::UNKNOWN_AREA, value.to_string());
        if !id.is_empty() {
            let (id, area_name) = self
                .by_id
                .get_key_value(id.to_ascii_lowercase().as_str())
                .ok_or_else(|| unknown(id))?;
            // An edited name next to the old id would otherwise be ignored.
            return if name.is_empty() || name == *area_name {
                Ok(id)
            } else {
                Err((
                    IdpAreaMappingErrorKind::AREA_NAME_MISMATCH,
                    name.to_string(),
                ))
            };
        }
        if name.is_empty() {
            return Err((IdpAreaMappingErrorKind::MALFORMED_ROW, String::new()));
        }
        match self.by_name.get(name).map(Vec::as_slice) {
            Some([id]) => Ok(id),
            Some(_) => Err((
                IdpAreaMappingErrorKind::AMBIGUOUS_AREA_NAME,
                name.to_string(),
            )),
            None => Err(unknown(name)),
        }
    }
}

/// Reads a CSV file with a `key` column and an `area_id` or `area_name` one.
fn read_csv(
    file: impl Read,
    areas: &[Area],
    case: LookupKeyCase,
) -> (LookupTable, Vec<IdpAreaMappingError>) {
    let mut table = LookupTable::new(case);
    let mut errors = vec![];
    let mut reader = csv::ReaderBuilder::new()
        .trim(csv::Trim::All)
        .flexible(true)
        .from_reader(file);
    let headers = reader.headers().cloned().unwrap_or_default();
    let column = |name: &str| {
        headers
            .iter()
            // Spreadsheets start the file with a byte order mark.
            .position(|header| header.trim_start_matches('\u{feff}').trim() == name)
    };
    let (key_column, id_column, name_column) = (
        column(KEY_COLUMN),
        column(AREA_ID_COLUMN),
        column(AREA_NAME_COLUMN),
    );
    if key_column.is_none() || (id_column.is_none() && name_column.is_none()) {
        errors.push(IdpAreaMappingError {
            line: Some(1),
            kind: IdpAreaMappingErrorKind::MISSING_COLUMNS,
            value: String::new(),
        });
        return (table, errors);
    }

    let finder = AreaFinder::new(areas);
    let mut row_lines = vec![];
    for record in reader.records() {
        let record = match record {
            Ok(record) => record,
            Err(error) => {
                errors.push(IdpAreaMappingError {
                    line: error.position().map(csv::Position::line),
                    kind: IdpAreaMappingErrorKind::MALFORMED_ROW,
                    value: String::new(),
                });
                continue;
            }
        };
        let line = record.position().map(csv::Position::line);
        let field = |column: Option<usize>| {
            column
                .and_then(|column| record.get(column))
                .unwrap_or_default()
        };
        let key = field(key_column);
        let added = finder
            .find(field(id_column), field(name_column))
            .and_then(|area| add_key(&mut table, key, area));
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
    if errors.is_empty() {
        let (kind, is_error) = if table.is_empty() {
            (IdpAreaMappingErrorKind::EMPTY_FILE, true)
        } else {
            (
                IdpAreaMappingErrorKind::FILE_TOO_LARGE,
                table.to_text().len() > MAX_TABLE_BYTES,
            )
        };
        if is_error {
            errors.push(IdpAreaMappingError {
                line: None,
                kind,
                value: String::new(),
            });
        }
    }
    (table, errors)
}

fn add_key(
    table: &mut LookupTable,
    key: &str,
    area: &str,
) -> Result<(), (IdpAreaMappingErrorKind, String)> {
    // The table's own format separates keys with commas and rows with lines.
    if key.contains(',') || key.chars().any(char::is_control) {
        return Err((IdpAreaMappingErrorKind::INVALID_KEY, key.to_string()));
    }
    table.add(key, area).map_err(|error| match error {
        LookupTableError::ConflictingKey(key) => (IdpAreaMappingErrorKind::CONFLICTING_KEY, key),
        LookupTableError::InvalidKey(key) => (IdpAreaMappingErrorKind::INVALID_KEY, key),
        _ => (IdpAreaMappingErrorKind::MALFORMED_ROW, key.to_string()),
    })
}

/// Mappers that name the same table as `mapper` but couldn't read `text`,
/// because each one applies its own case to the keys.
fn shared_table_errors(
    text: &str,
    mapper: &IdentityProviderMapperRepresentation,
    mappers: &[IdentityProviderMapperRepresentation],
) -> Vec<IdpAreaMappingError> {
    let table_of = |mapper: &IdentityProviderMapperRepresentation| {
        mapper.config.as_ref().and_then(lookup_table_attribute)
    };
    let Some(attribute) = table_of(mapper) else {
        return vec![];
    };
    mappers
        .iter()
        .filter(|other| table_of(other).as_ref() == Some(&attribute))
        .filter(|other| {
            other
                .config
                .as_ref()
                .map(LookupKeyCase::of)
                .unwrap_or(Ok(LookupKeyCase::default()))
                .and_then(|case| LookupTable::parse(text, case))
                .is_err()
        })
        .map(|other| IdpAreaMappingError {
            line: None,
            kind: IdpAreaMappingErrorKind::SHARED_TABLE,
            value: other.name.clone().unwrap_or_default(),
        })
        .collect()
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
        .ok_or_else(|| anyhow!("No area mapper {mapper_id} in identity provider {idp_alias}"))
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
        .map(|mapper| describe(mapper, &realm.attributes, &areas))
        .collect())
}

#[instrument(skip(hasura_transaction), err)]
pub async fn match_idp_area_key(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    idp_alias: &str,
    mapper_id: &str,
    key: &str,
) -> Result<IdpAreaMappingMatch> {
    let realm = get_lookup_mappers(tenant_id, election_event_id).await?;
    let mapper = find_area_mapper(&realm, idp_alias, mapper_id)?;
    let table = mapper_table(mapper, &realm.attributes)?.unwrap_or_default();
    let Some(area_id) = table.lookup(key).map(str::to_string) else {
        return Ok(IdpAreaMappingMatch::default());
    };
    let areas = get_event_areas(hasura_transaction, tenant_id, election_event_id).await?;
    let area_name = areas
        .into_iter()
        .find(|area| area.id.eq_ignore_ascii_case(&area_id))
        .and_then(|area| area.name);
    Ok(IdpAreaMappingMatch {
        area_id: Some(area_id),
        area_name,
    })
}

/// Writes the table to a CSV document and returns its id.
#[instrument(skip(hasura_transaction), err)]
pub async fn export_idp_area_mapping(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    idp_alias: &str,
    mapper_id: &str,
) -> Result<String> {
    let realm = get_lookup_mappers(tenant_id, election_event_id).await?;
    let mapper = find_area_mapper(&realm, idp_alias, mapper_id)?;
    let table = mapper_table(mapper, &realm.attributes)?.unwrap_or_default();
    let areas = get_event_areas(hasura_transaction, tenant_id, election_event_id).await?;
    let (_file, path, size) =
        write_into_named_temp_file(&to_csv(&table, &areas)?, EXPORT_FILE_NAME, ".csv")
            .with_context(|| "Error writing the CSV file")?;
    let document = upload_and_return_document(
        hasura_transaction,
        &path,
        size,
        CSV_MEDIA_TYPE,
        tenant_id,
        Some(election_event_id.to_string()),
        &format!("{EXPORT_FILE_NAME}.csv"),
        None,
        false,
    )
    .await?;
    Ok(document.id)
}

/// Checks a CSV document and, in `APPLY` mode, replaces the table with it.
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
        .ok_or_else(|| anyhow!("Document {document_id} not found"))?;
    let file = get_document_as_temp_file(tenant_id, &document).await?;
    if let Some(hash) = sha256.filter(|hash| !hash.is_empty()) {
        integrity_check(&file, hash).with_context(|| "The file doesn't match its hash")?;
    }

    let realm = get_lookup_mappers(tenant_id, election_event_id).await?;
    let mapper = find_area_mapper(&realm, idp_alias, mapper_id)?;
    let areas = get_event_areas(hasura_transaction, tenant_id, election_event_id).await?;
    let case = mapper
        .config
        .as_ref()
        .map(LookupKeyCase::of)
        .transpose()?
        .unwrap_or_default();
    let (table, mut errors) = read_csv(file.reopen()?, &areas, case);
    let text = table.to_text();
    if errors.is_empty() {
        errors = shared_table_errors(&text, mapper, &realm.mappers);
    }

    let apply = mode == IdpAreaMappingImportMode::APPLY && errors.is_empty();
    if apply {
        save_lookup_table(tenant_id, election_event_id, mapper, &text).await?;
        info!(
            "Replaced the area mapping of {idp_alias}/{mapper_id} with {} keys",
            table.rows().len()
        );
    }
    let (mapped_area_count, unmapped_area_count, _) = count_areas(&table, &areas);
    let error_count = errors.len();
    errors.truncate(MAX_REPORTED_ERRORS);
    Ok(IdpAreaMappingImport {
        applied: apply,
        key_count: table.rows().len(),
        mapped_area_count,
        unmapped_area_count,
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
    const TWIN_A: &str = "2e4c79f5-be4f-4ab3-8c9b-acc000000003";
    const TWIN_B: &str = "2e4c79f5-be4f-4ab3-8c9b-acc000000004";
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
        vec![
            area(NORTH, "North, upper"),
            area(SOUTH, "South"),
            area(TWIN_A, "Twin"),
            area(TWIN_B, "Twin"),
        ]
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
    fn reads_areas_by_id_or_name() {
        let (table, errors) = read(&format!(
            "\u{feff}key,area_id,area_name\n\
             09:0001..0420,{},\n\
             09:0500,,South\n\
             10:0001,{NORTH},\"North, upper\"\n",
            NORTH.to_uppercase()
        ));
        assert_eq!(errors, []);
        assert_eq!(table.lookup("09:0007"), Some(NORTH));
        assert_eq!(table.lookup("09:0500"), Some(SOUTH));
        assert_eq!(table.lookup("10:0001"), Some(NORTH));
        assert_eq!(
            table.to_text(),
            format!("{NORTH} = 09:0001..0420, 10:0001\n{SOUTH} = 09:0500\n")
        );
    }

    #[test]
    fn an_exported_table_can_be_imported_back() {
        let text = format!("{NORTH} = 09:0001..0420, 7\n{SOUTH} = 8");
        let table = LookupTable::parse(&text, LookupKeyCase::NONE).unwrap();
        let csv = String::from_utf8(to_csv(&table, &areas()).unwrap()).unwrap();
        assert_eq!(
            csv,
            format!(
                "key,area_id,area_name\n\
                 09:0001..0420,{NORTH},\"North, upper\"\n\
                 7,{NORTH},\"North, upper\"\n\
                 8,{SOUTH},South\n"
            )
        );
        let (imported, errors) = read(&csv);
        assert_eq!(errors, []);
        assert_eq!(imported.rows(), table.rows());
    }

    #[test]
    fn reports_every_wrong_row_with_its_line() {
        let (_, errors) = read(&format!(
            "key,area_id,area_name\n\
             1,{FOREIGN},\n\
             2,,Nowhere\n\
             3,,Twin\n\
             4,{NORTH},South\n\
             5,,\n\
             ,,South\n\
             6,,South\n\
             6,{NORTH},\n\
             \"7,8\",,South\n\
             10..20,,South\n\
             15..30,{NORTH},\n\
             a..b,,South\n"
        ));
        let expected: Vec<(Option<u64>, IdpAreaMappingErrorKind, String)> = [
            (2, UNKNOWN_AREA, FOREIGN),
            (3, UNKNOWN_AREA, "Nowhere"),
            (4, AMBIGUOUS_AREA_NAME, "Twin"),
            (5, AREA_NAME_MISMATCH, "South"),
            (6, MALFORMED_ROW, ""),
            (7, MALFORMED_ROW, ""),
            (9, CONFLICTING_KEY, "6"),
            (10, INVALID_KEY, "7,8"),
            (12, OVERLAPPING_RANGE, "15..30"),
            (13, INVALID_KEY, "a..b"),
        ]
        .into_iter()
        .map(|(line, kind, value)| (Some(line), kind, value.to_string()))
        .collect();
        assert_eq!(errors, expected);
    }

    #[test]
    fn refuses_files_without_the_columns_or_without_rows() {
        for csv in ["", "key;area_id\n1;x\n", "area_id\nx\n", "key\n1\n"] {
            assert_eq!(read(csv).1[0].1, MISSING_COLUMNS, "{csv:?}");
        }
        assert_eq!(read("key,area_name\n").1[0].1, EMPTY_FILE);
    }

    #[test]
    fn refuses_tables_keycloak_could_not_store() {
        let key = "k".repeat(1024);
        let csv: String = (0..9000)
            .map(|row| format!("{key}-{row}x,South\n"))
            .collect();
        assert_eq!(
            read(&format!("key,area_name\n{csv}")).1[0].1,
            FILE_TOO_LARGE
        );
    }

    #[test]
    fn describes_where_a_table_is_and_what_it_covers() {
        let realm_tables = strings(&[(
            "idp-lookup-table.areas",
            &format!("{NORTH} = 1..5, 7\n{FOREIGN} = 8"),
        )]);
        let mapping = describe(
            &mapper("area", &[("lookup.table.name", "areas")]),
            &realm_tables,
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
                key_count: 3,
                mapped_area_count: 1,
                unmapped_area_count: 3,
                unknown_area_count: 1,
                error: None,
            }
        );

        let inline = describe(
            &mapper("area", &[("lookup.table", &format!("{SOUTH} = 1"))]),
            &realm_tables,
            &areas(),
        );
        assert_eq!(inline.storage, IdpAreaMappingStorage::MAPPER);
        assert_eq!((inline.key_count, inline.error), (1, None));

        let missing = describe(
            &mapper("area", &[("lookup.table.name", "other")]),
            &realm_tables,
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

    #[test]
    fn a_shared_table_must_suit_every_mapper_that_names_it() {
        let shared = [("lookup.table.name", "areas")];
        let lower = [("lookup.table.name", "areas"), ("case", "LOWER")];
        let other = [("lookup.table.name", "other"), ("case", "LOWER")];
        let mappers = [
            mapper("exact", &shared),
            mapper("lower", &lower),
            mapper("other", &other),
        ];
        let text = format!("{NORTH} = a\n{SOUTH} = A");
        let errors = shared_table_errors(&text, &mappers[0], &mappers);
        assert_eq!(errors.len(), 1);
        assert_eq!(
            (errors[0].kind, errors[0].value.as_str()),
            (SHARED_TABLE, "lower")
        );
        assert!(shared_table_errors(&format!("{NORTH} = a"), &mappers[0], &mappers).is_empty());
    }
}
