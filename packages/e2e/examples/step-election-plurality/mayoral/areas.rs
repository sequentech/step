// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

pub(super) fn configure(doc: &mut Value, key: &str) {
    if key == "nested" {
        return;
    }
    let policy = if key == "expanded" {
        "allowed"
    } else {
        "not-allowed-with-msg-and-disable"
    };
    doc["contests"][0]["presentation"]["over_vote_policy"] = json!(policy);
    if key != "expanded" {
        let north = &mut doc["areas"][0];
        north["type"] = json!("ward");
        north["labels"] = json!({"district":"north"});
        north["annotations"] = json!({"weight":3,"tally_operation":"process-ballots-all"});
        north["presentation"] = json!({"allow_early_voting":"allow_early_voting"});
        let south = &mut doc["areas"][1];
        south["annotations"] = json!({"tally_operation":"skip-candidate-results"});
        south["presentation"] = json!({"allow_early_voting":"no_early_voting"});
    }
}
pub(super) fn check(event: &Event, key: &str, stage: &mut usize) -> Result<()> {
    let d = event.d;
    let north = event.area("North")?;
    if key == "nested" {
        *stage = 3;
        let parent = event.area("Region")?;
        ensure!(
            north["parent_id"] == parent["id"]
                && event.area("South")?["parent_id"] == parent["id"]
                && parent["parent_id"].is_null(),
            "Wrong parent"
        );
        return Ok(());
    }
    event.publish()?;
    *stage = 3;
    if key == "ward" {
        ensure!(
            north["description"] == "North ward"
                && north["type"] == "ward"
                && north["labels"] == json!({"district":"north"})
                && north["parent_id"].is_null(),
            "Wrong North ward"
        );
        return Ok(());
    }
    let (data, by_area) = published(event)?;
    let n = by_area.get(event.id("North")?).context("No North ballot")?;
    let s = by_area.get(event.id("South")?).context("No South ballot")?;
    match key {
        "links" => {
            let mut actual = array(&data["links"])?
                .iter()
                .filter(|r| r["contest_id"] == d.contest)
                .map(|r| text(&r["area_id"]))
                .collect::<Result<Vec<_>>>()?;
            let mut expected = [event.id("North")?, event.id("South")?];
            expected.sort();
            actual.sort();
            ensure!(
                actual == expected
                    && one(&n["contests"])?["id"] == d.contest
                    && one(&s["contests"])?["id"] == d.contest,
                "Wrong area contest links"
            );
        }
        "annotations" => ensure!(
            north["annotations"] == json!({"weight":3,"tally_operation":"process-ballots-all"})
                && n["area_annotations"]["weight"] == 3
                && n["area_annotations"]["tally_operation"] == "process-ballots-all"
                && s["area_annotations"].get("weight") == Some(&Value::Null)
                && s["area_annotations"]["tally_operation"] == "skip-candidate-results",
            "Wrong area annotations"
        ),
        "early" => ensure!(
            north["presentation"] == json!({"allow_early_voting":"allow_early_voting"})
                && n["area_presentation"]["allow_early_voting"] == "allow_early_voting"
                && s["area_presentation"]["allow_early_voting"] == "no_early_voting",
            "Wrong area policies"
        ),
        "legacy" => ensure!(
            n["multi_contest_encoding_mode"] == "legacy",
            "Expected legacy"
        ),
        "expanded" => ensure!(
            n["multi_contest_encoding_mode"] == "expanded-capacity",
            "Expected expanded capacity"
        ),
        _ => bail!("Unknown area case"),
    }
    Ok(())
}

pub(super) fn published(event: &Event) -> Result<(Value, BTreeMap<String, Value>)> {
    let d = event.d;
    let data=d.query(None,"query($event:uuid!){
    rows:sequent_backend_ballot_publication(where:{election_event_id:{_eq:$event},is_generated:{_eq:true},published_at:{_is_null:false},deleted_at:{_is_null:true}}){id}
    links:sequent_backend_area_contest(where:{election_event_id:{_eq:$event}}){area_id contest_id}
 }",json!({"event":d.event}))?;
    let publication = text(&one(&data["rows"])?["id"])?;
    let styles=d.query(None,"query($event:uuid!,$publication:uuid!){
    rows:sequent_backend_ballot_style(where:{election_event_id:{_eq:$event},ballot_publication_id:{_eq:$publication},deleted_at:{_is_null:true}}){ballot_eml}
 }",json!({"event":d.event,"publication":publication}))?;
    let mut by_area = BTreeMap::new();
    for row in array(&styles["rows"])? {
        let style: Value = serde_json::from_str(text(&row["ballot_eml"])?)?;
        ensure!(
            by_area
                .insert(text(&style["area_id"])?.to_owned(), style)
                .is_none(),
            "Duplicate style"
        );
    }
    Ok((data, by_area))
}
