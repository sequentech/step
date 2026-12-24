// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Lookup tables of the "Attribute Transform and Lookup" identity provider
//! mapper (`packages/keycloak-extensions/idp-attribute-mapper`).
//!
//! The parser must agree with `LookupTable.java`; both are tested with
//! `lookup-table-cases.json`. It only differs in refusing ranges written with
//! digits other than 0-9.

use super::validate_keycloak_path_segment;
use crate::services::keycloak::{get_event_realm, KeycloakAdminClient};
use anyhow::{anyhow, Result};
use keycloak::types::{
    IdentityProviderMapperRepresentation,
    IdentityProviderMapperTypeRepresentation,
};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;
use strum_macros::{Display, EnumString};
use tracing::instrument;
use uuid::Uuid;

/// Mapper type of the lookup mapper.
pub const LOOKUP_MAPPER: &str = "sequent-attribute-lookup-idp-mapper";

/// Realm attributes with this prefix hold named lookup tables. Must match
/// `MapperSettings.LOOKUP_TABLE_ATTRIBUTE_PREFIX` in the Keycloak extension.
pub const LOOKUP_TABLE_ATTRIBUTE_PREFIX: &str = "idp-lookup-table.";

pub const LOOKUP_SOURCES: &str = "sources";
pub const LOOKUP_SEPARATOR: &str = "separator";
pub const LOOKUP_CASE: &str = "case";
pub const LOOKUP_TABLE: &str = "lookup.table";
pub const LOOKUP_TABLE_NAME: &str = "lookup.table.name";
pub const LOOKUP_TARGET: &str = "target";
pub const LOOKUP_TARGET_ATTRIBUTE: &str = "target.attribute";

/// Separator of the values of a multivalued mapper setting.
pub const MULTIVALUED_DELIMITER: &str = "##";
/// Joins the sources when the mapper sets no separator.
pub const DEFAULT_LOOKUP_SEPARATOR: &str = ":";

/// More identity providers than an election event has.
const MAX_IDENTITY_PROVIDERS: i32 = 1000;
/// Longest number a range bound can have.
const MAX_RANGE_DIGITS: usize = 18;

/// A decimal digit of any script, as in Java's `Character.isDigit`.
static ENDS_IN_DIGIT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\p{Nd}$").expect("valid regex"));

/// Whether a realm attribute holds a lookup table. These are only written
/// after checking their contents, never as free text.
pub fn is_lookup_table_attribute(name: &str) -> bool {
    name.trim().starts_with(LOOKUP_TABLE_ATTRIBUTE_PREFIX)
}

/// Case the mapper gives to keys and looked up values.
#[allow(non_camel_case_types)]
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Display, EnumString)]
pub enum LookupKeyCase {
    #[default]
    NONE,
    LOWER,
    UPPER,
}

impl LookupKeyCase {
    /// The mapper's setting, which is `NONE` when it has none.
    pub fn of(
        config: &HashMap<String, String>,
    ) -> Result<Self, LookupTableError> {
        match config.get(LOOKUP_CASE).map(String::as_str) {
            None | Some("") => Ok(Self::default()),
            Some(case) => {
                case.parse().map_err(|_| LookupTableError::InvalidSettings)
            }
        }
    }

    fn apply(self, key: &str) -> String {
        match self {
            Self::NONE => key.to_string(),
            Self::LOWER => key.to_lowercase(),
            Self::UPPER => key.to_uppercase(),
        }
    }
}

/// Why Keycloak would refuse a table.
#[derive(Debug, Clone, PartialEq, Eq, Display)]
pub enum LookupTableError {
    #[strum(
        to_string = "a row is neither '<value> = <keys>' nor '<key>,<value>'"
    )]
    MalformedRow,
    #[strum(to_string = "key '{0}' isn't valid")]
    InvalidKey(String),
    #[strum(to_string = "key '{0}' maps to two values")]
    ConflictingKey(String),
    #[strum(to_string = "range '{0}' overlaps another range")]
    OverlappingRange(String),
    #[strum(to_string = "the named table is missing or empty")]
    MissingTable,
    #[strum(to_string = "the mapper settings aren't valid")]
    InvalidSettings,
}

