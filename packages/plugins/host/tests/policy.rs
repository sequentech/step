// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
use async_trait::async_trait;
use sequent_plugin_api::{HostPorts, Manifest, Operation, Plugin, PluginError};
use sequent_plugin_host::{authorize, authorize_host, postgres::Registry, Identity};
use serde_json::Value;
use uuid::Uuid;

fn manifest() -> Manifest {
    Manifest {
        id: "example",
        version: "1.0.0",
        api_major: 1,
        data_version: 1,
        label_key: "example.title",
        route: "/plugins/example",
        read_permission: "example-read",
        permissions: &["example-read", "example-write"],
        record_kinds: &["item"],
        operations: &[
            Operation {
                name: "list",
                permission: "example-read",
            },
            Operation {
                name: "save",
                permission: "example-write",
            },
        ],
        host_operations: &[Operation {
            name: "sync",
            permission: "example-write",
        }],
    }
}

#[test]
fn reader_cannot_write_and_admin_user_alone_grants_no_plugin_permission() {
    let mut identity = Identity {
        tenant_id: Uuid::new_v4(),
        user_id: "user".into(),
        username: "user".into(),
        roles: vec!["admin-user".into(), "example-read".into()],
    };
    assert!(authorize(&manifest(), "list", &identity).is_ok());
    assert!(matches!(
        authorize(&manifest(), "save", &identity),
        Err(PluginError::Forbidden)
    ));
    identity.roles = vec!["admin-user".into()];
    assert!(matches!(
        authorize(&manifest(), "list", &identity),
        Err(PluginError::Forbidden)
    ));
}

#[test]
fn plugin_roles_do_not_admit_voter_tokens_or_unknown_operations() {
    let identity = Identity {
        tenant_id: Uuid::new_v4(),
        user_id: "voter".into(),
        username: "voter".into(),
        roles: vec!["example-read".into()],
    };
    assert!(matches!(
        authorize(&manifest(), "list", &identity),
        Err(PluginError::Forbidden)
    ));
    assert!(matches!(
        authorize(&manifest(), "sql", &identity),
        Err(PluginError::NotFound)
    ));
}

#[test]
fn unsupported_api_is_rejected_before_dispatch() {
    let identity = Identity {
        tenant_id: Uuid::new_v4(),
        user_id: "user".into(),
        username: "user".into(),
        roles: vec!["admin-user".into(), "example-read".into()],
    };
    let mut plugin = manifest();
    plugin.api_major = 2;
    assert!(matches!(
        authorize(&plugin, "list", &identity),
        Err(PluginError::Incompatible)
    ));
}

#[test]
fn host_operations_are_out_of_reach_of_gateway_requests() {
    let identity = Identity {
        tenant_id: Uuid::new_v4(),
        user_id: "user".into(),
        username: "user".into(),
        roles: vec!["admin-user".into(), "example-write".into()],
    };
    // A client naming a host-only operation finds nothing to run.
    assert!(matches!(
        authorize(&manifest(), "sync", &identity),
        Err(PluginError::NotFound)
    ));
    assert!(authorize_host(&manifest(), "sync", &identity).is_ok());
    // And the host path runs host-only operations only, with their permission.
    assert!(matches!(
        authorize_host(&manifest(), "save", &identity),
        Err(PluginError::NotFound)
    ));
    let reader = Identity {
        roles: vec!["admin-user".into(), "example-read".into()],
        ..identity
    };
    assert!(matches!(
        authorize_host(&manifest(), "sync", &reader),
        Err(PluginError::Forbidden)
    ));
}

struct Bundled(&'static Manifest);

#[async_trait]
impl Plugin for Bundled {
    fn manifest(&self) -> &'static Manifest {
        self.0
    }
    async fn execute(&self, _: &str, _: Value, _: &dyn HostPorts) -> Result<Value, PluginError> {
        Err(PluginError::NotFound)
    }
}

fn registered(manifest: Manifest) -> Result<Registry, PluginError> {
    Registry::new(vec![Box::new(Bundled(Box::leak(Box::new(manifest))))])
}

#[test]
fn host_operations_need_declared_permissions_and_unique_names() {
    assert!(registered(manifest()).is_ok());
    let mut undeclared = manifest();
    undeclared.host_operations = &[Operation {
        name: "sync",
        permission: "example-admin",
    }];
    assert!(matches!(
        registered(undeclared),
        Err(PluginError::Incompatible)
    ));
    let mut shadowing = manifest();
    shadowing.host_operations = &[Operation {
        name: "save",
        permission: "example-write",
    }];
    assert!(matches!(
        registered(shadowing),
        Err(PluginError::Incompatible)
    ));
}
