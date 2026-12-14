// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Exercises the real nine-voter election. Expected totals are authored
//! separately from the ballot preferences and the service's result rows.
use super::*;
use crate::{fixture, portal};

const PREFERENCES: [&[&str]; 9] = [
    &["Alice"],
    &["Alice"],
    &["Alice"],
    &["Bob"],
    &["Alice"],
    &["Bob"],
    &["Bob"],
    &["Carol", "Bob"],
    &["Carol", "Bob"],
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Family {
    pub(super) nested: bool,
    weight: u32,
    ranked: bool,
    paper: String,
    total: [u32; 3],
    winner: String,
    south: Option<[u32; 3]>,
}

pub(super) fn background(seed: &crate::seed::Seed) -> Value {
    let (_, [kind, description, labels, early, annotations]) = crate::sampling::backgrounds(seed);
    json!({
        "type":(["ward","district"][kind]),
        "description":(["North and South ward","Electoral area"][description]),
        "labels":if labels==0{json!({"district":"north"})}else{json!({"region":"west","office":"mayor"})},
        "presentation":{"allow_early_voting":(["allow_early_voting","no_early_voting"][early])},
        "annotations":if annotations==0{Value::Null}else{json!({"tally_operation":"process-ballots-all"})}
    })
}

fn census(d: &Driver) -> String {
    let mut rows = String::from(
        "username,area_name,email,email_verified,password,authorized-election-ids\r\n",
    );
    for number in 1..=9 {
        let user = fixture::voter(&d.tag, number);
        let area = if number <= 4 { "North" } else { "South" };
        rows.push_str(&format!(
            "{user},{area},{user}@example.invalid,true,{user},{}\r\n",
            d.external_id
        ));
    }
    rows
}

fn selections(d: &Driver, style: &Value, marks: &[&str]) -> Result<Value> {
    let mut choices = fixture::choices(style, &d.contest, marks)?;
    for item in choices[0]["choices"]
        .as_array_mut()
        .context("Missing choices")?
    {
        let name = d
            .names
            .get(text(&item["id"])?)
            .context("Unknown candidate")?;
        item["selected"] = json!(marks
            .iter()
            .position(|n| *n == name)
            .map_or(-1, |i| i as i32));
    }
    Ok(choices)
}

fn totals(d: &Driver, rows: &[&Value], expected: [u32; 3]) -> Result<()> {
    ensure!(rows.len() == 3, "Wrong number of candidate totals");
    for (name, count) in fixture::CANDIDATES.into_iter().zip(expected) {
        let (id, _) = d
            .names
            .iter()
            .find(|(_, v)| v.as_str() == name)
            .context("Unknown candidate")?;
        ensure!(
            rows.iter()
                .any(|r| r["candidate_id"] == *id && r["cast_votes"] == count),
            "Incorrect candidate count"
        );
    }
    Ok(())
}

impl Family {
    pub(super) fn steps(&self) -> Vec<String> {
        let mut steps = vec![
            "Import the mayoral election".into(),
            "Check North and South".into(),
            "Import four North and five South voters".into(),
            "Complete the key ceremony and publish".into(),
            format!("Check North weight {} and open voting", self.weight),
        ];
        steps.extend(
            (1..=9).map(|number| format!("Cast synthetic ballot {number} and match receipt")),
        );
        steps.extend([
            format!("South paper count: {}", self.paper),
            "Close voting and complete tally".into(),
            format!(
                "Expect Alice {}, Bob {}, Carol {}; winner {}",
                self.total[0], self.total[1], self.total[2], self.winner
            ),
            "Check each area's own result".into(),
            "Archive only this synthetic event".into(),
        ]);
        steps
    }
    pub(super) fn configure(&self, doc: &mut Value, background: Option<&Value>) {
        if self.ranked {
            doc["contests"][0]["counting_algorithm"] = json!("instant-runoff");
            doc["contests"][0]["max_votes"] = json!(3);
        }
        if self.weight != 1 {
            doc["election_event"]["presentation"]["weighted_voting_policy"] =
                json!("areas-weighted-voting");
            let north = usize::from(self.nested);
            doc["areas"][north]["annotations"] = json!({"weight":self.weight});
        }
        if let Some(background) = background {
            for i in 0..2 {
                for (key, value) in background.as_object().unwrap() {
                    if key == "presentation" {
                        doc["areas"][i][key]["allow_early_voting"] =
                            value["allow_early_voting"].clone();
                    } else if !value.is_null() {
                        doc["areas"][i][key] = value.clone();
                    }
                }
            }
        }
    }

    fn cast(&self, event: &Event, number: usize, preferences: &[&str]) -> Result<()> {
        let d = event.d;
        let token = d.login(&fixture::voter(&d.tag, number))?;
        let status = d.status(&token)?;
        let file = one(&status["get_ballot_files_urls"]["files"])?;
        ensure!(file["election_id"] == d.election, "Different election");
        let style = d.style(file)?;
        ensure!(
            style["area_id"] == event.id(if number <= 4 { "North" } else { "South" })?,
            "Wrong voter area"
        );
        let marks = if self.ranked {
            preferences
        } else {
            &preferences[..1]
        };
        let ballot = d.encrypt(&style, &selections(d, &style, marks)?)?;
        let mutation = portal::query(include_str!(
            "../../../../../packages/voting-portal/src/queries/InsertCastVote.ts"
        ))?;
        let data=d.query(Some(&token),mutation,json!({"electionId":d.election,"ballotId":text(&ballot["ballotId"])?,"content":text(&ballot["content"])?}))?;
        portal::check_receipt(&d.event, &d.election, &ballot, &data["insert_cast_vote"])
    }

    fn south_sheet(&self, event: &Event) -> Result<()> {
        if self.paper == "none" {
            return Ok(());
        }
        if self.paper == "corrected" {
            sheets::approved(event)?;
            let id = sheets::create(event, "PAPER", [1, 0, 0], false)?;
            return sheets::review(event, &id, "APPROVED", false);
        }
        let (channel, state) = match self.paper.as_str() {
            "entered, not reviewed" => ("PAPER", "PENDING"),
            "pending POSTAL" => ("POSTAL", "PENDING"),
            "approved POSTAL" => ("POSTAL", "APPROVED"),
            "approved PAPER" => ("PAPER", "APPROVED"),
            "disapproved PAPER" => ("PAPER", "DISAPPROVED"),
            _ => bail!("Unknown paper count"),
        };
        let id = sheets::create(event, channel, sheets::PAPER, false)?;
        if state != "PENDING" {
            sheets::review(event, &id, state, false)?;
        }
        let stored = sheets::stored(event)?;
        ensure!(
            stored.len() == 1
                && stored[0]["id"] == id
                && stored[0]["channel"] == channel
                && stored[0]["status"] == state
                && stored[0]["reviewed_at"].is_null() == (state == "PENDING"),
            "Wrong South count state"
        );
        Ok(())
    }

    fn area_results(&self, event: &Event) -> Result<()> {
        let d = event.d;
        // Each synthetic event gets exactly one tally. Keep this lookup
        // independent of how the report downloader identifies its archive.
        let sources=d.query(None,"query($event:uuid!, $election:uuid!){
          rows:sequent_backend_results_election(where:{election_event_id:{_eq:$event},election_id:{_eq:$election}}){results_event_id}
        }",json!({"event":d.event,"election":d.election}))?;
        let result = text(&one(&sources["rows"])?["results_event_id"])?;
        let data=d.query(None,"query($result:uuid!,$contest:uuid!){
      candidates:sequent_backend_results_area_contest_candidate(where:{results_event_id:{_eq:$result},contest_id:{_eq:$contest}}){area_id candidate_id cast_votes}
      areas:sequent_backend_results_area_contest(where:{results_event_id:{_eq:$result},contest_id:{_eq:$contest}}){area_id total_valid_votes}
    }",json!({"result":result,"contest":d.contest}))?;
        let rows = array(&data["candidates"])?;
        if self.ranked {
            ensure!(rows.is_empty(), "Unexpected ranked area candidate totals");
            for (name, valid) in [("North", 4), ("South", 5)] {
                let id = event.id(name)?;
                let counts = array(&data["areas"])?
                    .iter()
                    .filter(|r| r["area_id"] == id)
                    .collect::<Vec<_>>();
                ensure!(
                    counts.len() == 1 && counts[0]["total_valid_votes"] == valid,
                    "Wrong area valid count"
                );
            }
        } else {
            ensure!(
                rows.len() == event.areas.len() * 3,
                "Unexpected area totals"
            );
            for name in event.areas.keys() {
                let expected = match name.as_str() {
                    "North" => match self.weight {
                        1 => [3, 1, 0],
                        3 => [9, 3, 0],
                        _ => bail!("Unknown weight"),
                    },
                    "South" => self.south.context("No South counts")?,
                    "Region" => [0, 0, 0],
                    _ => bail!("Unexpected area"),
                };
                let id = event.id(name)?;
                totals(
                    d,
                    &rows
                        .iter()
                        .filter(|r| r["area_id"] == id)
                        .collect::<Vec<_>>(),
                    expected,
                )?;
            }
        }
        Ok(())
    }

    pub(super) fn check(
        &self,
        event: &Event,
        suite: &str,
        background: Option<&Value>,
        stage: &mut usize,
    ) -> Result<()> {
        let d = event.d;
        if let Some(background) = background {
            for name in ["North", "South"] {
                for (k, v) in background.as_object().context("Missing background")? {
                    let row = event.area(name)?;
                    if k == "presentation" {
                        ensure!(
                            row[k]["allow_early_voting"] == v["allow_early_voting"],
                            "Early voting policy changed"
                        );
                    } else {
                        ensure!(row.get(k) == Some(v), "Area background changed");
                    }
                }
            }
        }
        let file = d.write("districts.csv", census(d))?;
        d.step(&[
            "import-voters",
            "--election-event-id",
            &d.event,
            "--file-path",
            &file,
            "--is-local",
        ])?;
        *stage = 3;
        event.publish()?;
        *stage = 4;
        if suite == "family_stack" {
            let (_, styles) = areas::published(event)?;
            let north = styles.get(event.id("North")?).context("No North style")?;
            if self.weight == 1 {
                ensure!(
                    north.get("area_annotations") == Some(&Value::Null),
                    "Expected unweighted area"
                );
            } else {
                ensure!(
                    north["area_annotations"]["weight"] == self.weight,
                    "Wrong area weight"
                );
            }
        }
        d.voting("OPEN")?;
        for (i, prefs) in PREFERENCES.iter().enumerate() {
            *stage = 5 + i;
            self.cast(event, i + 1, prefs)?;
        }
        *stage = 14;
        self.south_sheet(event)?;
        *stage = 15;
        let (_, results) = d.tally()?;
        *stage = 16;
        let rows = array(&results["candidates"])?;
        totals(d, &rows.iter().collect::<Vec<_>>(), self.total)?;
        let winners = rows
            .iter()
            .filter(|r| r["winning_position"] == 1)
            .collect::<Vec<_>>();
        ensure!(
            winners.len() == 1
                && d.names.get(text(&winners[0]["candidate_id"])?) == Some(&self.winner),
            "Wrong winner"
        );
        *stage = 17;
        self.area_results(event)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nine_voters_and_authored_counts() {
        let source =
            include_str!("../../../../../scripts/e2e/robot/battery/tally/family_stack.robot");
        let mut checked = 0;
        for case in serde_json::from_str::<Vec<Case>>(CASES).unwrap() {
            let Some(f) = case.family else { continue };
            checked += 1;
            assert_eq!(f.steps().len(), 19);
            if case.suite == "family_stack" {
                let line = source.lines().find(|l| l.starts_with(&case.title)).unwrap();
                let fields = line
                    .split("  ")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>();
                assert_eq!(fields[4], f.paper);
                assert_eq!(
                    fields[5],
                    format!(
                        "Alice {}, Bob {}, Carol {}",
                        f.total[0], f.total[1], f.total[2]
                    )
                );
                assert_eq!(fields[6], f.winner);
                assert_eq!(fields[1] == "inside Region", f.nested);
                assert_eq!(fields[3] == "instant-runoff", f.ranked);
                assert_eq!(fields[2], f.weight.to_string());
                if let Some([a, b, c]) = f.south {
                    assert_eq!(fields[7], format!("Alice {a}, Bob {b}, Carol {c}"));
                }
            }
        }
        assert_eq!(checked, 13);
    }
}