impl std::error::Error for LookupTableError {}

/// One key, or range of keys, and the value it maps to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LookupRow {
    pub key: String,
    pub value: String,
}

#[derive(Debug)]
struct Range {
    from: u64,
    to: u64,
    /// Digits a key must have, or 0 for any number of digits.
    width: usize,
    row: usize,
}

/// A parsed lookup table.
#[derive(Debug, Default)]
pub struct LookupTable {
    case: LookupKeyCase,
    rows: Vec<LookupRow>,
    exact: HashMap<String, usize>,
    ranges: HashMap<String, Vec<Range>>,
}

impl LookupTable {
    pub fn new(case: LookupKeyCase) -> Self {
        Self {
            case,
            ..Default::default()
        }
    }

    pub fn parse(
        text: &str,
        case: LookupKeyCase,
    ) -> Result<Self, LookupTableError> {
        let mut table = Self::new(case);
        for line in text.split('\n').map(java_strip) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((value, keys)) = line.split_once('=') {
                for key in keys.split(',') {
                    table.add(key, value)?;
                }
            } else {
                match line.split(',').collect::<Vec<_>>()[..] {
                    // Unlike in a list, a key here is never a range.
                    [key, value] => table.add_exact(key, value)?,
                    _ => return Err(LookupTableError::MalformedRow),
                }
            }
        }
        match table.finish().first() {
            Some(row) => Err(LookupTableError::OverlappingRange(
                table.rows[*row].key.clone(),
            )),
            None => Ok(table),
        }
    }

    /// Adds a key or a `<from>..<to>` range. Call [`Self::finish`] after the
    /// last one.
    pub fn add(
        &mut self,
        key: &str,
        value: &str,
    ) -> Result<(), LookupTableError> {
        let Some((from, to)) = key.split_once("..") else {
            return self.add_exact(key, value);
        };
        let value = java_strip(value);
        if value.is_empty() {
            return Err(LookupTableError::MalformedRow);
        }
        let from = self.case.apply(java_strip(from));
        let to = self.case.apply(java_strip(to));
        let invalid =
            || LookupTableError::InvalidKey(java_strip(key).to_string());
        let (prefix, from_digits) = split_digits(&from);
        // Keycloak would count these as digits of the number.
        if !prefix.is_ascii() && ENDS_IN_DIGIT.is_match(prefix) {
            return Err(invalid());
        }
        let to_digits = match split_digits(&to) {
            ("", digits) => digits,
            (to_prefix, digits) if to_prefix == prefix => digits,
            _ => return Err(invalid()),
        };
        let low = parse_number(from_digits).ok_or_else(invalid)?;
        let high = parse_number(to_digits).ok_or_else(invalid)?;
        if low > high {
            return Err(invalid());
        }
        let width = if from_digits.len() == to_digits.len() {
            from_digits.len()
        } else {
            0
        };
        self.ranges
            .entry(prefix.to_string())
            .or_default()
            .push(Range {
                from: low,
                to: high,
                width,
                row: self.rows.len(),
            });
        self.rows.push(LookupRow {
            key: format!("{from}..{to}"),
            value: value.to_string(),
        });
        Ok(())
    }

    fn add_exact(
        &mut self,
        key: &str,
        value: &str,
    ) -> Result<(), LookupTableError> {
        let (key, value) = (java_strip(key), java_strip(value));
        if key.is_empty() || value.is_empty() {
            return Err(LookupTableError::MalformedRow);
        }
        let key = self.case.apply(key);
        if let Some(row) = self.exact.get(&key) {
            return if self.rows[*row].value == value {
                Ok(())
            } else {
                Err(LookupTableError::ConflictingKey(key))
            };
        }
        self.exact.insert(key.clone(), self.rows.len());
        self.rows.push(LookupRow {
            key,
            value: value.to_string(),
        });
        Ok(())
    }

    /// Positions of the rows whose range overlaps a lower one, which make the
    /// table invalid.
    pub fn finish(&mut self) -> Vec<usize> {
        let mut overlapping = vec![];
        for ranges in self.ranges.values_mut() {
            ranges.sort_by_key(|range| range.from);
            let mut highest_end: HashMap<usize, u64> = HashMap::new();
            for range in ranges.iter() {
                let covered = |width: usize| {
                    highest_end
                        .get(&width)
                        .is_some_and(|end| range.from <= *end)
                };
                let overlaps = if range.width == 0 {
                    highest_end.values().any(|end| range.from <= *end)
                } else {
                    covered(range.width) || covered(0)
                };
                if overlaps {
                    overlapping.push(range.row);
                }
                let end = highest_end.entry(range.width).or_default();
                *end = range.to.max(*end);
            }
        }
        overlapping.sort_unstable();
        overlapping
    }

    pub fn rows(&self) -> &[LookupRow] {
        &self.rows
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// A single key written like a range. Only a `<key>,<value>` row can hold
    /// it, so it would become a range in any other format.
    pub fn range_like_key(&self) -> Option<&str> {
        self.exact
            .keys()
            .find(|key| key.contains(".."))
            .map(String::as_str)
    }

    /// The table as text, with one line per value.
    pub fn to_text(&self) -> String {
        let mut order: Vec<&str> = vec![];
        let mut keys: HashMap<&str, Vec<&str>> = HashMap::new();
        for row in &self.rows {
            keys.entry(&row.value)
                .or_insert_with(|| {
                    order.push(&row.value);
                    vec![]
                })
                .push(&row.key);
        }
        order
            .into_iter()
            .map(|value| format!("{value} = {}\n", keys[value].join(", ")))
            .collect()
    }
}

