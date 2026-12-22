// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| s.to_string()).collect()
}

fn realm_roles() -> BTreeSet<String> {
    set(&["election-event-read", "election-event-write", "tally"])
}

#[test]
fn the_roles_file_is_read_as_the_importer_reads_it() {
    let rows =
        read_group_roles(b"role,permissions\nadmin,tally|election-event-read\nempty,\n").unwrap();
    assert_eq!(
        rows,
        vec![
            GroupRoles {
                group: "admin".into(),
                roles: set(&["election-event-read", "tally"])
            },
            GroupRoles {
                group: "empty".into(),
                roles: set(&[])
            },
        ]
    );
}

#[test]
fn a_listed_group_gets_exactly_its_roles() {
    let wanted = vec![
        GroupRoles {
            group: "admin".into(),
            roles: set(&["election-event-read", "tally"]),
        },
        GroupRoles {
            group: "auditor".into(),
            roles: set(&["election-event-read"]),
        },
    ];
    let current = BTreeMap::from([
        (
            "admin".to_string(),
            set(&["election-event-read", "election-event-write"]),
        ),
        ("unlisted".to_string(), set(&["tally"])),
    ]);
    let preview = role_changes(&wanted, &current, &realm_roles());
    assert!(preview.needs_apply);
    assert!(preview.blockers.is_empty());
    assert_eq!(
        preview.changes,
        json!([
            {"group": "admin", "action": "update", "add": ["tally"], "remove": ["election-event-write"]},
            {"group": "auditor", "action": "create", "add": ["election-event-read"], "remove": []},
        ])
    );
}

#[test]
fn matching_groups_need_nothing() {
    let wanted = vec![GroupRoles {
        group: "admin".into(),
        roles: set(&["tally"]),
    }];
    let current = BTreeMap::from([("admin".to_string(), set(&["tally"]))]);
    let preview = role_changes(&wanted, &current, &realm_roles());
    assert!(!preview.needs_apply);
    assert_eq!(preview.changes[0]["action"], "unchanged");
}

#[test]
fn an_import_never_takes_tenant_reset_away() {
    // The admin group was granted tenant-reset on the receiving tenant; a
    // package exported without it must leave it, or the import would revoke
    // the right to reset itself.
    let wanted = vec![GroupRoles {
        group: "admin".into(),
        roles: set(&["tally"]),
    }];
    let current = BTreeMap::from([("admin".to_string(), set(&["tally", "tenant-reset"]))]);
    let preview = role_changes(&wanted, &current, &realm_roles());
    assert!(!preview.needs_apply);
    assert_eq!(preview.changes[0]["action"], "unchanged");
    assert_eq!(preview.changes[0]["remove"], json!([]));

    let current = BTreeMap::from([(
        "admin".to_string(),
        set(&["election-event-write", "tenant-reset"]),
    )]);
    let preview = role_changes(&wanted, &current, &realm_roles());
    assert_eq!(
        preview.changes[0],
        json!({"group": "admin", "action": "update", "add": ["tally"], "remove": ["election-event-write"]})
    );
}

#[test]
fn only_the_receiver_managed_grants_are_kept_on_import() {
    for group in ["admin", "sbei", "auditor"] {
        assert!(kept_on_import(group, "tenant-reset"));
        assert!(!kept_on_import(group, "tenant-delete"));
        assert!(!kept_on_import(group, "tally"));
        assert!(!kept_on_import(group, APPROVE));
    }
    assert!(kept_on_import("admin", SIGNER));
    assert!(!kept_on_import("sbei", SIGNER));
    assert!(!kept_on_import("admin-light", SIGNER));
    assert!(!kept_on_import("Admin", SIGNER));
}

/// The Protected Actions settings gate's signer role (sequentech/meta#15516).
const SIGNER: &str = "sign-change-signing-rules";
const APPROVE: &str = "sign-approve-configuration";

/// The realm as this release leaves it: the gate's signer role exists.
fn upgraded_realm() -> BTreeSet<String> {
    let mut roles = realm_roles();
    roles.insert(SIGNER.to_string());
    roles.insert(APPROVE.to_string());
    roles
}

/// The roles file of a workbook written before the gate's signer role
/// existed (rc.42): its Permissions matrix has no row for it, so no group
/// lists it, whatever the operator meant.
const OLD_WORKBOOK: &[u8] = b"role,permissions
admin,tally|sign-approve-configuration
sbei,sign-approve-configuration
";

/// A newer workbook's roles file that grants the gate's signer role.
const NEW_WORKBOOK: &[u8] = b"role,permissions
admin,tally|sign-change-signing-rules
";

#[test]
fn an_older_workbook_leaves_the_administrators_rules_signature() {
    let wanted = read_group_roles(OLD_WORKBOOK).unwrap();
    let mut current = members(&[("sbei", &[APPROVE])]);
    current.insert("admin".into(), set(&["tally", APPROVE, SIGNER]));
    let preview = role_changes(&wanted, &current, &upgraded_realm());
    assert!(preview.blockers.is_empty());
    assert!(!preview.needs_apply);
    assert_eq!(
        preview.changes,
        json!([
            {"group": "admin", "action": "unchanged", "add": [], "remove": []},
            {"group": "sbei", "action": "unchanged", "add": [], "remove": []},
        ])
    );
}

#[test]
fn an_import_never_grants_the_rules_signature_it_keeps() {
    // An administrator group without it stays without it, and a new one
    // gets only what the package lists.
    let wanted = read_group_roles(OLD_WORKBOOK).unwrap();
    let current = members(&[("admin", &["tally", APPROVE]), ("sbei", &[APPROVE])]);
    let preview = role_changes(&wanted, &current, &upgraded_realm());
    assert!(!preview.needs_apply);
    assert_eq!(
        preview.changes,
        json!([
            {"group": "admin", "action": "unchanged", "add": [], "remove": []},
            {"group": "sbei", "action": "unchanged", "add": [], "remove": []},
        ])
    );
    let preview = role_changes(&wanted, &BTreeMap::new(), &upgraded_realm());
    assert_eq!(
        preview.changes,
        json!([
            {"group": "admin", "action": "create", "add": [APPROVE, "tally"], "remove": []},
            {"group": "sbei", "action": "create", "add": [APPROVE], "remove": []},
        ])
    );
}

#[test]
fn another_group_loses_the_rules_signature_the_package_omits() {
    let wanted = read_group_roles(OLD_WORKBOOK).unwrap();
    let mut current = members(&[("admin", &["tally", APPROVE])]);
    current.insert("sbei".into(), set(&[APPROVE, SIGNER]));
    let preview = role_changes(&wanted, &current, &upgraded_realm());
    assert!(preview.needs_apply);
    assert_eq!(
        preview.changes[1],
        json!({"group": "sbei", "action": "update", "add": [], "remove": [SIGNER]})
    );
}

#[test]
fn the_administrators_other_omitted_roles_are_still_removed() {
    let wanted = read_group_roles(OLD_WORKBOOK).unwrap();
    let mut current = members(&[("sbei", &[APPROVE])]);
    let held = set(&["tally", APPROVE, "election-event-write", SIGNER]);
    current.insert("admin".into(), held);
    let preview = role_changes(&wanted, &current, &upgraded_realm());
    assert_eq!(
        preview.changes[0],
        json!({"group": "admin", "action": "update", "add": [], "remove": ["election-event-write"]})
    );
}

#[test]
fn preview_and_apply_remove_the_same_roles() {
    // The importer reads a group's roles into a HashSet, the preview into a
    // BTreeSet; both remove exactly what removed_on_import returns.
    let ordered = set(&["tally", "election-event-write", SIGNER, "tenant-reset"]);
    let hashed: std::collections::HashSet<String> = ordered.iter().cloned().collect();
    let listed = set(&["tally"]);
    for (group, expected) in [
        ("admin", vec!["election-event-write"]),
        ("sbei", vec!["election-event-write", SIGNER]),
    ] {
        let previewed = removed_on_import(group, &ordered, |role| listed.contains(role));
        let mut applied = removed_on_import(group, &hashed, |role| listed.contains(role));
        applied.sort();
        assert_eq!(previewed, applied);
        assert_eq!(previewed, expected);
    }
}

#[test]
fn the_kept_grant_is_the_one_the_realm_upgrade_gives() {
    use crate::tasks::migrate_realm_permissions::TEMPLATE_GROUP_GRANTS;
    let granted: Vec<(&str, String)> = TEMPLATE_GROUP_GRANTS
        .iter()
        .flat_map(|(group, roles)| roles.iter().map(move |role| (*group, role.to_string())))
        .filter(|(group, role)| kept_on_import(group, role) && role != "tenant-reset")
        .collect();
    assert_eq!(granted, vec![(RULES_SIGNER_GROUP, SIGNER.to_string())]);
}

