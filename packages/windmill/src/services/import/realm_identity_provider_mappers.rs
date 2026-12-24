// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Which identity-provider mappers an imported election-event realm may keep
//! although the platform template doesn't define them.
//!
//! Brokered events need their own mappers: the voter's username, group, tenant
//! and area come from the identity provider. A mapper is kept when it can only
//! give a brokered user what the import already grants: a template group, the
//! importing tenant, an area of the imported event, or user attributes no
//! token claim reads. Anything that could grant roles or other token claims
//! is still removed.

use keycloak::types::{
    GroupRepresentation, IdentityProviderMapperRepresentation, RealmRepresentation,
};
use sequent_core::services::keycloak::{
    is_lookup_table_attribute, java_strip, lookup_table_attribute, lookup_table_text, LOOKUP_MAPPER,
};
use std::collections::{HashMap, HashSet};

const HARDCODED_ATTRIBUTE_MAPPER: &str = "hardcoded-attribute-idp-mapper";
const HARDCODED_GROUP_MAPPER: &str = "oidc-hardcoded-group-idp-mapper";
/// Mappers that copy a value sent by the identity provider into a user attribute.
const ATTRIBUTE_IMPORTERS: [&str; 2] = [
    "saml-user-attribute-idp-mapper",
    "oidc-user-attribute-idp-mapper",
];
/// Mappers that only build the username of a user created on first login.
const USERNAME_MAPPERS: [&str; 2] = ["saml-username-idp-mapper", "oidc-username-idp-mapper"];

const TENANT_ID_ATTRIBUTE: &str = "tenant-id";
const AREA_ID_ATTRIBUTE: &str = "area-id";
/// Read by name, not through its config, by the authorized-elections token mapper.
const ELECTIONS_MAPPER_AREA_ATTRIBUTE: &str = "area_id";
const AREA_ATTRIBUTES: [&str; 2] = [AREA_ID_ATTRIBUTE, ELECTIONS_MAPPER_AREA_ATTRIBUTE];

/// Lookup mapper `target` that sets the username instead of an attribute.
const USERNAME_TARGET: &str = "USERNAME";
const USER_ATTRIBUTE_TARGET: &str = "USER_ATTRIBUTE";
/// Lookup mapper `on.miss` that stores `default.value`.
const DEFAULT_ON_MISS: &str = "DEFAULT";

/// What the import grants, against which imported mappers are checked.
#[derive(Debug, Clone, Default)]
pub struct ImportedRealmScope {
    /// Tenant the event is imported into.
    pub tenant_id: String,
    /// Ids of the imported event's areas, after id replacement.
    pub area_ids: HashSet<String>,
}

/// What the template allows, read once per import.
pub(super) struct IdpMapperPolicy<'a> {
    scope: &'a ImportedRealmScope,
    /// User attributes the template's token-claim mappers read.
    claim_attributes: HashSet<String>,
    /// Paths of the template's groups.
    template_groups: HashSet<String>,
    /// Identity providers of the imported realm.
    identity_providers: HashSet<String>,
    /// Realm attributes of the imported realm that hold lookup tables.
    lookup_tables: HashMap<String, String>,
}

impl<'a> IdpMapperPolicy<'a> {
    pub(super) fn new(
        template: &RealmRepresentation,
        imported: &RealmRepresentation,
        claim_attributes: HashSet<String>,
        scope: &'a ImportedRealmScope,
    ) -> Self {
        let mut template_groups = HashSet::new();
        collect_group_paths(
            template.groups.as_deref().unwrap_or_default(),
            &mut template_groups,
        );
        let identity_providers = imported
            .identity_providers
            .iter()
            .flatten()
            .filter_map(|provider| provider.alias.clone())
            .collect();
        let lookup_tables = imported
            .attributes
            .iter()
            .flatten()
            .filter(|(name, _)| is_lookup_table_attribute(name))
            .map(|(name, table)| (name.clone(), table.clone()))
            .collect();
        let mut claim_attributes = claim_attributes;
        claim_attributes.insert(ELECTIONS_MAPPER_AREA_ATTRIBUTE.to_string());
        Self {
            scope,
            claim_attributes,
            template_groups,
            identity_providers,
            lookup_tables,
        }
    }