/// Splits a key before its last run of digits.
fn split_digits(key: &str) -> (&str, &str) {
    let prefix = key.trim_end_matches(|c: char| c.is_ascii_digit());
    key.split_at(prefix.len())
}

fn parse_number(digits: &str) -> Option<u64> {
    if digits.len() > MAX_RANGE_DIGITS {
        return None;
    }
    digits.parse().ok()
}

/// `Character.isWhitespace`, which Java's `strip` and `isBlank` use.
fn is_java_whitespace(c: char) -> bool {
    matches!(c, '\t'..='\r' | '\u{1c}'..='\u{1f}')
        || (c.is_whitespace()
            && !matches!(c, '\u{85}' | '\u{a0}' | '\u{2007}' | '\u{202f}'))
}

/// Java's `String.strip`.
pub fn java_strip(text: &str) -> &str {
    text.trim_matches(is_java_whitespace)
}

fn lookup_table_name(config: &HashMap<String, String>) -> Option<&str> {
    config
        .get(LOOKUP_TABLE_NAME)
        .map(|name| java_strip(name))
        .filter(|name| !name.is_empty())
}

/// Realm attribute with a mapper's table, when its settings name one.
pub fn lookup_table_attribute(
    config: &HashMap<String, String>,
) -> Option<String> {
    lookup_table_name(config)
        .map(|name| format!("{LOOKUP_TABLE_ATTRIBUTE_PREFIX}{name}"))
}

/// Name for a mapper's new table: its current one or its id, unless another
/// mapper reads that table too.
fn own_lookup_table_name(
    mapper_id: &str,
    mappers: &[IdentityProviderMapperRepresentation],
) -> String {
    let (own, others): (Vec<_>, Vec<_>) = mappers
        .iter()
        .partition(|mapper| mapper.id.as_deref() == Some(mapper_id));
    let names = |mappers: Vec<&'_ IdentityProviderMapperRepresentation>| {
        mappers
            .into_iter()
            .filter_map(|mapper| lookup_table_name(mapper.config.as_ref()?))
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    let used = names(others);
    names(own)
        .into_iter()
        .chain([mapper_id.to_string()])
        .find(|name| !used.contains(name))
        .unwrap_or_else(|| Uuid::new_v4().to_string())
}