#[test]
fn a_catalog_role_the_realm_lacks_is_created_not_refused() {
    // A realm whose permission migration never ran lacks a role this release
    // knows: the import creates it and grants it, instead of refusing.
    let wanted = read_group_roles(NEW_WORKBOOK).unwrap();
    let preview = role_changes(&wanted, &BTreeMap::new(), &realm_roles());
    assert!(preview.blockers.is_empty(), "{:?}", preview.blockers);
    assert!(preview.needs_apply);
    assert_eq!(
        preview.changes,
        json!([
            {"role": SIGNER, "action": format!("will create role {SIGNER}")},
            {"group": "admin", "action": "create", "add": ["sign-change-signing-rules", "tally"], "remove": []},
        ])
    );
    assert_eq!(roles_to_create(&wanted, &realm_roles()), set(&[SIGNER]));
}

#[test]
fn a_catalog_role_the_realm_has_is_not_created() {
    let wanted = vec![GroupRoles {
        group: "admin".into(),
        roles: set(&["tally"]),
    }];
    let current = BTreeMap::from([("admin".to_string(), set(&["tally"]))]);
    let preview = role_changes(&wanted, &current, &realm_roles());
    assert!(roles_to_create(&wanted, &realm_roles()).is_empty());
    assert!(!preview.needs_apply);
    assert!(preview.blockers.is_empty());
    assert_eq!(
        preview.changes,
        json!([{"group": "admin", "action": "unchanged", "add": [], "remove": []}])
    );
}

#[test]
fn an_unknown_role_blocks_before_any_group_changes() {
    // The importer would fail on this row after changing earlier groups; the
    // preview stops the whole section first. A name the release does not
    // know is never created.
    let wanted = vec![GroupRoles {
        group: "admin".into(),
        roles: set(&["tally", "not-a-role", SIGNER]),
    }];
    let preview = role_changes(&wanted, &BTreeMap::new(), &realm_roles());
    assert_eq!(preview.blockers.len(), 1);
    assert!(preview.blockers[0].starts_with(
        "group 'admin' requests roles neither the realm nor this release defines: not-a-role ("
    ));
    assert!(preview.blockers[0].contains("step-cli step migrate-realm-permissions"));
    assert_eq!(roles_to_create(&wanted, &realm_roles()), set(&[SIGNER]));
}

#[test]
fn reserved_names_are_never_catalog_roles() {
    assert!(catalog_role(SIGNER));
    assert!(catalog_role("election-event-read"));
    assert!(!catalog_role("not-a-role"));
    assert!(!catalog_role("admin"));
    assert!(!catalog_role("super-admin-user"));
}

#[test]
fn tenant_settings_compare_only_the_fields_the_importer_applies() {
    let wanted = json!({"displayName": "Commission"});
    let same = tenant_settings_changes(Some("Commission"), None, &wanted);
    assert!(!same.needs_apply);
    let other = tenant_settings_changes(Some("Old"), None, &wanted);
    assert!(other.needs_apply);
    assert_eq!(
        other.changes,
        json!([{"field": "displayName", "action": "update", "from": "Old", "to": "Commission"}])
    );
}

fn members(entries: &[(&str, &[&str])]) -> BTreeMap<String, BTreeSet<String>> {
    entries
        .iter()
        .map(|(user, groups)| (user.to_string(), set(groups)))
        .collect()
}

#[test]
fn existing_administrators_are_left_alone_and_only_absent_ones_created() {
    let csv = b"username,email,first_name,last_name,group_name\nOne,,,,admin\ntwo,,,,admin\n";
    let rows = read_admin_rows(csv).unwrap();
    let existing = members(&[("one", &["admin"])]);
    let preview = admin_changes(&rows, &existing, &set(&["admin"]));
    assert!(preview.needs_apply);
    assert!(preview.blockers.is_empty());
    assert_eq!(preview.changes[0]["action"], "exists");
    assert_eq!(preview.changes[1]["action"], "create");
    assert_eq!(
        String::from_utf8(absent_admin_rows(csv, &existing).unwrap()).unwrap(),
        "username,email,first_name,last_name,group_name\ntwo,,,,admin\n"
    );
    // Converged once both exist in their group.
    let both = members(&[("one", &["admin"]), ("two", &["admin", "other"])]);
    assert!(!admin_changes(&rows, &both, &set(&["admin"])).needs_apply);
}

#[test]
fn an_existing_account_outside_its_group_blocks_instead_of_counting_as_applied() {
    // An earlier import created `one` but did not assign it, or the name
    // belongs to someone else: neither is in place, neither is changed.
    let rows = read_admin_rows(b"username,group_name\none,admin\n").unwrap();
    for groups in [&[][..], &["auditor"][..]] {
        let preview = admin_changes(
            &rows,
            &members(&[("one", groups)]),
            &set(&["admin", "auditor"]),
        );
        assert!(!preview.needs_apply, "never re-created");
        assert_eq!(preview.changes[0]["action"], "conflict");
        assert_eq!(preview.blockers.len(), 1);
        assert!(preview.blockers[0].contains("not in group 'admin'"));
    }
}

#[test]
fn an_administrator_in_an_undefined_group_blocks() {
    let rows = read_admin_rows(b"username,group_name\na,ghost\n").unwrap();
    let preview = admin_changes(&rows, &BTreeMap::new(), &set(&["admin"]));
    assert_eq!(preview.blockers.len(), 1);
    assert!(preview.blockers[0].contains("ghost"));
}

fn native_trustee(name: &str) -> TrusteePublic {
    let keys = protocol_board::TrusteeSecrets::generate()
        .public_keys()
        .unwrap();
    TrusteePublic {
        name: name.into(),
        signing_public_key: keys.signing_public_key,
        share_encryption_public_key: keys.share_encryption_public_key,
    }
}

fn registered(trustee: &TrusteePublic) -> Trustee {
    serde_json::from_value(json!({
        "id": "00000000-0000-4000-8000-000000000001",
        "tenant_id": "00000000-0000-4000-8000-000000000002",
        "name": trustee.name,
        "public_key": trustee.signing_public_key,
        "share_encryption_public_key": trustee.share_encryption_public_key,
    }))
    .unwrap()
}

#[test]
fn trustees_are_registered_once_and_never_rekeyed() {
    let a = native_trustee("a");
    let b = native_trustee("b");
    let fresh = trustee_changes(&[a.clone(), b.clone()], &[]);
    assert!(fresh.needs_apply);
    assert!(fresh.blockers.is_empty(), "{:?}", fresh.blockers);
    let done = trustee_changes(&[a.clone(), b.clone()], &[registered(&a), registered(&b)]);
    assert!(!done.needs_apply);
    // Same name, other keys: a conflict, not an update.
    let other = native_trustee("a");
    let conflict = trustee_changes(&[a], &[registered(&other)]);
    assert_eq!(conflict.changes[0]["action"], "conflict");
    assert_eq!(conflict.blockers.len(), 1);
}

#[test]
fn structurally_valid_but_non_native_keys_block() {
    let fake = TrusteePublic {
        name: "a".into(),
        signing_public_key: "AAAA".into(),
        share_encryption_public_key: "AAAA".into(),
    };
    let preview = trustee_changes(&[fake], &[]);
    assert!(preview.blockers[0].starts_with("trustee public keys are not valid native keys"));
}

#[test]
fn an_imported_event_is_confirmed_with_its_census_and_a_differing_one_blocks() {
    let census = set(&["a", "b", "c"]);
    let absent = event_changes("e1", &EventState::Absent, &census, vec![]);
    assert!(absent.needs_apply);
    assert!(absent.blockers.is_empty());
    let done = event_changes(
        "e1",
        &EventState::Present {
            voters: census.clone(),
        },
        &census,
        vec![],
    );
    assert!(!done.needs_apply);
    assert!(done.blockers.is_empty());
    assert_eq!(done.changes[0]["action"], "exists");
    // Same count, other people: still a difference.
    let swapped = event_changes(
        "e1",
        &EventState::Present {
            voters: set(&["a", "b", "x"]),
        },
        &census,
        vec![],
    );
    assert!(!swapped.needs_apply, "never imported twice");
    assert_eq!(swapped.changes[0]["action"], "census-differs");
    assert!(swapped.blockers[0].contains("1 of the census are not in the event and 1 people"));
    // sequentech/meta#15549: a realm left by a run that stopped part-way is
    // recreated by the Apply, not a blocker.
    let partial = event_changes("e1", &EventState::RealmOnly, &census, vec![]);
    assert!(partial.needs_apply);
    assert!(partial.blockers.is_empty(), "{:?}", partial.blockers);
    assert_eq!(partial.changes[0]["action"], "recreate-realm");
    // The event's own preflight problems block an import that is otherwise due.
    let invalid = event_changes("e1", &EventState::Absent, &census, vec!["bad".into()]);
    assert_eq!(invalid.blockers, vec!["bad"]);
}

fn event_zip(members: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::Write;
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in members {
        out.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        out.write_all(bytes).unwrap();
    }
    out.finish().unwrap().into_inner()
}