    /// Whether a mapper equal to a template one can still differ from it: its
    /// table comes from the imported realm.
    pub(super) fn uses_imported_table(mapper: &IdentityProviderMapperRepresentation) -> bool {
        mapper.identity_provider_mapper.as_deref() == Some(LOOKUP_MAPPER)
            && mapper
                .config
                .as_ref()
                .and_then(lookup_table_attribute)
                .is_some()
    }

    /// `None` when the mapper may stay, otherwise why it is removed.
    pub(super) fn rejection(
        &self,
        mapper: &IdentityProviderMapperRepresentation,
    ) -> Option<String> {
        let alias = mapper
            .identity_provider_alias
            .as_deref()
            .unwrap_or_default();
        if !self.identity_providers.contains(alias) {
            return Some(format!(
                "its identity provider '{alias}' isn't in the realm"
            ));
        }
        let kind = mapper
            .identity_provider_mapper
            .as_deref()
            .unwrap_or_default();
        let config = |key: &str| {
            mapper
                .config
                .as_ref()
                .and_then(|config| config.get(key))
                .map(String::as_str)
                .unwrap_or_default()
        };
        match kind {
            LOOKUP_MAPPER => match config("target") {
                USERNAME_TARGET => None,
                "" | USER_ATTRIBUTE_TARGET => {
                    let table = mapper.config.as_ref().map_or(Ok(None), |config| {
                        lookup_table_text(config, &self.lookup_tables)
                    });
                    let values = match table {
                        Ok(table) => lookup_values(
                            table.unwrap_or_default(),
                            config("on.miss"),
                            config("default.value"),
                        ),
                        Err(_) => AttributeValues::Invalid,
                    };
                    self.attribute_rejection(config("target.attribute"), values)
                }
                target => Some(format!("its target '{target}' isn't valid")),
            },
            HARDCODED_ATTRIBUTE_MAPPER => self.attribute_rejection(
                config("attribute"),
                AttributeValues::Exactly(config("attribute.value")),
            ),
            kind if ATTRIBUTE_IMPORTERS.contains(&kind) => {
                self.attribute_rejection(config("user.attribute"), AttributeValues::FromProvider)
            }
            kind if USERNAME_MAPPERS.contains(&kind) => None,
            HARDCODED_GROUP_MAPPER => {
                let group = config("group");
                (!self.template_groups.contains(group))
                    .then(|| format!("group '{group}' isn't a template group"))
            }
            _ => Some(format!("mapper type '{kind}' can grant roles or claims")),
        }
    }

    fn attribute_rejection(&self, attribute: &str, values: AttributeValues) -> Option<String> {
        let attribute = attribute.trim();
        if attribute.is_empty() {
            return Some("it names no user attribute".to_string());
        }
        if !self.claim_attributes.contains(attribute) {
            return None;
        }
        let in_scope_area = |value: &str| {
            self.scope
                .area_ids
                .contains(value.to_ascii_lowercase().as_str())
        };
        let allowed = match (attribute, values) {
            (TENANT_ID_ATTRIBUTE, AttributeValues::Exactly(value)) => value == self.scope.tenant_id,
            (attribute, AttributeValues::Exactly(value))
                if AREA_ATTRIBUTES.contains(&attribute) =>
            {
                in_scope_area(value)
            }
            (attribute, AttributeValues::Listed(values))
                if AREA_ATTRIBUTES.contains(&attribute) =>
            {
                values.iter().all(|value| in_scope_area(value))
            }
            _ => false,
        };
        (!allowed).then(|| {
            format!(
                "it sets token-claim attribute '{attribute}' to values outside the imported event"
            )
        })
    }
}