/// Text of the table a mapper uses: the one in its settings, or the one they
/// name among the realm attributes. `None` when it uses no table.
pub fn lookup_table_text<'a>(
    config: &'a HashMap<String, String>,
    realm_attributes: &'a HashMap<String, String>,
) -> Result<Option<&'a str>, LookupTableError> {
    let not_blank = |text: &&String| !java_strip(text).is_empty();
    let inline = config.get(LOOKUP_TABLE).filter(not_blank);
    match (inline, lookup_table_attribute(config)) {
        (Some(_), Some(_)) => Err(LookupTableError::InvalidSettings),
        (inline, None) => Ok(inline.map(String::as_str)),
        (None, Some(attribute)) => realm_attributes
            .get(&attribute)
            .filter(not_blank)
            .map(|table| Some(table.as_str()))
            .ok_or(LookupTableError::MissingTable),
    }
}

/// Removes the lookup tables no mapper names.
pub fn remove_unused_lookup_tables(
    attributes: &mut HashMap<String, String>,
    mappers: &[IdentityProviderMapperRepresentation],
) {
    let used: HashSet<String> = mappers
        .iter()
        .filter_map(|mapper| lookup_table_attribute(mapper.config.as_ref()?))
        .collect();
    attributes.retain(|name, _| {
        !is_lookup_table_attribute(name) || used.contains(name)
    });
}

/// Lookup mappers of an election event and the realm attributes with their
/// tables.
#[derive(Debug, Default)]
pub struct RealmLookupMappers {
    pub mappers: Vec<IdentityProviderMapperRepresentation>,
    pub attributes: HashMap<String, String>,
    /// Whether the Keycloak nodes that answered can read tables stored in the
    /// realm. An older one ignores the table's name and stores the raw key.
    pub realm_tables_supported: bool,
}

/// Whether the lookup mapper has the setting that names a table in the realm.
fn supports_realm_tables(
    mapper_types: &HashMap<String, IdentityProviderMapperTypeRepresentation>,
) -> bool {
    mapper_types
        .get(LOOKUP_MAPPER)
        .and_then(|mapper_type| mapper_type.properties.as_ref())
        .is_some_and(|properties| {
            properties.iter().any(|property| {
                property.name.as_deref() == Some(LOOKUP_TABLE_NAME)
            })
        })
}

#[instrument(err)]
pub async fn get_lookup_mappers(
    tenant_id: &str,
    election_event_id: &str,
) -> Result<RealmLookupMappers> {
    let realm = get_event_realm(tenant_id, election_event_id);
    validate_keycloak_path_segment(&realm)?;
    let admin = KeycloakAdminClient::new().await?;
    let providers = admin
        .client
        .realm_identity_provider_instances_get(
            &realm,
            Some(true),
            Some(0),
            Some(MAX_IDENTITY_PROVIDERS),
            None,
        )
        .await
        .map_err(|err| anyhow!("Error listing identity providers: {err:?}"))?;
    let mut mappers = vec![];
    let mut realm_tables_supported = true;
    for alias in providers.into_iter().filter_map(|provider| provider.alias) {
        validate_keycloak_path_segment(&alias)?;
        let provider_mappers: Vec<IdentityProviderMapperRepresentation> = admin
            .client
            .realm_identity_provider_instances_with_alias_mappers_get(
                &realm, &alias,
            )
            .await
            .map_err(|err| {
                anyhow!("Error listing identity provider mappers: {err:?}")
            })?;
        let lookup_mappers: Vec<_> = provider_mappers
            .into_iter()
            .filter(|mapper| {
                mapper.identity_provider_mapper.as_deref()
                    == Some(LOOKUP_MAPPER)
            })
            .collect();
        if lookup_mappers.is_empty() {
            continue;
        }
        mappers.extend(lookup_mappers);
        let mapper_types = admin
            .client
            .realm_identity_provider_instances_with_alias_mapper_types_get(
                &realm, &alias,
            )
            .await
            .map_err(|err| {
                anyhow!("Error listing identity provider mapper types: {err:?}")
            })?;
        realm_tables_supported &= supports_realm_tables(&mapper_types);
    }
    let mut attributes = admin.get_realm_attributes(&realm).await?;
    attributes.retain(|name, _| is_lookup_table_attribute(name));
    Ok(RealmLookupMappers {
        mappers,
        attributes,
        realm_tables_supported,
    })
}