#[test]
fn the_census_is_read_as_the_importer_finds_it_and_ambiguity_is_refused() {
    let one = event_zip(&[
        ("export_election_event-e1.json", b"{}"),
        ("export_voters-e1.csv", b"area,username\nx,Ada\nx,bob\n"),
    ]);
    assert_eq!(census_usernames(&one).unwrap(), Ok(set(&["ada", "bob"])));
    // The importer reads a file under export_S3_files/export_voters/ as census
    // too, so with the CSV beside it the census is ambiguous.
    let with_s3 = event_zip(&[
        ("export_voters-e1.csv", b"username\na\n"),
        ("export_S3_files/export_voters/photo.png", b"png"),
    ]);
    assert!(census_usernames(&with_s3).unwrap().is_err());
    let none = event_zip(&[("export_election_event-e1.json", b"{}")]);
    assert_eq!(census_usernames(&none).unwrap(), Ok(set(&[])));
    // The importer reads every member containing the family, any extension.
    let two = event_zip(&[
        ("export_voters-e1.csv", b"username\na\n"),
        ("more_export_voters.tsv", b"username\nb\n"),
    ]);
    let refused = census_usernames(&two).unwrap().unwrap_err();
    assert!(refused.starts_with("the event carries 2 census files"));
    let tsv = event_zip(&[("export_voters-e1.tsv", b"username\na\n")]);
    assert!(census_usernames(&tsv).unwrap().is_err());
    assert_eq!(event_document(&one).unwrap(), b"{}");
}

#[test]
fn a_census_with_a_blank_or_repeated_username_is_refused_before_anything_applies() {
    let repeated = event_zip(&[(
        "export_voters-e1.csv",
        b"area,username\nx,Ada\nx,bob\nx,ada\n",
    )]);
    assert_eq!(
        census_usernames(&repeated).unwrap(),
        Err("census row 4 repeats an earlier username (compared ignoring case)".to_string())
    );
    let blank = event_zip(&[("export_voters-e1.csv", b"area,username\nx,ada\nx,  \n")]);
    assert_eq!(
        census_usernames(&blank).unwrap(),
        Err("census row 3 has no username".to_string())
    );
    // The refusal names the row, never the voter.
    assert!(!census_usernames(&repeated)
        .unwrap()
        .unwrap_err()
        .contains("ada"));
}

#[test]
fn key_ceremony_trustees_must_resolve_to_one_current_or_planned_trustee() {
    let referenced = vec![
        "t1".to_string(),
        "t2".to_string(),
        "t3".to_string(),
        "t1".to_string(),
    ];
    let registered = vec!["t1".to_string(), "t3".to_string(), "t3".to_string()];
    let planned = set(&["t2"]);
    assert_eq!(
        trustee_reference_problems(&referenced, &registered, &planned),
        vec!["the key ceremony names trustee 't3', which 2 registered trustees share"]
    );
    let problems = trustee_reference_problems(&["t9".to_string()], &registered, &planned);
    assert_eq!(
        problems,
        vec!["the key ceremony names trustee 't9', which neither the tenant nor the package registers"]
    );
    // Control: all resolve.
    assert!(
        trustee_reference_problems(&["t1".into(), "t2".into()], &registered, &planned).is_empty()
    );
}

fn tenant() -> Tenant {
    serde_json::from_value(json!({
        "id": "00000000-0000-4000-8000-000000000002",
        "slug": "target-slug",
        "is_active": true,
        "annotations": {"css": "old", "keep": 1},
        "voting_channels": {"online": true},
        "settings": {"configuration_signing": {"policy": "required"}, "i18n": {}},
        "test": 0
    }))
    .unwrap()
}

#[test]
fn the_tenant_record_keeps_its_identity_and_unnamed_keys() {
    let wanted: TenantConfiguration = serde_json::from_value(json!({
        "annotations": {"css": "new"},
        "votingChannels": {"kiosk": true},
        "settings": {"i18n": {"en": {"x": "y"}}}
    }))
    .unwrap();
    let merged = merged_tenant(&tenant(), &wanted);
    assert_eq!(merged.id, tenant().id);
    assert_eq!(merged.slug, "target-slug");
    assert!(merged.is_active);
    assert_eq!(merged.test, Some(0));
    assert_eq!(merged.annotations, Some(json!({"css": "new", "keep": 1})));
    assert_eq!(
        merged.voting_channels,
        Some(json!({"online": true, "kiosk": true}))
    );
    // The signing trust the package does not name stays.
    assert_eq!(
        merged.settings,
        Some(json!({"configuration_signing": {"policy": "required"}, "i18n": {"en": {"x": "y"}}}))
    );
    let preview = tenant_configuration_changes(&tenant(), &wanted);
    assert!(preview.needs_apply);
    assert_eq!(
        preview.changes,
        json!([
            {"field": "annotations", "action": "update", "keys": ["css"]},
            {"field": "voting_channels", "action": "update", "keys": ["kiosk"]},
            {"field": "settings", "action": "update", "keys": ["i18n"]},
        ])
    );
    // Converged once applied.
    assert!(!tenant_configuration_changes(&merged, &wanted).needs_apply);
}

#[test]
fn a_package_may_not_change_the_tenants_signing_trust() {
    // Control: naming an equal value is no change and no blocker.
    let same: TenantConfiguration = serde_json::from_value(json!({
        "settings": {"configuration_signing": {"policy": "required"}}
    }))
    .unwrap();
    assert!(tenant_configuration_changes(&tenant(), &same)
        .blockers
        .is_empty());
    let other: TenantConfiguration = serde_json::from_value(json!({
        "settings": {"configuration_signing": {"policy": "optional"}}
    }))
    .unwrap();
    let preview = tenant_configuration_changes(&tenant(), &other);
    assert_eq!(preview.blockers.len(), 1);
    assert!(preview.blockers[0].contains("configuration_signing"));
    // The locked write keeps the installed trust even if it changed after the
    // preview, and never adds one the tenant does not have.
    let merged = merged_tenant(&tenant(), &other);
    assert_eq!(
        merged.settings.unwrap()["configuration_signing"],
        json!({"policy": "required"})
    );
    let mut untrusting = tenant();
    untrusting.settings = Some(json!({"i18n": {}}));
    let merged = merged_tenant(&untrusting, &other);
    assert_eq!(merged.settings, Some(json!({"i18n": {}})));
}

#[test]
fn administrator_files_carry_only_the_producers_columns() {
    let csv = b"username,email,group_name,password,hashed_password\na,,admin,secret,h\n";
    assert_eq!(
        admin_column_problems(csv).unwrap(),
        vec![
            "the administrators file carries column 'password', which a package may not set",
            "the administrators file carries column 'hashed_password', which a package may not set",
        ]
    );
    // Do not silently strip credentials and make an altered request: reject
    // the whole invalid roster before it can be staged for import.
    assert!(absent_admin_rows(csv, &BTreeMap::new()).is_err());
    assert!(admin_column_problems(b"username,group_name\na,admin\n")
        .unwrap()
        .is_empty());
}

#[test]
fn blank_or_repeated_trustee_names_block() {
    let a = native_trustee("a");
    let mut blank = native_trustee("x");
    blank.name = " ".into();
    let preview = trustee_changes(&[a.clone(), a.clone(), blank], &[]);
    assert!(preview
        .blockers
        .contains(&"trustee 'a' appears more than once in the package".to_string()));
    assert!(preview
        .blockers
        .contains(&"a trustee in the package has no name".to_string()));
}

#[test]
fn a_format_1_package_already_imported_is_admitted_only_into_this_applications_event() {
    use sequent_core::election_config::manifest::ManifestFormat::V1;
    use sequent_core::election_config::package_verify::{already_imported, Freshness};
    let derived = "00000000-0000-4000-8000-0000000000e1";
    assert_eq!(admission_problem(None, derived, V1, 1, false), None);
    assert_eq!(
        admission_problem(Some((Ok(Freshness::New), "other")), derived, V1, 2, false),
        None
    );
    // Resuming: this application imported it, into its own event (format 1, unchanged).
    assert_eq!(
        admission_problem(
            Some((Ok(Freshness::AlreadyImported), derived)),
            derived,
            V1,
            2,
            false
        ),
        None
    );
    // Imported standalone, into another event: the event section would be
    // refused after the tenant sections had changed.
    let elsewhere = admission_problem(
        Some((Ok(Freshness::AlreadyImported), "e-standalone")),
        derived,
        V1,
        2,
        false,
    )
    .unwrap();
    assert!(elsewhere.contains("already imported into event e-standalone"));
    let older =
        admission_problem(Some((Err(already_imported(3)), "e")), derived, V1, 3, false).unwrap();
    assert!(older.starts_with("manifest.configuration.revision: revision 3"));
}