enum AttributeValues<'a> {
    /// A single fixed value.
    Exactly(&'a str),
    /// Every value the mapper can write; never empty.
    Listed(Vec<&'a str>),
    /// Whatever the identity provider sends.
    FromProvider,
    /// A configuration Keycloak refuses, so what it writes can't be checked.
    Invalid,
}

/// What a lookup mapper can write, read the way `LookupTable.java` and
/// `MapperSettings.java` read its configuration.
fn lookup_values<'a>(table: &'a str, on_miss: &str, default_value: &'a str) -> AttributeValues<'a> {
    if java_strip(table).is_empty() {
        // Keycloak ignores a blank table and stores the provider's value.
        return AttributeValues::FromProvider;
    }
    let mut values = Vec::new();
    for line in table.split('\n').map(java_strip) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let value = match line.split_once('=') {
            Some((_, keys)) if keys.split(',').any(|key| java_strip(key).is_empty()) => {
                return AttributeValues::Invalid
            }
            Some((value, _)) => java_strip(value),
            None => match line.split(',').collect::<Vec<_>>()[..] {
                [key, value] if !java_strip(key).is_empty() => java_strip(value),
                _ => return AttributeValues::Invalid,
            },
        };
        if value.is_empty() {
            return AttributeValues::Invalid;
        }
        values.push(value);
    }
    if values.is_empty() {
        // Every lookup misses, so the table is as good as absent.
        return AttributeValues::Invalid;
    }
    if on_miss == DEFAULT_ON_MISS {
        values.push(default_value);
    }
    AttributeValues::Listed(values)
}