/// Stores a table in the realm and points the mapper to it. Tables that other
/// mappers use don't change.
///
/// The table is written first, so the mapper never names a missing one, and
/// the mapper changes in one request, so it never has two tables.
#[instrument(skip(mapper, mappers, table), err)]
pub async fn save_lookup_table(
    tenant_id: &str,
    election_event_id: &str,
    mapper: &IdentityProviderMapperRepresentation,
    mappers: &[IdentityProviderMapperRepresentation],
    table: &str,
) -> Result<()> {
    let realm = get_event_realm(tenant_id, election_event_id);
    let (Some(alias), Some(id)) = (&mapper.identity_provider_alias, &mapper.id)
    else {
        return Err(anyhow!("The mapper has no id or identity provider"));
    };
    validate_keycloak_path_segment(alias)?;
    validate_keycloak_path_segment(id)?;

    let mut config = mapper.config.clone().unwrap_or_default();
    let name = own_lookup_table_name(id, mappers);
    let attribute = format!("{LOOKUP_TABLE_ATTRIBUTE_PREFIX}{name}");
    config.insert(LOOKUP_TABLE_NAME.to_string(), name);
    config.remove(LOOKUP_TABLE);

    KeycloakAdminClient::new()
        .await?
        .set_lookup_table(&realm, attribute, table.to_string())
        .await?;

    if mapper.config.as_ref() != Some(&config) {
        KeycloakAdminClient::new()
            .await?
            .client
            .realm_identity_provider_instances_with_alias_mappers_with_id_put(
                &realm,
                alias,
                id,
                IdentityProviderMapperRepresentation {
                    config: Some(config),
                    ..mapper.clone()
                },
            )
            .await
            .map_err(|err| anyhow!("Error updating the mapper: {err:?}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    const SHARED_CASES: &str = include_str!(
        "../../../../keycloak-extensions/idp-attribute-mapper/src/test/resources/lookup-table-cases.json"
    );

    fn shared_cases(kind: &str) -> Vec<Value> {
        let cases: Value = serde_json::from_str(SHARED_CASES).unwrap();
        cases[kind].as_array().unwrap().clone()
    }

    fn parse_case(case: &Value) -> Result<LookupTable, LookupTableError> {
        LookupTable::parse(
            case["table"].as_str().unwrap(),
            case["case"].as_str().unwrap().parse().unwrap(),
        )
    }

    fn strings(entries: &[(&str, &str)]) -> HashMap<String, String> {
        entries
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    fn sorted_rows(table: &LookupTable) -> Vec<LookupRow> {
        let mut rows = table.rows().to_vec();
        rows.sort_by(|a, b| a.key.cmp(&b.key));
        rows
    }

    #[test]
    fn reads_the_shared_valid_cases_as_keycloak_does() {
        for case in shared_cases("valid") {
            let table = parse_case(&case).unwrap();
            assert_eq!(table.rows().len(), case["size"], "{}", case["name"]);
            let written =
                LookupTable::parse(&table.to_text(), table.case).unwrap();
            assert_eq!(
                sorted_rows(&written),
                sorted_rows(&table),
                "{}",
                case["name"]
            );
        }
    }

    #[test]
    fn rejects_the_shared_invalid_cases_as_keycloak_does() {
        for case in shared_cases("invalid") {
            assert!(parse_case(&case).is_err(), "{}", case["name"]);
        }
    }

    #[test]
    fn finish_names_every_overlapping_row() {
        let mut table = LookupTable::new(LookupKeyCase::NONE);
        for (key, value) in [("1..5", "a"), ("7..9", "b"), ("5..8", "c")] {
            table.add(key, value).unwrap();
        }
        assert_eq!(table.finish(), [1, 2]);
    }

    #[test]
    fn a_mapper_never_replaces_a_table_that_others_use() {
        let mapper =
            |id: &str, table: &str| IdentityProviderMapperRepresentation {
                id: Some(id.to_string()),
                config: Some(strings(&[("lookup.table.name", table)])),
                ..Default::default()
            };
        let name = |others: &[(&str, &str)], table: &str| {
            let mut mappers = vec![mapper("own", table)];
            mappers.extend(others.iter().map(|(id, name)| mapper(id, name)));
            own_lookup_table_name("own", &mappers)
        };
        assert_eq!(name(&[], ""), "own");
        assert_eq!(name(&[("b", "other")], "areas"), "areas");
        assert_eq!(name(&[("b", " areas ")], "areas"), "own");
        let unused = name(&[("b", "areas"), ("c", "own")], "areas");
        assert!(!["areas", "own"].contains(&unused.as_str()));
    }

    #[test]
    fn detects_a_keycloak_that_cannot_read_tables_in_the_realm() {
        let supported = |mapper: &str, settings: &[&str]| {
            let properties: Vec<Value> = settings
                .iter()
                .map(|name| serde_json::json!({ "name": name }))
                .collect();
            supports_realm_tables(
                &serde_json::from_value(serde_json::json!({
                    mapper: { "id": mapper, "properties": properties }
                }))
                .unwrap(),
            )
        };
        assert!(supported(
            LOOKUP_MAPPER,
            &["sources", "lookup.table", "lookup.table.name"]
        ));
        assert!(!supported(LOOKUP_MAPPER, &["sources", "lookup.table"]));
        assert!(!supported("another-mapper", &["lookup.table.name"]));
        assert!(!supports_realm_tables(&HashMap::new()));
    }

    #[test]
    fn finds_single_keys_written_like_ranges() {
        let key = |text: &str| {
            LookupTable::parse(text, LookupKeyCase::NONE)
                .unwrap()
                .range_like_key()
                .map(str::to_string)
        };
        assert_eq!(key("area-1 = 1..9, 12"), None);
        assert_eq!(key("1..9,area-1"), Some("1..9".to_string()));
    }

    #[test]
    fn finds_the_table_in_the_settings_or_in_the_realm() {
        let attributes = strings(&[
            ("idp-lookup-table.areas", "a = 1"),
            ("idp-lookup-table.blank", " "),
        ]);
        let text = |config: &[(&str, &str)]| {
            let config = strings(config);
            lookup_table_text(&config, &attributes)
                .map(|text| text.map(str::to_string))
        };
        assert_eq!(text(&[]), Ok(None));
        assert_eq!(text(&[("lookup.table", " \n")]), Ok(None));
        assert_eq!(
            text(&[("lookup.table", "b = 1")]),
            Ok(Some("b = 1".to_string()))
        );
        assert_eq!(
            text(&[("lookup.table.name", " areas ")]),
            Ok(Some("a = 1".to_string()))
        );
        for name in ["blank", "missing"] {
            assert_eq!(
                text(&[("lookup.table.name", name)]),
                Err(LookupTableError::MissingTable)
            );
        }
        assert_eq!(
            text(&[("lookup.table", "b = 1"), ("lookup.table.name", "areas")]),
            Err(LookupTableError::InvalidSettings)
        );
    }

    #[test]
    fn removes_only_the_tables_no_mapper_names() {
        let mut attributes = strings(&[
            ("idp-lookup-table.used", "a = 1"),
            ("idp-lookup-table.unused", "a = 1"),
            ("smart-link-enabled", "true"),
        ]);
        let mapper = IdentityProviderMapperRepresentation {
            config: Some(strings(&[("lookup.table.name", "used")])),
            ..Default::default()
        };
        remove_unused_lookup_tables(&mut attributes, &[mapper]);
        assert_eq!(
            attributes,
            strings(&[
                ("idp-lookup-table.used", "a = 1"),
                ("smart-link-enabled", "true"),
            ])
        );
    }
}