#[test]
fn a_format_2_package_is_imported_exactly_once() {
    use sequent_core::election_config::manifest::ManifestFormat::V2;
    use sequent_core::election_config::package_verify::Freshness;
    let derived = "00000000-0000-4000-8000-0000000000e2";
    // Never imported, or a newer revision: admitted.
    assert_eq!(admission_problem(None, derived, V2, 1, false), None);
    assert_eq!(
        admission_problem(Some((Ok(Freshness::New), derived)), derived, V2, 2, false),
        None
    );
    // The same package again: refused into its OWN event (no idempotent replay)...
    let same = admission_problem(
        Some((Ok(Freshness::AlreadyImported), derived)),
        derived,
        V2,
        2,
        false,
    )
    .unwrap();
    assert!(
        same.starts_with(
            "manifest.configuration.revision: revision 2 of this configuration is already imported"
        ),
        "{same}"
    );
    assert!(
        same.contains("a format-2 package is imported exactly once"),
        "{same}"
    );
    // Only THIS invocation's own successful event import lets its convergence
    // re-preview pass; the same package into another event never does.
    assert_eq!(
        admission_problem(
            Some((Ok(Freshness::AlreadyImported), derived)),
            derived,
            V2,
            2,
            true
        ),
        None
    );
    assert!(admission_problem(
        Some((Ok(Freshness::AlreadyImported), "e-other")),
        derived,
        V2,
        2,
        true
    )
    .is_some());
    // ...and into any other event.
    let other = admission_problem(
        Some((Ok(Freshness::AlreadyImported), "e-other")),
        derived,
        V2,
        2,
        false,
    )
    .unwrap();
    assert!(
        other.contains("is already imported (into event e-other)"),
        "{other}"
    );
    // A rollback (another package, older revision) stays its own refusal.
    let rollback = sequent_core::election_config::problem::Problem::error(
        sequent_core::election_config::problem::Code::Rollback,
        "manifest.configuration.revision",
        "revision 1 is not newer than revision 2, the last one imported",
    );
    let refused = admission_problem(Some((Err(rollback), derived)), derived, V2, 1, false).unwrap();
    assert!(
        refused.contains("is not newer than revision 2"),
        "{refused}"
    );
    assert!(!refused.contains("already imported"), "{refused}");
}

#[test]
fn messaging_configuration_without_its_permission_blocks() {
    use crate::services::messaging::config::MessagingConfigPermission;
    assert!(
        messaging_problem(true, &MessagingConfigPermission::NOT_PERMITTED)
            .unwrap()
            .contains("messaging-config-write")
    );
    assert_eq!(
        messaging_problem(true, &MessagingConfigPermission::PERMITTED),
        None
    );
    assert_eq!(
        messaging_problem(false, &MessagingConfigPermission::NOT_PERMITTED),
        None
    );
}

#[test]
fn realm_only_messaging_channels_need_the_permission_when_the_import_publishes_them() {
    use serde_json::json;
    let realm = |published: &str| json!({"attributes": {"sequent.messaging": published}});
    let election = "33333333-3333-4333-8333-333333333333".to_string();
    let publishable = format!(
        r#"{{"version":1,"channels":[],"election_labels":{{}},"election_channels":{{"{election}":[]}}}}"#
    );
    let config = json!({"version": 1, "channels": []});
    assert!(carries_messaging(
        None,
        Some(&realm(&publishable)),
        std::slice::from_ref(&election)
    ));
    assert!(carries_messaging(Some(&config), None, &[]));
    // Channels the import would only note as not imported don't need it.
    assert!(!carries_messaging(None, Some(&realm(&publishable)), &[]));
    assert!(!carries_messaging(None, Some(&realm("not json")), &[]));
    assert!(!carries_messaging(None, Some(&realm(" ")), &[]));
    assert!(!carries_messaging(
        None,
        Some(&json!({"attributes": {}})),
        &[]
    ));
    assert!(!carries_messaging(None, None, &[]));
}

#[test]
fn a_file_never_decides_the_tenants_configuration_signing() {
    let installed = json!({"configuration_signing": {"policy": "required"}, "i18n": {}});
    // A file naming another policy gets the installed one back.
    assert_eq!(
        keep_reserved_settings(
            Some(json!({"configuration_signing": {"policy": "optional"}, "theme": "dark"})),
            Some(&installed)
        ),
        Some(json!({"configuration_signing": {"policy": "required"}, "theme": "dark"}))
    );
    // A file without it, or without settings at all, does not remove it.
    assert_eq!(
        keep_reserved_settings(Some(json!({"theme": "dark"})), Some(&installed)),
        Some(json!({"configuration_signing": {"policy": "required"}, "theme": "dark"}))
    );
    assert_eq!(
        keep_reserved_settings(None, Some(&installed)),
        Some(json!({"configuration_signing": {"policy": "required"}}))
    );
    assert_eq!(
        keep_reserved_settings(Some(Value::Null), Some(&installed)),
        Some(json!({"configuration_signing": {"policy": "required"}}))
    );
    // Where none is installed, a file can't add one.
    assert_eq!(
        keep_reserved_settings(
            Some(json!({"configuration_signing": {"policy": "optional"}, "theme": "dark"})),
            Some(&json!({"i18n": {}}))
        ),
        Some(json!({"theme": "dark"}))
    );
    assert_eq!(keep_reserved_settings(None, None), None);
    assert_eq!(
        keep_reserved_settings(Some(json!({"theme": "dark"})), None),
        Some(json!({"theme": "dark"}))
    );
}

#[test]
fn admin_roster_supported_attributes_survive_and_secrets_are_rejected() {
    let csv = b"username,group_name,permission_labels,trustee,title,sequent.read-only.mobile-number\nnew,admin,area-a|area-b,native-trustee,Officer,+123456\n";
    assert!(admin_column_problems(csv).unwrap().is_empty());
    let rows = read_admin_rows(csv).unwrap();
    assert_eq!(rows[0].fields["title"], "Officer");
    assert_eq!(absent_admin_rows(csv, &BTreeMap::new()).unwrap(), csv);
    for column in ["password", "hashed_password", "private_key", "unknown"] {
        let csv = format!("username,group_name,{column}\na,admin,\n");
        assert!(!admin_column_problems(csv.as_bytes()).unwrap().is_empty());
    }
}

#[test]
fn admin_roster_existing_attributes_and_privileges_are_checked() {
    use super::super::import_users::{
        GroupAssignmentPolicy, ImportUsersPrivileges, PermissionLabelPolicy, TrusteePolicy,
    };
    let rows = read_admin_rows(b"username,group_name,permission_labels,trustee,title\none,admin,label-a,native-trustee,Officer\n").unwrap();
    let denied = ImportUsersPrivileges::default();
    let allowed = ImportUsersPrivileges {
        group_assignment: GroupAssignmentPolicy::AnyGroup,
        permission_labels: PermissionLabelPolicy::Allowed,
        trustee: TrusteePolicy::Allowed,
    };
    assert!(
        !admin_detail_problems(&rows, &BTreeMap::new(), &BTreeSet::new(), &denied, false)
            .is_empty()
    );
    assert!(admin_detail_problems(
        &rows,
        &BTreeMap::new(),
        &set(&["native-trustee"]),
        &allowed,
        false
    )
    .is_empty());
    let mut current = BTreeMap::from([(
        "one".to_string(),
        ExistingAdmin {
            service_account: false,
            fields: BTreeMap::from([
                ("permission_labels".into(), set(&["label-a"])),
                ("trustee".into(), set(&["native-trustee"])),
                ("title".into(), set(&["Officer"])),
            ]),
        },
    )]);
    assert!(
        admin_detail_problems(&rows, &current, &set(&["native-trustee"]), &allowed, false)
            .is_empty()
    );
    current
        .get_mut("one")
        .unwrap()
        .fields
        .insert("title".into(), set(&["Different"]));
    let problems =
        admin_detail_problems(&rows, &current, &set(&["native-trustee"]), &allowed, false);
    assert!(problems.iter().any(|p| p.contains("title")));
    assert!(!problems.iter().any(|p| p.contains("Different")));
}

#[test]
fn a_new_administrators_trustee_needs_trustee_write() {
    use super::super::import_users::{
        GroupAssignmentPolicy, ImportUsersPrivileges, PermissionLabelPolicy, TrusteePolicy,
    };
    let rows =
        read_admin_rows(b"username,group_name,trustee\nOne,trustee,native-trustee\n").unwrap();
    let registered = set(&["native-trustee"]);
    let all_but_trustee = ImportUsersPrivileges {
        group_assignment: GroupAssignmentPolicy::AnyGroup,
        permission_labels: PermissionLabelPolicy::Allowed,
        trustee: TrusteePolicy::Forbidden,
    };
    assert_eq!(
        admin_detail_problems(&rows, &BTreeMap::new(), &registered, &all_but_trustee, true),
        ["administrator 'One' trustee requires trustee-write"]
    );
    let allowed = ImportUsersPrivileges {
        trustee: TrusteePolicy::Allowed,
        ..all_but_trustee
    };
    assert!(admin_detail_problems(&rows, &BTreeMap::new(), &registered, &allowed, true).is_empty());
    // The package leaves an existing administrator's trustee as it is.
    let current = BTreeMap::from([(
        "one".to_string(),
        ExistingAdmin {
            fields: BTreeMap::from([("trustee".into(), set(&["native-trustee"]))]),
            ..Default::default()
        },
    )]);
    assert!(admin_detail_problems(&rows, &current, &registered, &all_but_trustee, true).is_empty());
}

