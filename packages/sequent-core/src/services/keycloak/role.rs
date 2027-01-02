// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use super::validate_keycloak_path_segment;
use crate::services::keycloak::KeycloakAdminClient;
use crate::types::keycloak::*;
use crate::types::permissions::RealmRolePolicy;
use anyhow::{anyhow, Result};
use keycloak::types::GroupRepresentation;
use std::convert::From;
use tracing::instrument;

impl From<GroupRepresentation> for Role {
    fn from(item: GroupRepresentation) -> Self {
        Role {
            id: item.id.clone(),
            name: item.name.clone(),
            permissions: item.realm_roles.clone(),
            access: item.access.clone(),
            attributes: item.attributes.clone(),
            client_roles: item.client_roles.clone(),
        }
    }
}

impl From<Role> for GroupRepresentation {
    fn from(item: Role) -> Self {
        GroupRepresentation {
            access: item.access.clone(),
            attributes: item.attributes.clone(),
            client_roles: item.client_roles.clone(),
            id: item.id.clone(),
            name: item.name.clone(),
            path: None,
            realm_roles: item.permissions.clone(),
            sub_groups: None,
            parent_id: None,
            sub_group_count: None,
        }
    }
}

impl KeycloakAdminClient {
    #[instrument(skip(self), err)]
    pub async fn list_roles(
        self,
        realm: &str,
        search: Option<String>,
        limit: Option<usize>,
        offset: Option<usize>,
    ) -> Result<(Vec<Role>, usize)> {
        validate_keycloak_path_segment(realm)?;
        let group_representations: Vec<GroupRepresentation> = self
            .client
            .realm_groups_get(
                realm.clone(),
                Some(false),
                None,
                None,
                None,
                None,
                search.clone(),
                None,
            )
            .await
            .map_err(|err| anyhow!("{:?}", err))?;

        let count = group_representations.len();
        let start = offset.unwrap_or(0);
        let end = match limit {
            Some(num) => usize::min(count, start + num),
            None => count,
        };
        let slized_group_representations = &group_representations[start..end];
        let roles = slized_group_representations
            .into_iter()
            .map(|role| role.clone().into())
            .collect();
        Ok((roles, count))
    }

    #[instrument(skip(self), err)]
    pub async fn list_user_roles(
        self,
        realm: &str,
        user_id: &str,
    ) -> Result<Vec<Role>> {
        validate_keycloak_path_segment(realm)?;
        validate_keycloak_path_segment(user_id)?;
        let groups: Vec<GroupRepresentation> = self
            .client
            .realm_users_with_user_id_groups_get(
                realm,
                user_id,
                Some(false),
                None,
                None,
                None,
            )
            .await
            .map_err(|err| anyhow!("{:?}", err))?;
        let roles = groups.into_iter().map(|group| group.into()).collect();
        Ok(roles)
    }

    #[instrument(skip(self), err)]
    pub async fn set_user_role(
        self: &KeycloakAdminClient,
        realm: &str,
        user_id: &str,
        role_id: &str,
    ) -> Result<()> {
        validate_keycloak_path_segment(realm)?;
        validate_keycloak_path_segment(user_id)?;
        validate_keycloak_path_segment(role_id)?;
        self.client
            .realm_users_with_user_id_groups_with_group_id_put(
                realm, user_id, role_id,
            )
            .await
            .map_err(|err| anyhow!("{:?}", err))?;
        Ok(())
    }

    /// Give a user realm roles by name.
    #[instrument(skip(self), err)]
    pub async fn add_realm_roles_to_user(
        &self,
        realm: &str,
        user_id: &str,
        role_names: &[&str],
    ) -> Result<()> {
        let mut roles = Vec::with_capacity(role_names.len());
        for role_name in role_names {
            roles.push(
                self.client
                    .realm_roles_with_role_name_get(realm, role_name)
                    .await
                    .map_err(|err| anyhow!("{:?}", err))?,
            );
        }
        self.client
            .realm_users_with_user_id_role_mappings_realm_post(
                realm, user_id, roles,
            )
            .await
            .map_err(|err| anyhow!("{:?}", err))?;
        Ok(())
    }

    #[instrument(skip(self), err)]
    pub async fn delete_user_role(
        self,
        realm: &str,
        user_id: &str,
        role_id: &str,
    ) -> Result<()> {
        validate_keycloak_path_segment(realm)?;
        validate_keycloak_path_segment(user_id)?;
        validate_keycloak_path_segment(role_id)?;
        self.client
            .realm_users_with_user_id_groups_with_group_id_delete(
                realm, user_id, role_id,
            )
            .await
            .map_err(|err| anyhow!("{:?}", err))?;
        Ok(())
    }

    #[instrument(skip(self), err)]
    pub async fn delete_role(self, realm: &str, role_id: &str) -> Result<()> {
        validate_keycloak_path_segment(realm)?;
        validate_keycloak_path_segment(role_id)?;
        self.client
            .realm_groups_with_group_id_delete(realm, role_id)
            .await
            .map_err(|err| anyhow!("{:?}", err))?;
        Ok(())
    }

    #[instrument(skip(self), err)]
    pub async fn create_role(self, realm: &str, role: &Role) -> Result<Role> {
        validate_keycloak_path_segment(realm)?;
        for permission in role.permissions.iter().flatten() {
            RealmRolePolicy::require_ordinary(permission)?;
        }
        self.client
            .realm_groups_post(realm, role.clone().into())
            .await
            .map_err(|err| anyhow!("{:?}", err))?;
        Ok(role.clone())
    }

    #[instrument(skip(self), err)]
    pub async fn get_role_by_name(
        self,
        realm: &str,
        role: &Role,
    ) -> Result<Role> {
        validate_keycloak_path_segment(realm)?;
        let (roles, count) = self.list_roles(realm, None, None, None).await?;
        let role_by_named = roles.iter().find(|r| role.name == r.name);
        let new_role = match role_by_named {
            Some(new_rolee) => new_rolee,
            None => role,
        };
        Ok(new_role.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::keycloak::test_support::FakeKeycloak;

    const REALM: &str = "tenant-test";
    const GROUPS_PATH: &str = "/admin/realms/tenant-test/groups";

    fn role(permissions: &[&str]) -> Role {
        Role {
            id: None,
            name: Some("auditors".to_string()),
            permissions: Some(
                permissions.iter().map(|name| name.to_string()).collect(),
            ),
            access: None,
            attributes: None,
            client_roles: None,
        }
    }

    #[rocket::async_test]
    async fn a_role_with_a_reserved_permission_is_not_created() {
        for name in ["admin", "service-account"] {
            let keycloak = FakeKeycloak::start(&[]);
            let result = keycloak
                .client()
                .create_role(REALM, &role(&["election-event-read", name]))
                .await;

            assert!(result.is_err(), "role with {name:?} was created");
            assert!(
                keycloak.requests().is_empty(),
                "{name:?} reached Keycloak"
            );
        }
    }

    #[rocket::async_test]
    async fn a_role_with_ordinary_permissions_is_created() {
        let keycloak = FakeKeycloak::start(&[]);

        keycloak
            .client()
            .create_role(REALM, &role(&["election-event-read", "tally-read"]))
            .await
            .unwrap();

        assert_eq!(keycloak.requests(), [format!("POST {GROUPS_PATH}")]);
    }
}
