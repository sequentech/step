// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use std::collections::HashSet;

pub(super) fn check(event: &Event, key: &str, stage: &mut usize) -> Result<()> {
    let d = event.d;
    let (name, threshold) = match key {
        "automatic" => ("Mayoral keys", "2"),
        "manual" => ("Manual keys", "2"),
        "election" => ("Mayor only", "2"),
        "one" => ("Mayoral keys", "1"),
        "three" => ("Mayoral keys", "3"),
        "duplicate" => ("First", "2"),
        _ => bail!("Unknown ceremony case"),
    };
    let mut args = vec![
        "start-key-ceremony",
        "--election-event-id",
        d.event.as_str(),
        "--threshold",
        threshold,
        "--name",
        name,
    ];
    if key != "manual" {
        args.push("--automatic");
    }
    if key == "election" {
        args.extend(["--election-id", &d.election]);
    }
    let id = if threshold != "2" {
        event
            .d
            .rejection(&args, "Failed to start Keys Ceremony", true)?;
        None
    } else {
        let id = crate::last_id(&d.step(&args)?)?;
        if key == "duplicate" {
            args[6] = "Second";
            event
                .d
                .rejection(&args, "Failed to start Keys Ceremony", true)?;
        }
        Some(id)
    };
    *stage = 3;
    let data=d.query(None,"query($event:uuid!){
     rows:sequent_backend_keys_ceremony(where:{election_event_id:{_eq:$event}}){id name threshold trustee_ids settings is_default permission_label}
 }",json!({"event":d.event}))?;
    let Some(id) = id else {
        ensure!(
            array(&data["rows"])?.is_empty(),
            "Refused ceremony was stored"
        );
        return Ok(());
    };
    let row = one(&data["rows"])?;
    ensure!(
        row["id"] == id && row["name"] == name && row["is_default"] == (key != "election"),
        "Wrong ceremony name, scope or ID"
    );
    if key == "manual" {
        ensure!(
            row["settings"]["policy"] == "manual-ceremonies",
            "Wrong manual policy"
        );
    }
    if key == "automatic" {
        let trustees = array(&row["trustee_ids"])?
            .iter()
            .map(text)
            .collect::<Result<HashSet<_>>>()?;
        ensure!(
            trustees.len() == 2
                && row["threshold"] == 2
                && row["settings"]["policy"] == "automated-ceremonies"
                && (row["permission_label"].is_null() || row["permission_label"] == json!([])),
            "Wrong ceremony settings"
        );
        d.completed("sequent_backend_keys_ceremony", &id, 600)?;
    }
    Ok(())
}