#[test]
fn admin_roster_account_flags_are_typed_and_existing_values_must_match() {
    use super::super::import_users::{
        GroupAssignmentPolicy, ImportUsersPrivileges, PermissionLabelPolicy,
    };
    let csv = b"username,group_name,enabled,email_verified\nOne,admin,TRUE,false\n";
    let rows = read_admin_rows(csv).unwrap();
    assert_eq!(rows[0].fields["enabled"], "true");
    assert_eq!(rows[0].fields["email_verified"], "false");
    let privileges = ImportUsersPrivileges {
        group_assignment: GroupAssignmentPolicy::AnyGroup,
        permission_labels: PermissionLabelPolicy::Allowed,
        ..Default::default()
    };
    let mut current = BTreeMap::from([(
        "one".into(),
        ExistingAdmin {
            service_account: false,
            fields: BTreeMap::from([
                ("enabled".into(), set(&["true"])),
                ("email_verified".into(), set(&["false"])),
            ]),
        },
    )]);
    assert!(
        admin_detail_problems(&rows, &current, &BTreeSet::new(), &privileges, false).is_empty()
    );
    current.get_mut("one").unwrap().service_account = true;
    assert!(
        !admin_detail_problems(&rows, &current, &BTreeSet::new(), &privileges, false).is_empty()
    );
    for csv in [
        "username,group_name,enabled\na,admin,yes\n",
        "username,group_name,email_verified\na,admin,\n",
        "username,group_name\na,admin\nA,admin\n",
        "username,group_name,group_name\na,admin,admin\n",
        "username,group_name,permission_labels\na,admin,a||b\n",
    ] {
        assert!(read_admin_rows(csv.as_bytes()).is_err(), "{csv}");
    }
}

#[test]
fn admin_roster_permission_labels_are_reconciled_not_blocked() {
    use super::super::import_users::{
        GroupAssignmentPolicy, ImportUsersPrivileges, PermissionLabelPolicy,
    };
    let rows =
        read_admin_rows(b"username,group_name,permission_labels\nadmin,admin,area-a|area-b\n")
            .unwrap();
    let current = BTreeMap::from([("admin".into(), ExistingAdmin::default())]);
    let allowed = ImportUsersPrivileges {
        group_assignment: GroupAssignmentPolicy::AnyGroup,
        permission_labels: PermissionLabelPolicy::Allowed,
        ..Default::default()
    };
    assert!(admin_detail_problems(&rows, &current, &BTreeSet::new(), &allowed, false).is_empty());
}

#[test]
fn admin_label_reconciliation_is_exact_idempotent_and_privileged() {
    use super::super::import_users::{
        GroupAssignmentPolicy, ImportUsersPrivileges, PermissionLabelPolicy,
    };
    let allowed = ImportUsersPrivileges {
        group_assignment: GroupAssignmentPolicy::AnyGroup,
        permission_labels: PermissionLabelPolicy::Allowed,
        ..Default::default()
    };
    let denied = ImportUsersPrivileges {
        permission_labels: PermissionLabelPolicy::Forbidden,
        ..allowed
    };
    let current = BTreeMap::from([(
        "admin".into(),
        ExistingAdmin {
            fields: BTreeMap::from([("permission_labels".into(), set(&["old", "keep"]))]),
            ..Default::default()
        },
    )]);
    let rows =
        read_admin_rows(b"username,group_name,permission_labels\nAdmin,admin,new|keep\n").unwrap();
    assert_eq!(
        admin_permission_label_updates(&rows, &current)["admin"],
        set(&["keep", "new"])
    );
    assert!(!admin_detail_problems(&rows, &current, &BTreeSet::new(), &denied, false).is_empty());
    let mut preview = admin_changes(
        &rows,
        &BTreeMap::from([("admin".into(), set(&["admin"]))]),
        &set(&["admin"]),
    );
    preview_admin_permission_labels(&mut preview, &rows, &current);
    assert!(preview.needs_apply);
    assert_eq!(preview.changes[0]["action"], "update-permission-labels");
    let same =
        read_admin_rows(b"username,group_name,permission_labels\nadmin,admin,keep|old\n").unwrap();
    assert!(admin_permission_label_updates(&same, &current).is_empty());
    let omitted = read_admin_rows(b"username,group_name\nadmin,admin\n").unwrap();
    assert!(admin_permission_label_updates(&omitted, &current).is_empty());
    let clear = read_admin_rows(b"username,group_name,permission_labels\nadmin,admin,\n").unwrap();
    assert!(admin_permission_label_updates(&clear, &current)["admin"].is_empty());
    assert!(!admin_detail_problems(&clear, &current, &BTreeSet::new(), &denied, false).is_empty());
    assert!(admin_detail_problems(&clear, &current, &BTreeSet::new(), &allowed, false).is_empty());
    let mut service = current.clone();
    service.get_mut("admin").unwrap().service_account = true;
    assert!(!admin_detail_problems(&rows, &service, &BTreeSet::new(), &allowed, false).is_empty());
    let mut conflict = admin_changes(
        &rows,
        &BTreeMap::from([("admin".into(), set(&["other"]))]),
        &set(&["admin"]),
    );
    preview_admin_permission_labels(&mut conflict, &rows, &current);
    assert!(!conflict.blockers.is_empty());
    assert_eq!(conflict.changes[0]["action"], "conflict");
    let changed =
        read_admin_rows(b"username,group_name,permission_labels,title\nadmin,admin,new,Changed\n")
            .unwrap();
    assert!(
        admin_detail_problems(&changed, &current, &BTreeSet::new(), &allowed, false)
            .iter()
            .any(|p| p.contains("title"))
    );
}

#[test]
fn verified_existing_admin_email_is_advisory_and_other_conflicts_still_block() {
    use super::super::import_users::{
        GroupAssignmentPolicy, ImportUsersPrivileges, PermissionLabelPolicy,
    };
    let allowed = ImportUsersPrivileges {
        group_assignment: GroupAssignmentPolicy::AnyGroup,
        permission_labels: PermissionLabelPolicy::Allowed,
        ..Default::default()
    };
    let rows = read_admin_rows(b"username,group_name,email,email_verified,enabled\nAdmin,admin,new@example.test,true,true\n").unwrap();
    let members = BTreeMap::from([("admin".into(), set(&["admin"]))]);
    let mut current = BTreeMap::from([(
        "admin".into(),
        ExistingAdmin {
            fields: BTreeMap::from([
                ("email".into(), set(&["old@example.test"])),
                ("email_verified".into(), set(&["false"])),
                ("enabled".into(), set(&["true"])),
            ]),
            ..Default::default()
        },
    )]);
    let before = current["admin"].fields.clone();
    let updates = admin_profile_updates(&rows, &current, true);
    assert_eq!(
        updates["admin"],
        AdminProfileUpdate {
            email: Some("new@example.test".into()),
            email_verified: Some(true),
            first_name: None,
            last_name: None,
        }
    );
    let mut preview = admin_changes(&rows, &members, &set(&["admin"]));
    preview_admin_profile(&mut preview, &updates);
    assert!(preview.needs_apply);
    assert_eq!(preview.changes[0]["action"], "update-email");
    assert_eq!(preview.changes[0]["warnings"].as_array().unwrap().len(), 2);
    assert_eq!(current["admin"].fields, before);
    assert!(admin_detail_problems(&rows, &current, &BTreeSet::new(), &allowed, true).is_empty());
    assert_eq!(
        admin_detail_problems(&rows, &current, &BTreeSet::new(), &allowed, false).len(),
        2
    );
    assert!(admin_profile_updates(&rows, &current, false).is_empty());

    current
        .get_mut("admin")
        .unwrap()
        .fields
        .insert("enabled".into(), set(&["false"]));
    let blocked = admin_detail_problems(&rows, &current, &BTreeSet::new(), &allowed, true);
    assert_eq!(blocked.len(), 1);
    assert!(blocked[0].contains("'enabled'"));
    current.get_mut("admin").unwrap().service_account = true;
    assert!(admin_profile_updates(&rows, &current, true).is_empty());
}

#[test]
fn changing_email_without_explicit_flag_never_carries_verification_forward() {
    let rows =
        read_admin_rows(b"username,group_name,email\nadmin,admin,new@example.test\n").unwrap();
    let current = BTreeMap::from([(
        "admin".into(),
        ExistingAdmin {
            fields: BTreeMap::from([
                ("email".into(), set(&["old@example.test"])),
                ("email_verified".into(), set(&["true"])),
            ]),
            ..Default::default()
        },
    )]);
    assert_eq!(
        admin_profile_updates(&rows, &current, true)["admin"].email_verified,
        Some(false)
    );
    assert!(admin_profile_updates(&rows, &BTreeMap::new(), true).is_empty());
}