fn collect_group_paths(groups: &[GroupRepresentation], paths: &mut HashSet<String>) {
    for group in groups {
        if let Some(path) = &group.path {
            paths.insert(path.clone());
        } else if let Some(name) = &group.name {
            paths.insert(format!("/{name}"));
        }
        collect_group_paths(group.sub_groups.as_deref().unwrap_or_default(), paths);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use keycloak::types::IdentityProviderRepresentation;

    const TENANT: &str = "90505c8a-23a9-4cdf-a26b-4e19f6a097d5";
    const OTHER_TENANT: &str = "11111111-2222-4333-8444-555555555555";
    const AREA_A: &str = "2e4c79f5-be4f-4ab3-8c9b-acc000000001";
    const AREA_B: &str = "2e4c79f5-be4f-4ab3-8c9b-acc000000002";
    const FOREIGN_AREA: &str = "dda7b96c-9a29-494a-8b86-02b000000003";

    fn scope() -> ImportedRealmScope {
        ImportedRealmScope {
            tenant_id: TENANT.to_string(),
            area_ids: [AREA_A, AREA_B].map(str::to_string).into(),
        }
    }

    fn template() -> RealmRepresentation {
        RealmRepresentation {
            groups: Some(vec![GroupRepresentation {
                name: Some("voter".to_string()),
                path: Some("/voter".to_string()),
                ..Default::default()
            }]),
            ..Default::default()
        }
    }

    fn imported() -> RealmRepresentation {
        RealmRepresentation {
            identity_providers: Some(vec![IdentityProviderRepresentation {
                alias: Some("idp".to_string()),
                ..Default::default()
            }]),
            ..Default::default()
        }
    }

    fn claim_attributes() -> HashSet<String> {
        ["tenant-id", "area-id", "authorized-election-ids"]
            .map(str::to_string)
            .into()
    }

    fn mapper(kind: &str, config: &[(&str, &str)]) -> IdentityProviderMapperRepresentation {
        IdentityProviderMapperRepresentation {
            name: Some("m".to_string()),
            identity_provider_alias: Some("idp".to_string()),
            identity_provider_mapper: Some(kind.to_string()),
            config: Some(
                config
                    .iter()
                    .map(|(key, value)| (key.to_string(), value.to_string()))
                    .collect::<HashMap<_, _>>(),
            ),
            ..Default::default()
        }
    }

    fn rejection(mapper: &IdentityProviderMapperRepresentation) -> Option<String> {
        let scope = scope();
        IdpMapperPolicy::new(&template(), &imported(), claim_attributes(), &scope).rejection(mapper)
    }

    #[test]
    fn keeps_a_lookup_into_the_events_areas() {
        let table = format!("# area = keys\n{AREA_A} = 01:0001..01:0100\n02:0001,{AREA_B}");
        assert_eq!(
            rejection(&mapper(
                LOOKUP_MAPPER,
                &[("target.attribute", "area-id"), ("lookup.table", &table)]
            )),
            None
        );
    }

    #[test]
    fn drops_a_lookup_or_default_into_another_events_area() {
        let table = format!("{AREA_A} = 1\n{FOREIGN_AREA} = 2");
        assert!(rejection(&mapper(
            LOOKUP_MAPPER,
            &[("target.attribute", "area-id"), ("lookup.table", &table)]
        ))
        .is_some());
        assert!(rejection(&mapper(
            LOOKUP_MAPPER,
            &[
                ("target.attribute", "area-id"),
                ("lookup.table", &format!("{AREA_A} = 1")),
                ("on.miss", "DEFAULT"),
                ("default.value", FOREIGN_AREA),
            ]
        ))
        .is_some());
    }

    fn named_lookup(attributes: &[(&str, &str)], extra: &[(&str, &str)]) -> Option<String> {
        let mut config = vec![
            ("target.attribute", "area-id"),
            ("lookup.table.name", "areas"),
        ];
        config.extend_from_slice(extra);
        let mut realm = imported();
        realm.attributes = Some(
            attributes
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect(),
        );
        let scope = scope();
        IdpMapperPolicy::new(&template(), &realm, claim_attributes(), &scope)
            .rejection(&mapper(LOOKUP_MAPPER, &config))
    }

    #[test]
    fn checks_a_table_kept_in_the_realm_like_an_inline_one() {
        let own = format!("{AREA_A} = 1..9");
        let foreign = format!("{AREA_A} = 1..9\n{FOREIGN_AREA} = 10");
        assert_eq!(named_lookup(&[("idp-lookup-table.areas", &own)], &[]), None);
        assert!(named_lookup(&[("idp-lookup-table.areas", &foreign)], &[]).is_some());
        // Missing, empty, or set in both places: Keycloak refuses the mapper.
        assert!(named_lookup(&[], &[]).is_some());
        assert!(named_lookup(&[("areas", &own)], &[]).is_some());
        assert!(named_lookup(&[("idp-lookup-table.areas", " ")], &[]).is_some());
        assert!(named_lookup(
            &[("idp-lookup-table.areas", &own)],
            &[("lookup.table", &own)]
        )
        .is_some());
    }

    #[test]
    fn drops_a_claim_lookup_without_a_table() {
        for table in ["", "  \n"] {
            assert!(rejection(&mapper(
                LOOKUP_MAPPER,
                &[
                    ("target.attribute", "area-id"),
                    ("sources", "area"),
                    ("lookup.table", table),
                ]
            ))
            .is_some());
        }
        assert!(rejection(&mapper(
            LOOKUP_MAPPER,
            &[("target.attribute", "area-id"), ("sources", "area")]
        ))
        .is_some());
    }

    fn area_lookup(table: &str, extra: &[(&str, &str)]) -> Option<String> {
        let mut config = vec![
            ("target.attribute", "area-id"),
            ("sources", "area"),
            ("lookup.table", table),
        ];
        config.extend_from_slice(extra);
        rejection(&mapper(LOOKUP_MAPPER, &config))
    }

    #[test]
    fn drops_area_values_that_are_not_exactly_an_event_area() {
        let unhyphenated = FOREIGN_AREA.replace('-', "");
        for table in [
            format!("{unhyphenated} = 1"),
            format!("1,{unhyphenated}"),
            format!("{{{FOREIGN_AREA}}} = 1"),
            format!("x{AREA_A} = 1"),
            "anything = 1".to_string(),
        ] {
            assert!(area_lookup(&table, &[]).is_some(), "{table}");
        }
        assert!(area_lookup(
            &format!("{AREA_A} = 1"),
            &[("on.miss", "DEFAULT"), ("default.value", &unhyphenated)]
        )
        .is_some());
    }

    #[test]
    fn drops_area_tables_without_rows_or_that_keycloak_cant_parse() {
        for table in [
            "\u{1c}\u{1d}\u{1e}\u{1f}",
            "# only a comment",
            " = 1",
            "1,2,3",
        ] {
            assert!(area_lookup(table, &[]).is_some(), "{table:?}");
        }
    }

    #[test]
    fn reads_area_values_as_keycloak_does() {
        let table = format!(
            "# was {FOREIGN_AREA}\n\n{} = 1, 2..9\r\n10,{AREA_B}\n",
            AREA_A.to_uppercase()
        );
        assert_eq!(area_lookup(&table, &[]), None);
        assert_eq!(
            area_lookup(
                &table,
                &[("on.miss", "UNSET"), ("default.value", FOREIGN_AREA)]
            ),
            None
        );
    }

    #[test]
    fn checks_the_area_attribute_the_elections_mapper_reads() {
        let mapper = |value: &str| {
            mapper(
                HARDCODED_ATTRIBUTE_MAPPER,
                &[("attribute", "area_id"), ("attribute.value", value)],
            )
        };
        assert_eq!(rejection(&mapper(AREA_A)), None);
        assert!(rejection(&mapper(FOREIGN_AREA)).is_some());
    }

    #[test]
    fn reads_target_and_tenant_exactly_as_keycloak_stores_them() {
        for target in [" USERNAME", "username", "Username"] {
            assert!(
                area_lookup(&format!("{FOREIGN_AREA} = 1"), &[("target", target)]).is_some(),
                "{target}"
            );
        }
        assert!(rejection(&mapper(
            HARDCODED_ATTRIBUTE_MAPPER,
            &[
                ("attribute", "tenant-id"),
                ("attribute.value", &format!(" {TENANT}"))
            ]
        ))
        .is_some());
    }

    #[test]
    fn keeps_username_and_non_claim_lookups() {
        assert_eq!(
            rejection(&mapper(
                LOOKUP_MAPPER,
                &[("target", "USERNAME"), ("sources", "$nameid")]
            )),
            None
        );
        assert_eq!(
            rejection(&mapper(
                LOOKUP_MAPPER,
                &[("target.attribute", "precinct"), ("sources", "precinct")]
            )),
            None
        );
    }

    #[test]
    fn drops_lookups_into_other_claim_attributes() {
        for attribute in ["tenant-id", "authorized-election-ids"] {
            assert!(rejection(&mapper(
                LOOKUP_MAPPER,
                &[
                    ("target.attribute", attribute),
                    ("lookup.table", &format!("{TENANT} = 1"))
                ]
            ))
            .is_some());
        }
    }

    #[test]
    fn keeps_the_importing_tenant_and_drops_another() {
        let hardcoded = |value| {
            mapper(
                HARDCODED_ATTRIBUTE_MAPPER,
                &[("attribute", "tenant-id"), ("attribute.value", value)],
            )
        };
        assert_eq!(rejection(&hardcoded(TENANT)), None);
        assert!(rejection(&hardcoded(OTHER_TENANT)).is_some());
    }

    #[test]
    fn keeps_template_groups_only() {
        assert_eq!(
            rejection(&mapper(HARDCODED_GROUP_MAPPER, &[("group", "/voter")])),
            None
        );
        assert!(rejection(&mapper(HARDCODED_GROUP_MAPPER, &[("group", "/admins")])).is_some());
    }

    #[test]
    fn importers_may_not_write_claim_attributes() {
        let importer = |attribute| {
            mapper(
                "saml-user-attribute-idp-mapper",
                &[("attribute.name", "x"), ("user.attribute", attribute)],
            )
        };
        assert_eq!(rejection(&importer("firstName")), None);
        assert!(rejection(&importer("area-id")).is_some());
    }

    #[test]
    fn drops_role_mappers_unknown_types_and_orphans() {
        assert!(rejection(&mapper("oidc-role-idp-mapper", &[("role", "admin-user")])).is_some());
        assert!(rejection(&mapper("hardcoded-role-idp-mapper", &[("role", "user")])).is_some());
        let mut orphan = mapper(USERNAME_MAPPERS[0], &[]);
        orphan.identity_provider_alias = Some("gone".to_string());
        assert!(rejection(&orphan).is_some());
    }
}
