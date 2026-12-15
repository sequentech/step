// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

pub(super) const PAPER: [u32; 3] = [0, 2, 0];

pub(super) fn stored(event: &Event) -> Result<Vec<Value>> {
    let data=event.d.query(None,"query($event:uuid!){
    rows:sequent_backend_tally_sheet(where:{election_event_id:{_eq:$event}},order_by:{created_at:asc}){
      id area_id contest_id channel status version content import_id reviewed_at deleted_at
    }
 }",json!({"event":event.d.event}))?;
    Ok(array(&data["rows"])?.to_vec())
}
fn content(event: &Event, votes: [u32; 3], census: u32) -> Result<Value> {
    let total: u32 = votes.iter().sum();
    let mut results = json!({});
    for (name, vote) in crate::fixture::CANDIDATES.into_iter().zip(votes) {
        let (id, _) = event
            .d
            .names
            .iter()
            .find(|(_, n)| n.as_str() == name)
            .context("Missing candidate")?;
        results[id] = json!({"candidate_id":id,"total_votes":vote});
    }
    Ok(
        json!({"area_id":event.id("South")?,"contest_id":event.d.contest,"total_votes":total,
    "total_valid_votes":total,"total_blank_votes":0,"census":census,"candidate_results":results,
    "invalid_votes":{"total_invalid":0,"implicit_invalid":0,"explicit_invalid":0}}),
    )
}
pub(super) fn create(
    event: &Event,
    channel: &str,
    votes: [u32; 3],
    inconsistent: bool,
) -> Result<String> {
    let d = event.d;
    let before = stored(event)?;
    let census = if inconsistent { 2 } else { votes.iter().sum() };
    let mut value = content(event, votes, census)?;
    if inconsistent {
        value["candidate_results"]
            .as_object_mut()
            .context("Missing results")?
            .retain(|_, v| v["total_votes"] == 3);
    }
    let file = d.write(
        &format!("sheet-{}.json", before.len()),
        serde_json::to_vec(&value)?,
    )?;
    let args = [
        "tally-sheet",
        "create",
        "--election-event-id",
        &d.event,
        "--area-id",
        event.id("South")?,
        "--contest-id",
        &d.contest,
        "--channel",
        channel,
        "--content-file",
        &file,
    ];
    if inconsistent {
        event
            .d
            .rejection(&args, "Failed to create tally sheet", true)?;
        return Ok(String::new());
    }
    d.step(&args)?;
    let rows: Vec<_> = stored(event)?
        .into_iter()
        .filter(|r| !before.iter().any(|old| old["id"] == r["id"]))
        .collect();
    ensure!(rows.len() == 1, "Expected one new sheet");
    Ok(text(&rows[0]["id"])?.to_owned())
}
pub(super) fn review(event: &Event, id: &str, status: &str, repeat: bool) -> Result<()> {
    let args = [
        "tally-sheet",
        "review",
        "--election-event-id",
        &event.d.event,
        "--tally-sheet-id",
        id,
        "--status",
        status,
    ];
    if repeat {
        event
            .d
            .rejection(&args, "Failed to review tally sheet", true)?;
    } else {
        event.d.step(&args)?;
    }
    Ok(())
}
pub(super) fn approved(event: &Event) -> Result<String> {
    let id = create(event, "PAPER", PAPER, false)?;
    review(event, &id, "APPROVED", false)?;
    Ok(id)
}

pub(super) fn check(event: &Event, key: &str, stage: &mut usize) -> Result<()> {
    match key {
        "channels" => {
            let postal = create(event, "POSTAL", [1, 0, 0], false)?;
            let person = create(event, "IN_PERSON", [0, 0, 1], false)?;
            *stage = 3;
            let rows = stored(event)?;
            ensure!(rows.len() == 2, "Wrong sheet count");
            for (id, channel) in [(postal, "POSTAL"), (person, "IN_PERSON")] {
                ensure!(
                    rows.iter().any(|r| r["id"] == id
                        && r["channel"] == channel
                        && r["version"] == 1
                        && r["status"] == "PENDING"),
                    "Wrong paper channel"
                );
            }
        }
        "inconsistent" => {
            create(event, "PAPER", [3, 0, 0], true)?;
            *stage = 3;
            ensure!(stored(event)?.is_empty(), "Invalid paper count stored");
        }
        "corrected" => {
            let first = approved(event)?;
            let corrected = create(event, "PAPER", [1, 0, 0], false)?;
            review(event, &corrected, "APPROVED", false)?;
            *stage = 3;
            let rows = stored(event)?;
            ensure!(
                rows.len() == 2
                    && rows[0]["id"] == first
                    && rows[0]["version"] == 1
                    && !rows[0]["deleted_at"].is_null(),
                "First count was not withdrawn"
            );
            ensure!(
                rows[1]["id"] == corrected
                    && rows[1]["version"] == 2
                    && rows[1]["status"] == "APPROVED"
                    && rows[1]["deleted_at"].is_null(),
                "Correction not approved"
            );
        }
        "pending" | "approved" | "disapproved" | "repeat" => {
            let id = create(event, "PAPER", PAPER, false)?;
            let status = match key {
                "pending" => "PENDING",
                "disapproved" => "DISAPPROVED",
                _ => "APPROVED",
            };
            if key != "pending" {
                review(event, &id, status, false)?;
            }
            if key == "repeat" {
                review(event, &id, status, true)?;
            }
            *stage = 3;
            let rows = stored(event)?;
            ensure!(rows.len() == 1, "Expected one sheet");
            let row = &rows[0];
            ensure!(
                row["id"] == id
                    && row["status"] == status
                    && row["version"] == 1
                    && row["reviewed_at"].is_null() == (key == "pending")
                    && row["deleted_at"].is_null(),
                "Unexpected review status"
            );
            if key == "pending" {
                ensure!(
                    row["channel"] == "PAPER"
                        && row["area_id"] == event.id("South")?
                        && row["contest_id"] == event.d.contest
                        && row["import_id"].is_null(),
                    "Wrong sheet destination"
                );
                let actual = row["content"]["candidate_results"]
                    .as_object()
                    .context("Missing stored results")?;
                ensure!(actual.len() == 3, "Wrong candidate count");
                for value in actual.values() {
                    let name = event
                        .d
                        .names
                        .get(text(&value["candidate_id"])?)
                        .context("Unknown candidate")?;
                    ensure!(
                        value["total_votes"] == if name == "Bob" { 2 } else { 0 },
                        "Wrong paper votes"
                    );
                }
            }
        }
        _ => bail!("Unknown tally sheet case"),
    }
    Ok(())
}