#[test]
fn blank_or_equivalent_admin_email_preserves_verification_and_requires_a_real_address() {
    let current = BTreeMap::from([(
        "alice".into(),
        ExistingAdmin {
            fields: BTreeMap::from([
                ("email".into(), set(&["  ALICE@example.test "])),
                ("email_verified".into(), set(&["true"])),
            ]),
            ..Default::default()
        },
    )]);
    for csv in [
        "username,group_name,email\nalice,admin,\n",
        "username,group_name,email\nalice,admin,   \n",
        "username,group_name,email\nalice,admin,  ALICE@EXAMPLE.TEST \n",
    ] {
        assert!(
            admin_profile_updates(&read_admin_rows(csv.as_bytes()).unwrap(), &current, true)
                .is_empty()
        );
    }
    let same_address_explicit_flag = read_admin_rows(
        b"username,group_name,email,email_verified\nalice,admin,Alice@example.test,false\n",
    )
    .unwrap();
    assert_eq!(
        admin_profile_updates(&same_address_explicit_flag, &current, true)["alice"],
        AdminProfileUpdate {
            email: None,
            email_verified: Some(false),
            first_name: None,
            last_name: None,
        }
    );
    assert!(read_admin_rows(b"username,group_name,email\nalice,admin,not-an-email\n").is_err());
}

#[test]
fn signature_does_not_authorize_existing_user_email_by_itself_even_for_default_group() {
    use super::super::import_users::{
        GroupAssignmentPolicy, ImportUsersPrivileges, PermissionLabelPolicy,
    };
    let rows = read_admin_rows(
        b"username,group_name,email,email_verified\nalice,voter,new@example.test,true\n",
    )
    .unwrap();
    let current = BTreeMap::from([(
        "alice".into(),
        ExistingAdmin {
            fields: BTreeMap::from([
                ("email".into(), set(&["old@example.test"])),
                ("email_verified".into(), set(&["false"])),
            ]),
            ..Default::default()
        },
    )]);
    let denied = ImportUsersPrivileges {
        group_assignment: GroupAssignmentPolicy::DefaultGroupOnly,
        permission_labels: PermissionLabelPolicy::Forbidden,
        ..Default::default()
    };
    assert!(!profile_write_stamped(&denied));
    assert_eq!(
        admin_detail_problems(&rows, &current, &BTreeSet::new(), &denied, true).len(),
        2
    );
    let allowed = ImportUsersPrivileges {
        group_assignment: GroupAssignmentPolicy::AnyGroup,
        permission_labels: PermissionLabelPolicy::Forbidden,
        ..Default::default()
    };
    assert!(profile_write_stamped(&allowed));
    assert!(admin_detail_problems(&rows, &current, &BTreeSet::new(), &allowed, true).is_empty());
}

