// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Lookup tables of the "Attribute Transform and Lookup" identity provider
//! mapper (`packages/keycloak-extensions/idp-attribute-mapper`).

use keycloak::types::IdentityProviderMapperRepresentation;
use std::collections::{HashMap, HashSet};

/// Mapper type of the lookup mapper.
pub const LOOKUP_MAPPER: &str = "sequent-attribute-lookup-idp-mapper";

/// Realm attributes with this prefix hold named lookup tables. Must match
/// `MapperSettings.LOOKUP_TABLE_ATTRIBUTE_PREFIX` in the Keycloak extension.
pub const LOOKUP_TABLE_ATTRIBUTE_PREFIX: &str = "idp-lookup-table.";

pub const LOOKUP_TABLE: &str = "lookup.table";
pub const LOOKUP_TABLE_NAME: &str = "lookup.table.name";

/// Whether a realm attribute holds a lookup table.
pub fn is_lookup_table_attribute(name: &str) -> bool {
    name.trim().starts_with(LOOKUP_TABLE_ATTRIBUTE_PREFIX)
}

/// Why Keycloak refuses a mapper's table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LookupTableError {
    /// The settings hold a table and name another one.
    InvalidSettings,
    /// The named table isn't in the realm.
    MissingTable,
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

/// Realm attribute with a mapper's table, when its settings name one.
pub fn lookup_table_attribute(
    config: &HashMap<String, String>,
) -> Option<String> {
    config
        .get(LOOKUP_TABLE_NAME)
        .map(|name| java_strip(name))
        .filter(|name| !name.is_empty())
        .map(|name| format!("{LOOKUP_TABLE_ATTRIBUTE_PREFIX}{name}"))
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

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(entries: &[(&str, &str)]) -> HashMap<String, String> {
        entries
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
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
