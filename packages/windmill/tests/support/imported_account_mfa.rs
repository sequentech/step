// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

use super::{fixture, run};
use std::io::{Seek, Write};
use tempfile::NamedTempFile;
use uuid::Uuid;
use windmill::services::import::import_users::{
    import_users_file, GroupAssignmentPolicy, ImportUsersPrivileges, TrusteePolicy,
};
use windmill::services::task_progress::TaskProgressReporter;

/// Exercise the CSV import, not just the generated SQL. The binary's two
/// global pools are bound to its private fixture DB; no Keycloak users are
/// read or written outside that fixture.
#[test]
fn fresh_tenant_imports_enroll_people_not_existing_machine_accounts() {
    run(async {
        let pool = fixture().await;
        let mut client = pool.get().await.unwrap();
        client.batch_execute(
            "CREATE TABLE realm (id varchar(36) PRIMARY KEY, name text UNIQUE NOT NULL);
             CREATE TABLE user_entity (id varchar(36) PRIMARY KEY, realm_id varchar(36) REFERENCES realm,
                 username text, email text, email_constraint text, email_verified boolean, enabled boolean,
                 first_name text, last_name text, not_before integer, created_timestamp bigint,
                 service_account_client_link varchar(36), UNIQUE(realm_id, username));
             CREATE TABLE keycloak_group (id varchar(36) PRIMARY KEY, name text, realm_id varchar(36));
             CREATE TABLE user_group_membership (group_id varchar(36), user_id varchar(36) REFERENCES user_entity,
                 membership_type text);
             CREATE TABLE user_attribute (id uuid, user_id varchar(36) REFERENCES user_entity, name text, value text);
             CREATE TABLE credential (id uuid, user_id varchar(36) REFERENCES user_entity, type text,
                 user_label text, secret_data text, credential_data text, priority integer, created_date bigint);
             CREATE TABLE required_action_provider (realm_id varchar(36) REFERENCES realm, alias text, enabled boolean,
                 PRIMARY KEY(realm_id, alias));
             CREATE TABLE user_required_action (user_id varchar(36) REFERENCES user_entity, required_action text,
                 PRIMARY KEY(user_id, required_action));"
        ).await.unwrap();

        // One already-enrolled human and one actual Keycloak-linked service
        // identity exist before import. Nothing in the CSV can manufacture a
        // service account or remove either user's credentials/actions.
        let tenant = Uuid::new_v4().to_string();
        let realm = Uuid::new_v4().to_string();
        let other = Uuid::new_v4().to_string();
        client
            .execute(
                "INSERT INTO realm VALUES ($1,$2),($3,'other')",
                &[&realm, &format!("tenant-{tenant}"), &other],
            )
            .await
            .unwrap();
        client.execute("INSERT INTO required_action_provider VALUES ($1,'mfa-method-selector',true),($2,'mfa-method-selector',true),($1,'CONFIGURE_TOTP',true),($2,'CONFIGURE_TOTP',true)",
            &[&realm, &other]).await.unwrap();
        client
            .execute(
                "INSERT INTO keycloak_group VALUES ('s','sbei',$1),('t','trustee',$1)",
                &[&realm],
            )
            .await
            .unwrap();
        client.execute(
            "INSERT INTO user_entity (id,realm_id,username,service_account_client_link) VALUES
             ('enrolled',$1,'already-enrolled',NULL),('machine',$1,'service-account-trustee1','linked-client')",
            &[&realm]).await.unwrap();
        client.batch_execute(
            "INSERT INTO credential (id,user_id,type) VALUES (gen_random_uuid(),'enrolled','otp');
             INSERT INTO user_required_action VALUES ('enrolled','UPDATE_PASSWORD');"
        ).await.unwrap();

        let tx = client.transaction().await.unwrap();
        // The selector where the realm has it on, even with the authenticator
        // app's own set-up on too; that set-up where only it is on; nothing
        // where neither is.
        for (selector_enabled, totp_enabled, csv, count) in [
            (true, true, "username,group_name,trustee,password\nmember,sbei,trustee1,demo-only\ntrustee1,trustee,trustee1,demo-only\nservice-account-lookalike,sbei,,demo-only\n", 3),
            (false, true, "username,group_name,trustee,password\nno-selector,sbei,,demo-only\n", 1),
            (false, false, "username,group_name,trustee,password\nno-enabled-provider,sbei,,demo-only\n", 1),
        ] {
            // A provider enabled only in a different realm must not count.
            for (alias, enabled) in [("mfa-method-selector", selector_enabled), ("CONFIGURE_TOTP", totp_enabled)] {
                pool.get().await.unwrap().execute(
                    "UPDATE required_action_provider SET enabled=$3 WHERE realm_id=$1 AND alias=$2",
                    &[&realm, &alias, &enabled],
                ).await.unwrap();
            }
            let mut csv_file = NamedTempFile::new().unwrap();
            csv_file.write_all(csv.as_bytes()).unwrap();
            csv_file.rewind().unwrap();
            let result = import_users_file(&tx, &csv_file, b',', None, tenant.clone(), true, false, None,
                ImportUsersPrivileges { group_assignment: GroupAssignmentPolicy::AnyGroup, trustee: TrusteePolicy::Allowed, ..Default::default() }, &TaskProgressReporter::disabled()).await.unwrap();
            assert_eq!(result.accepted_count, count);

        }
        let results = tx.query(
            "SELECT u.username, COALESCE(a.required_action,''), COALESCE(c.type,''), u.service_account_client_link IS NOT NULL
             FROM user_entity u LEFT JOIN user_required_action a ON a.user_id=u.id
             LEFT JOIN credential c ON c.user_id=u.id WHERE u.realm_id=$1 ORDER BY u.username",
            &[&realm]).await.unwrap().iter()
            .map(|r| (r.get::<_,String>(0), r.get::<_,String>(1), r.get::<_,String>(2), r.get::<_,bool>(3)))
            .collect::<Vec<_>>();
        let expected = [
            ("already-enrolled", "UPDATE_PASSWORD", "otp", false),
            ("member", "mfa-method-selector", "password", false),
            ("no-enabled-provider", "", "password", false),
            ("no-selector", "CONFIGURE_TOTP", "password", false),
            (
                "service-account-lookalike",
                "mfa-method-selector",
                "password",
                false,
            ),
            ("service-account-trustee1", "", "", true),
            ("trustee1", "mfa-method-selector", "password", false),
        ];
        assert_eq!(
            results,
            expected.map(|(u, a, c, l)| (u.to_owned(), a.to_owned(), c.to_owned(), l))
        );
        tx.rollback().await.unwrap();
    });
}