#[test]
fn verified_admin_names_are_advisory_only_and_blank_or_equivalent_values_are_unchanged() {
    use super::super::import_users::{
        GroupAssignmentPolicy, ImportUsersPrivileges, PermissionLabelPolicy,
    };
    let allowed = ImportUsersPrivileges {
        group_assignment: GroupAssignmentPolicy::AnyGroup,
        permission_labels: PermissionLabelPolicy::Allowed,
        ..Default::default()
    };
    let restricted = ImportUsersPrivileges {
        group_assignment: GroupAssignmentPolicy::DefaultGroupOnly,
        permission_labels: PermissionLabelPolicy::Forbidden,
        ..Default::default()
    };
    assert!(profile_write_stamped(&allowed));
    assert!(!profile_write_stamped(&restricted));
    let members = BTreeMap::from([("admin".into(), set(&["admin"]))]);
    let groups = set(&["admin", "voter"]);
    let mut current = BTreeMap::from([(
        "admin".into(),
        ExistingAdmin {
            fields: BTreeMap::from([
                ("first_name".into(), set(&["Old"])),
                ("last_name".into(), set(&["Same"])),
                ("enabled".into(), set(&["true"])),
            ]),
            ..Default::default()
        },
    )]);
    let before = current["admin"].fields.clone();
    let changed =
        read_admin_rows(b"username,group_name,first_name,last_name\nAdmin,admin, New ,Person\n")
            .unwrap();
    let updates = admin_profile_updates(&changed, &current, true);
    assert_eq!(
        updates["admin"],
        AdminProfileUpdate {
            email: None,
            email_verified: None,
            first_name: Some("New".into()),
            last_name: Some("Person".into()),
        }
    );
    let mut preview = admin_changes(&changed, &members, &groups);
    preview_admin_profile(&mut preview, &updates);
    assert!(preview.needs_apply);
    assert_eq!(preview.changes[0]["action"], "update-profile");
    let warnings = preview.changes[0]["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 2);
    assert!(warnings[0].as_str().unwrap().contains("first name"));
    assert!(warnings[1].as_str().unwrap().contains("last name"));
    assert!(!preview.changes.to_string().contains("Person"));
    assert_eq!(current["admin"].fields, before);
    assert!(admin_detail_problems(&changed, &current, &BTreeSet::new(), &allowed, true).is_empty());
    assert_eq!(
        admin_detail_problems(&changed, &current, &BTreeSet::new(), &allowed, false).len(),
        2
    );
    assert!(admin_profile_updates(&changed, &current, false).is_empty());

    let voter = read_admin_rows(b"username,group_name,last_name\nAdmin,voter,Person\n").unwrap();
    let unauthorized = admin_detail_problems(&voter, &current, &BTreeSet::new(), &restricted, true);
    assert_eq!(unauthorized.len(), 1, "voter-only stamp may not rename");
    assert!(unauthorized[0].contains("'last_name'"));
    let mut wrong_group_preview = admin_changes(&voter, &members, &groups);
    preview_admin_profile(
        &mut wrong_group_preview,
        &admin_profile_updates(&voter, &current, true),
    );
    assert!(!wrong_group_preview.blockers.is_empty());
    assert!(wrong_group_preview.changes[0].get("warnings").is_none());

    for csv in [
        "username,group_name,first_name,last_name\nAdmin,admin, ,  Same  \n",
        "username,group_name\nAdmin,admin\n",
    ] {
        let noop = read_admin_rows(csv.as_bytes()).unwrap();
        assert!(admin_profile_updates(&noop, &current, true).is_empty());
        assert!(
            admin_detail_problems(&noop, &current, &BTreeSet::new(), &allowed, true).is_empty()
        );
    }
    let one_name =
        read_admin_rows(b"username,group_name,first_name,last_name\nAdmin,admin,New, \n").unwrap();
    assert_eq!(
        admin_profile_updates(&one_name, &current, true)["admin"].last_name,
        None
    );
    let sensitive =
        read_admin_rows(b"username,group_name,first_name,enabled\nAdmin,admin,New,false\n")
            .unwrap();
    let blocked = admin_detail_problems(&sensitive, &current, &BTreeSet::new(), &allowed, true);
    assert_eq!(blocked.len(), 1);
    assert!(blocked[0].contains("'enabled'"));

    current.get_mut("admin").unwrap().service_account = true;
    assert!(admin_profile_updates(&changed, &current, true).is_empty());
}

#[test]
fn trustee_assignment_diagnostics_distinguish_new_unassigned_and_different_users() {
    use super::super::import_users::{GroupAssignmentPolicy, ImportUsersPrivileges, TrusteePolicy};
    let rows = [AdminRow {
        username: "trustee1".into(),
        group: "trustee".into(),
        fields: BTreeMap::from([("trustee".into(), "trustee1".into())]),
    }];
    let allowed = ImportUsersPrivileges {
        group_assignment: GroupAssignmentPolicy::AnyGroup,
        trustee: TrusteePolicy::Allowed,
        ..Default::default()
    };
    let trustees = set(&["trustee1"]);

    assert!(admin_detail_problems(&rows, &BTreeMap::new(), &trustees, &allowed, true).is_empty());
    for verified in [false, true] {
        let mut current = BTreeMap::from([("trustee1".into(), ExistingAdmin::default())]);
        for values in [None, Some(BTreeSet::new()), Some(set(&[""]))] {
            if let Some(values) = values {
                current
                    .get_mut("trustee1")
                    .unwrap()
                    .fields
                    .insert("trustee".into(), values);
            }
            let problems = admin_detail_problems(&rows, &current, &trustees, &allowed, verified);
            assert_eq!(problems.len(), 1);
            assert!(problems[0].contains("without an assigned trustee"));
            assert!(problems[0].contains("Acted trustee"));
        }

        current
            .get_mut("trustee1")
            .unwrap()
            .fields
            .insert("trustee".into(), set(&["trustee2"]));
        let problems = admin_detail_problems(&rows, &current, &trustees, &allowed, verified);
        assert_eq!(problems.len(), 1);
        assert!(problems[0].contains("will not replace it"));

        current
            .get_mut("trustee1")
            .unwrap()
            .fields
            .insert("trustee".into(), set(&["trustee1"]));
        assert!(admin_detail_problems(&rows, &current, &trustees, &allowed, verified).is_empty());
    }
}

#[test]
fn sbei_members_act_only_for_a_registered_trustee_and_keep_their_assignment() {
    use super::super::import_users::{GroupAssignmentPolicy, ImportUsersPrivileges, TrusteePolicy};
    let members = ["sbei-bangkok-3", "sbei-tokyo-3"];
    let rows = members.map(|username| AdminRow {
        username: username.into(),
        group: "sbei".into(),
        fields: BTreeMap::from([("trustee".into(), "trustee3".into())]),
    });
    let allowed = ImportUsersPrivileges {
        group_assignment: GroupAssignmentPolicy::AnyGroup,
        trustee: TrusteePolicy::Allowed,
        ..Default::default()
    };
    let registered = set(&["trustee1", "trustee3"]);
    assert!(admin_detail_problems(&rows, &BTreeMap::new(), &registered, &allowed, true).is_empty());

    let problems =
        admin_detail_problems(&rows, &BTreeMap::new(), &set(&["trustee1"]), &allowed, true);
    assert_eq!(problems.len(), 2);
    for (problem, member) in problems.iter().zip(members) {
        assert!(problem.contains(member) && problem.contains("unregistered trustee"));
    }

    let assigned = ExistingAdmin {
        fields: BTreeMap::from([("trustee".into(), set(&["trustee3"]))]),
        ..Default::default()
    };
    let current = members
        .map(|username| (username.to_owned(), assigned.clone()))
        .into();
    assert!(admin_detail_problems(&rows, &current, &registered, &allowed, true).is_empty());

    let current = BTreeMap::from([(members[0].into(), ExistingAdmin::default())]);
    let problems = admin_detail_problems(&rows, &current, &registered, &allowed, true);
    assert_eq!(problems.len(), 1);
    assert!(
        problems[0].contains(members[0]) && problems[0].contains("without an assigned trustee")
    );
}

/// Trustees deselected (the Settings default): the live registry is the only
/// authority for an administrator's trustee link, and the deselected
/// member's names never satisfy one. Every other roster check is unchanged.
#[test]
fn skipped_trustees_check_admin_links_against_live_registered_trustees_only() {
    use super::super::import_users::{
        GroupAssignmentPolicy, ImportUsersPrivileges, PermissionLabelPolicy, TrusteePolicy,
    };
    let allowed = ImportUsersPrivileges {
        group_assignment: GroupAssignmentPolicy::AnyGroup,
        permission_labels: PermissionLabelPolicy::Allowed,
        trustee: TrusteePolicy::Allowed,
    };
    let restricted = ImportUsersPrivileges::default();
    // The deselected member proposes the genuine trustee and a new one.
    let proposed = set(&["trustee3", "trustee9"]);
    let live = || vec![Some("trustee3".to_owned()), None];
    let skipped = admin_trustee_authority(live(), &proposed, false);
    assert_eq!(skipped, set(&["trustee3"]));
    // Control: imported in the same run, the package's names are planned.
    assert_eq!(
        admin_trustee_authority(live(), &proposed, true),
        set(&["trustee3", "trustee9"])
    );

    // An existing SBEI member with the same genuine link: an unrelated,
    // permitted profile update previews without a blocker.
    let rows = read_admin_rows(
        b"username,group_name,trustee,email\nsbei-tokyo-3,sbei,trustee3,new@example.invalid\n",
    )
    .unwrap();
    let current = BTreeMap::from([(
        "sbei-tokyo-3".to_owned(),
        ExistingAdmin {
            fields: BTreeMap::from([
                ("trustee".into(), set(&["trustee3"])),
                ("email".into(), set(&["old@example.invalid"])),
            ]),
            ..Default::default()
        },
    )]);
    assert!(admin_detail_problems(&rows, &current, &skipped, &allowed, true).is_empty());
    let updates = admin_profile_updates(&rows, &current, true);
    assert_eq!(
        updates["sbei-tokyo-3"].email.as_deref(),
        Some("new@example.invalid")
    );
    // The link itself is still immutable: a different live link blocks.
    let mut relinked = current.clone();
    relinked
        .get_mut("sbei-tokyo-3")
        .unwrap()
        .fields
        .insert("trustee".into(), set(&["trustee1"]));
    let problems = admin_detail_problems(&rows, &relinked, &skipped, &allowed, true);
    assert_eq!(problems.len(), 1);
    assert!(problems[0].contains("will not replace it"));
    // And the unrelated update still needs its own authorization.
    assert!(!admin_detail_problems(&rows, &current, &skipped, &allowed, false).is_empty());

    // A new administrator bound to the live trustee goes through the
    // original safeguards: allowed with the scoped grant, refused without.
    let new = read_admin_rows(b"username,group_name,trustee\nsbei-lima-3,sbei,trustee3\n").unwrap();
    assert!(admin_detail_problems(&new, &BTreeMap::new(), &skipped, &allowed, true).is_empty());
    let problems = admin_detail_problems(&new, &BTreeMap::new(), &skipped, &restricted, true);
    assert_eq!(problems.len(), 2);
    assert!(problems[0].contains("requires user-write and role-write"));
    assert!(problems[1].contains("requires trustee-write"));

    // A trustee only the deselected member proposes is not registered: the
    // genuine-key blocker, for a new and for an existing administrator.
    let ghost =
        read_admin_rows(b"username,group_name,trustee\nsbei-oslo-9,sbei,trustee9\n").unwrap();
    let problems = admin_detail_problems(&ghost, &BTreeMap::new(), &skipped, &allowed, true);
    assert_eq!(problems.len(), 1);
    assert!(problems[0].contains("unregistered trustee; register its genuine public keys first"));
    let linked = BTreeMap::from([(
        "sbei-oslo-9".to_owned(),
        ExistingAdmin {
            fields: BTreeMap::from([("trustee".into(), set(&["trustee9"]))]),
            ..Default::default()
        },
    )]);
    let problems = admin_detail_problems(&ghost, &linked, &skipped, &allowed, true);
    assert_eq!(problems.len(), 1);
    assert!(problems[0].contains("unregistered trustee"));
    // Control: the same row is fine only when Trustees is imported too.
    assert!(admin_detail_problems(
        &ghost,
        &BTreeMap::new(),
        &admin_trustee_authority(live(), &proposed, true),
        &allowed,
        true
    )
    .is_empty());
}

#[test]
fn a_package_declaring_companions_is_never_imported_as_one_event() {
    use sequent_core::election_config::companion::{companion_events, CompanionEventsPolicy};
    assert_eq!(companion_admission_problem(&[], "ov-2028"), None);
    let declared = companion_events(CompanionEventsPolicy::FinalTest, "ov-2028");
    let problem = companion_admission_problem(&declared, "ov-2028").unwrap();
    assert_eq!(
        problem.id.as_deref(),
        Some("package.companions-unsupported")
    );
    assert_eq!(problem.path, "manifest.content.companion_events");
    assert!(
        problem.message.contains("final-test 'ov-2028-tfl'"),
        "{}",
        problem.message
    );
    assert!(
        problem.message.contains("no event is created alone"),
        "{}",
        problem.message
    );
}

fn paired(official: EventState, final_test: EventState) -> Vec<PairedEvent> {
    vec![
        PairedEvent {
            event_id: "official-id".into(),
            external_id: "ov-2028".into(),
            role: "official",
            state: official,
            census: None,
        },
        PairedEvent {
            event_id: "final-test-id".into(),
            external_id: "ov-2028-tfl".into(),
            role: "final-test",
            state: final_test,
            census: None,
        },
    ]
}

#[test]
fn a_paired_package_previews_both_events_and_applies_them_only_together() {
    let census: BTreeSet<String> = ["ada".to_string(), "bob".to_string()].into();
    let absent = paired_event_changes(
        &paired(EventState::Absent, EventState::Absent),
        &census,
        vec![],
    );
    assert!(absent.needs_apply);
    assert!(absent.blockers.is_empty(), "{:?}", absent.blockers);
    assert_eq!(
        absent.changes,
        json!([
            {"electionEventId": "official-id", "action": "import", "censusSize": 2,
             "externalId": "ov-2028", "role": "official"},
            {"electionEventId": "final-test-id", "action": "import", "censusSize": 2,
             "externalId": "ov-2028-tfl", "role": "final-test"},
        ])
    );

    let present = || EventState::Present {
        voters: census.clone(),
    };
    let converged = paired_event_changes(&paired(present(), present()), &census, vec![]);
    assert!(!converged.needs_apply);
    assert!(converged.blockers.is_empty(), "{:?}", converged.blockers);

    // One event without the other is never completed or recreated here.
    for half in [
        paired(present(), EventState::Absent),
        paired(EventState::Absent, present()),
    ] {
        let preview = paired_event_changes(&half, &census, vec![]);
        assert!(!preview.needs_apply);
        assert_eq!(preview.blockers.len(), 1, "{:?}", preview.blockers);
        assert!(
            preview.blockers[0].contains("only some of them exist"),
            "{}",
            preview.blockers[0]
        );
    }

    // sequentech/meta#15549: an event whose realm alone exists is not an
    // existing event. A pair with no event rows is applied, the realms
    // recreated; the event's own problems still block it.
    for stopped in [
        paired(EventState::Absent, EventState::RealmOnly),
        paired(EventState::RealmOnly, EventState::Absent),
        paired(EventState::RealmOnly, EventState::RealmOnly),
    ] {
        let preview = paired_event_changes(&stopped, &census, vec![]);
        assert!(preview.needs_apply);
        assert!(preview.blockers.is_empty(), "{:?}", preview.blockers);
        let refused =
            paired_event_changes(&stopped, &census, vec!["the event would be refused".into()]);
        assert_eq!(refused.blockers, vec!["the event would be refused"]);
    }
    let recreated = paired_event_changes(
        &paired(EventState::Absent, EventState::RealmOnly),
        &census,
        vec![],
    );
    assert_eq!(recreated.changes[0]["action"], "import");
    assert_eq!(recreated.changes[1]["action"], "recreate-realm");

    // A realm-only event next to an existing one is still half a pair.
    for half in [
        paired(present(), EventState::RealmOnly),
        paired(EventState::RealmOnly, present()),
    ] {
        let preview = paired_event_changes(&half, &census, vec![]);
        assert!(!preview.needs_apply);
        assert_eq!(preview.blockers.len(), 1, "{:?}", preview.blockers);
        assert!(
            preview.blockers[0].contains("only some of them exist"),
            "{}",
            preview.blockers[0]
        );
    }
}

const ERT: &str = "ert_census-e1.csv";

#[test]
fn each_member_previews_its_own_census_and_the_ert_event_never_the_official_one() {
    use crate::services::import::configuration_package::PackageMember;
    use sequent_core::election_config::companion::CompanionRole;
    let zip = event_zip(&[
        ("export_election_event-e1.json", b"{}"),
        ("export_voters-e1.csv", b"area,username\nx,Ada\nx,bob\n"),
        (ERT, b"area_name,username\nx,ert-th-001\nx,ERT-TH-002\n"),
    ]);
    let ert = PackageMember::Companion(CompanionRole::Rehearsal);
    assert_eq!(
        member_census_usernames(&zip, ert, Some(ERT)).unwrap(),
        Ok(set(&["ert-th-001", "ert-th-002"]))
    );
    for member in [
        PackageMember::Official,
        PackageMember::Companion(CompanionRole::FinalTest),
        PackageMember::Standalone,
    ] {
        assert_eq!(
            member_census_usernames(&zip, member, Some(ERT)).unwrap(),
            Ok(set(&["ada", "bob"]))
        );
    }
    // The official census is still read as before, the ERT member beside it.
    assert_eq!(census_usernames(&zip).unwrap(), Ok(set(&["ada", "bob"])));
    // Without its declared member the ERT event has no census, never the
    // official one.
    assert_eq!(
        member_census_usernames(&zip, ert, None).unwrap(),
        Ok(set(&[]))
    );
    assert!(ert_roster_problems(&zip, ERT).unwrap().is_empty());
}

#[test]
fn an_ert_roster_overlapping_the_official_census_is_refused_as_the_import_compares() {
    // `Ada` and `ada` are one voter to the import (lowercased, not trimmed).
    let overlapping = event_zip(&[
        ("export_voters-e1.csv", b"username\nada\nbob\n"),
        (ERT, b"username\nert-th-001\nAda\n"),
    ]);
    let problems = ert_roster_problems(&overlapping, ERT).unwrap();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0].starts_with("1 username(s) are in both"),
        "{}",
        problems[0]
    );
    // Counted, never named.
    assert!(!problems[0].to_lowercase().contains("ada"));
    // The normalization is the import's own.
    assert_eq!(
        sequent_core::types::keycloak::normalize_username("Ada"),
        "ada"
    );
    assert_eq!(
        sequent_core::types::keycloak::normalize_username(" ada"),
        " ada"
    );
}

