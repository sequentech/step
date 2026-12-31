// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The audit entry of the approved tally sheets a tally counts. Creating and
//! reviewing sheets and imports changes tables, which the database trigger
//! logs. What a tally adds to its votes changes no sheet, so the task stages
//! this entry in its own transaction. It names each sheet by the hash of its
//! counts, so it also shows counts changed straight in the database.

use crate::domain::tally_ceremony::tally_executer;
use crate::postgres::audit_log_outbox::AuditLogTarget;
use crate::services::audit_log::{AdminAction, AdminChange, AuditActor, AuditObject};
use crate::services::ceremonies::velvet_tally::AreaContestDataType;
use crate::services::tally_sheet_import::hash::hash_area_contest_results;
use crate::services::task_audit;
use anyhow::{Context, Result};
use sequent_core::types::hasura::core::TallySheet;
use serde_json::{json, Value};
use std::collections::HashSet;

/// The approved sheets whose counts a tally of these areas and contests adds.
pub fn counted_tally_sheets<'a>(
    tally_sheets: &'a [TallySheet],
    plaintexts_data: &[AreaContestDataType],
) -> Vec<&'a TallySheet> {
    let tallied: HashSet<(&str, &str)> = plaintexts_data
        .iter()
        // The tally writes no sheet of an acclaimed contest.
        .filter(|data| !data.contest.is_acclaimed())
        .map(|data| (data.area.id.as_str(), data.contest.id.as_str()))
        .collect();
    tally_sheets
        .iter()
        .filter(|sheet| tallied.contains(&(sheet.area_id.as_str(), sheet.contest_id.as_str())))
        .collect()
}

/// The entry of a tally session counting `sheets`, made by the admin its
/// annotations name.
pub fn counted_sheets_change(
    target: AuditLogTarget,
    tally_session_id: &str,
    annotations: Option<&Value>,
    sheets: &[&TallySheet],
) -> Result<AdminChange> {
    let logged = sheets
        .iter()
        .map(|sheet| {
            let content_sha256 = sheet
                .content
                .as_ref()
                .map(hash_area_contest_results)
                .transpose()
                .context("Failed to hash the tally sheet content")?;
            Ok(json!({
                "id": sheet.id,
                "election_id": sheet.election_id,
                "area_id": sheet.area_id,
                "contest_id": sheet.contest_id,
                "channel": sheet.channel,
                "version": sheet.version,
                "content_sha256": content_sha256,
            }))
        })
        .collect::<Result<Vec<Value>>>()?;
    let executer = tally_executer(annotations);
    let actor = AuditActor {
        user_id: executer.user_id,
        username: executer.username,
        role: None,
    };
    Ok(task_audit::change(
        Some(actor),
        target,
        AuditObject::new("tally_session", tally_session_id, None),
        AdminAction::Update,
    )
    .with_description(format!("Counted {} approved tally sheet(s)", logged.len()))
    .with_extra(json!({ "counted_tally_sheets": logged })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sequent_core::ballot::Contest;
    use sequent_core::types::hasura::core::Area;
    use sequent_core::types::tally_sheets::TallySheetStatus;
    use uuid::Uuid;
    use velvet::fixtures::ballot_styles::get_ballot_style_1;

    #[test]
    fn the_entry_names_the_admin_and_each_sheet_by_its_counts() {
        let content = serde_json::from_value(json!({
            "area_id": "area",
            "contest_id": "contest",
            "total_votes": 10,
            "candidate_results": {},
        }))
        .unwrap();
        let sheet = TallySheet {
            id: "sheet".to_string(),
            tenant_id: "tenant".to_string(),
            election_event_id: "event".to_string(),
            election_id: "election".to_string(),
            contest_id: "contest".to_string(),
            area_id: "area".to_string(),
            created_at: None,
            last_updated_at: None,
            labels: None,
            annotations: None,
            reviewed_at: None,
            reviewed_by_user_id: None,
            content: Some(content),
            channel: Some("PAPER".to_string()),
            deleted_at: None,
            created_by_user_id: "creator".to_string(),
            status: TallySheetStatus::APPROVED,
            version: 2,
            import_id: None,
        };
        let target = AuditLogTarget {
            tenant_id: Uuid::new_v4(),
            election_event_id: Some(Uuid::new_v4()),
        };
        let annotations = json!({"executer_user_id": "admin-id", "executer_username": "admin"});

        let change =
            counted_sheets_change(target, "session", Some(&annotations), &[&sheet]).unwrap();

        assert_eq!(change.actor.user_id.as_deref(), Some("admin-id"));
        assert_eq!(change.object.id, "session");
        let logged = &change.extra["counted_tally_sheets"][0];
        assert_eq!(logged["version"], 2);
        assert_eq!(
            logged["content_sha256"],
            hash_area_contest_results(sheet.content.as_ref().unwrap()).unwrap()
        );
    }

    /// The tally writes no sheet of an acclaimed contest, so the entry must not
    /// name one as counted.
    #[test]
    fn an_acclaimed_contest_counts_no_tally_sheet() {
        let tenant_id = Uuid::new_v4();
        let election_event_id = Uuid::new_v4();
        let area_id = Uuid::new_v4();
        let ballot_style =
            get_ballot_style_1(&tenant_id, &election_event_id, &Uuid::new_v4(), &area_id);
        let contest = ballot_style.contests[0].clone();
        let area = Area {
            id: area_id.to_string(),
            tenant_id: tenant_id.to_string(),
            election_event_id: election_event_id.to_string(),
            created_at: None,
            last_updated_at: None,
            labels: None,
            annotations: None,
            name: None,
            description: None,
            r#type: None,
            parent_id: None,
            presentation: None,
        };
        let sheets = [TallySheet {
            id: "sheet".to_string(),
            tenant_id: area.tenant_id.clone(),
            election_event_id: area.election_event_id.clone(),
            election_id: contest.election_id.clone(),
            contest_id: contest.id.clone(),
            area_id: area.id.clone(),
            created_at: None,
            last_updated_at: None,
            labels: None,
            annotations: None,
            reviewed_at: None,
            reviewed_by_user_id: None,
            content: None,
            channel: None,
            deleted_at: None,
            created_by_user_id: "creator".to_string(),
            status: TallySheetStatus::APPROVED,
            version: 1,
            import_id: None,
        }];
        let tallied = |is_acclaimed| {
            [AreaContestDataType {
                plaintexts: vec![],
                contest: Contest {
                    is_acclaimed: Some(is_acclaimed),
                    ..contest.clone()
                },
                ballot_style: ballot_style.clone(),
                eligible_voters: 0,
                area: area.clone(),
                auditable_votes: 0,
                votes_by_channel: None,
            }]
        };

        assert_eq!(counted_tally_sheets(&sheets, &tallied(false)).len(), 1);
        assert!(counted_tally_sheets(&sheets, &tallied(true)).is_empty());
    }
}