#[test]
fn the_ert_roster_is_one_dedicated_member_with_voters() {
    let official = ("export_voters-e1.csv", b"username\nada\n" as &[u8]);
    // A name the official census rule would also read.
    let misnamed = event_zip(&[official, ("ert_export_voters-e1.csv", b"username\nx\n")]);
    assert!(
        ert_roster_problems(&misnamed, "ert_export_voters-e1.csv").unwrap()[0]
            .contains("not a dedicated ert_census- CSV")
    );
    // Declared but absent, or twice.
    let absent = event_zip(&[official]);
    assert!(ert_roster_problems(&absent, ERT).unwrap()[0].contains("0 time(s)"));
    // Repeated or empty.
    let repeated = event_zip(&[official, (ERT, b"username\nert-1\nERT-1\n")]);
    assert!(
        ert_roster_problems(&repeated, ERT).unwrap()[0].starts_with("the ERT census: census row 3")
    );
    let empty = event_zip(&[official, (ERT, b"username\n")]);
    assert_eq!(
        ert_roster_problems(&empty, ERT).unwrap(),
        vec!["the ERT census has no voters".to_string()]
    );
}

#[test]
fn a_paired_preview_counts_the_ert_event_by_its_own_roster() {
    let official: BTreeSet<String> = set(&["ada", "bob", "cy"]);
    let events = vec![
        PairedEvent {
            event_id: "official-id".into(),
            external_id: "ov-2028".into(),
            role: "official",
            state: EventState::Absent,
            census: None,
        },
        PairedEvent {
            event_id: "ert-id".into(),
            external_id: "ov-2028-ert".into(),
            role: "ert",
            state: EventState::Absent,
            census: Some(set(&["ert-th-001"])),
        },
    ];
    let preview = paired_event_changes(&events, &official, vec![]);
    assert_eq!(preview.changes[0]["censusSize"], json!(3));
    assert_eq!(preview.changes[1]["censusSize"], json!(1));
    assert_eq!(preview.changes[1]["role"], json!("ert"));
}

type Election = sequent_core::types::hasura::core::Election;

fn labelled_election(id: &str, annotations: Value, label: Option<&str>) -> Election {
    serde_json::from_value(json!({
        "id": id, "tenant_id": "tenant", "election_event_id": "event",
        "annotations": annotations, "permission_label": label,
    }))
    .unwrap()
}

fn twin_of(original: &str, label: Option<&str>) -> Election {
    labelled_election(
        &format!("{original}:test"),
        json!({"test_copy_of": original}),
        label,
    )
}

#[test]
fn only_the_test_twins_labels_are_read_as_twin_labels() {
    // Named like a twin, but not one: never classified by its name.
    let not_a_twin = json!({"test_copy_of": ""});
    let elections = [
        labelled_election("e1", json!({}), Some("BANGKOK")),
        twin_of("e1", Some("BANGKOK-TEST")),
        twin_of("e2", Some("BANGKOK-TEST")),
        twin_of("e3", Some("  ")),
        twin_of("e4", None),
        labelled_election("PARIS TEST", not_a_twin, Some("PARIS-TEST")),
    ];
    assert_eq!(
        test_twin_labels(&elections),
        vec!["BANGKOK-TEST".to_string()]
    );
    assert!(test_twin_labels(&[]).is_empty());
}

#[test]
fn a_twin_label_is_held_to_one_atomic_label() {
    let elections = [
        labelled_election("e1", json!({}), Some("BANGKOK")),
        twin_of("e1", Some("BANGKOK")),
    ];
    assert_eq!(test_twin_labels(&elections), vec!["BANGKOK".to_string()]);
    assert!(test_twin_label_problems(&elections).is_empty());
    let list = [twin_of("e1", Some("BANGKOK|PARIS"))];
    assert_eq!(test_twin_label_problems(&list).len(), 1);
}

#[test]
fn an_administrators_labels_are_each_one_atomic_label() {
    let header = "username,group_name,permission_labels\n";
    let read = |labels: &str| read_admin_rows(format!("{header}one,admin,{labels}\n").as_bytes());
    let rows = read("BANGKOK|BANGKOK-TEST").unwrap();
    assert_eq!(rows[0].fields["permission_labels"], "BANGKOK|BANGKOK-TEST");
    // A quote or backslash would let one label be read back as several.
    for labels in ["\"BANGKOK\"\"\"", "BANGKOK\\", "BANG\u{7}KOK", "BANGKOK|"] {
        assert!(read(labels).is_err(), "{labels:?}");
    }
}

#[test]
fn a_test_twin_label_that_is_not_one_canonical_label_is_a_blocker() {
    let elections = [
        twin_of("e1", Some("BANGKOK-TEST")),
        twin_of("e2", Some("ROME|PARIS-TEST")),
        twin_of("e3", Some(" LIMA-TEST")),
        twin_of("e4", Some("QUITO\"-TEST")),
        // An official label is not a twin's: checked where it is built.
        labelled_election("e5", json!({}), Some("A|B")),
    ];
    let problems = test_twin_label_problems(&elections);
    assert_eq!(problems.len(), 3, "{problems:?}");
    assert!(!problems.join(" ").contains("BANGKOK-TEST"));
}
