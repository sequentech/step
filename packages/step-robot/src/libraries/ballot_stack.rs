// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `BallotStack`: decline to vote and legacy trackers on the isolated stack,
//! through the voting portal's batch path. Ported from
//! `scripts/e2e/robot/battery/ballot/BallotStack.py`.

use serde_json::{json, Value as Json};

use super::audit_tool;
use super::battery_election::BatteryElection;
use super::journeys::voting::{self, Portal};
use super::py::{self, assertion};
use crate::exec::Ctx;
use crate::library::{Args, Failure, KeywordDef, KwResult, LibraryDef, Scope};
use crate::value::Value;

#[derive(Default)]
struct BallotStack;
crate::plain_library!(BallotStack);

fn with(
    ctx: &mut Ctx<'_>,
    f: impl FnOnce(&mut BatteryElection, &mut Ctx<'_>) -> Result<(), Failure>,
) -> KwResult {
    ctx.with_library::<BatteryElection, _>("BatteryElection", f)?
        .map(|()| Value::None)
}

fn cast_legacy(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let number = py::int(args.get("number")?)?;
    with(ctx, |election, ctx| {
        let (files, _) = election.voter_files(ctx, number)?;
        let file = py::single(files)?;
        let (style, _) = Portal::ballot_style(&file)?;
        let contests = py::at(&style, "contests")?
            .as_array()
            .cloned()
            .unwrap_or_default();
        let contest = py::single(contests)?;
        let cli = election.cli()?;
        let current = Portal::encrypt(
            ctx,
            cli,
            &style,
            &[(py::str(py::at(&contest, "id")?), vec!["Alice".to_string()])],
        )?;
        let content: Json = py::json_loads(&py::str(py::at(&current, "content")?))?;
        let directory = cli.directory.clone();
        let old = audit_tool::run(
            ctx,
            "legacy_tracker",
            &json!({"ballot": content}),
            &directory,
        )?;
        let tracker = py::at(&old, "tracker")?.clone();
        if tracker == *py::at(&current, "ballotId")? {
            return Err(assertion("A legacy ballot must have a distinct tracker"));
        }
        // dict(current, content=..., ballotId=...)
        let mut ballot = match current {
            Json::Object(map) => Json::Object(map),
            other => {
                return Err(Failure::fail(format!(
                    "TypeError: '{}' object is not iterable",
                    py::type_name(&other)
                )))
            }
        };
        py::set(
            &mut ballot,
            "content",
            json!(py::dumps(py::at(&old, "ballot")?)),
        )?;
        py::set(&mut ballot, "ballotId", tracker)?;
        election.submit_ballot(ctx, number, &ballot)?;
        Ok(())
    })
}

fn decline(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let number = py::int(args.get("number")?)?;
    with(ctx, |election, ctx| {
        let (files, _) = election.voter_files(ctx, number)?;
        let mine = election.of_election(files)?;
        if mine.len() != 1 {
            return Err(assertion(format!(
                "Voter {number} sees {} published ballots",
                mine.len()
            )));
        }
        let (style, _) = Portal::ballot_style(&mine[0])?;
        let policy = py::at(&style, "election_presentation")?
            .get("decline_to_vote_policy")
            .cloned()
            .unwrap_or(Json::Null);
        let layout = py::at(&style, "election_event_presentation")?
            .get("contest_encryption_policy")
            .cloned()
            .unwrap_or(Json::Null);
        if policy != json!("enabled") || layout != json!("multiple-contests") {
            return Err(assertion(format!(
                "The voting portal offers no decline here (decline {}, encryption {})",
                py::str(&policy),
                py::str(&layout)
            )));
        }
        let mut selections = Vec::new();
        for contest in py::at(&style, "contests")?.as_array().into_iter().flatten() {
            let choices: Vec<Json> = contest
                .get("candidates")
                .and_then(Json::as_array)
                .into_iter()
                .flatten()
                .map(|candidate| json!({"id": candidate.get("id").cloned().unwrap_or(Json::Null), "selected": -1, "write_in_text": null}))
                .collect();
            selections.push(json!({
                "contest_id": py::at(contest, "id")?,
                "is_explicit_invalid": false,
                "is_decline_to_vote": true,
                "is_blank_ballot": false,
                "invalid_errors": [],
                "invalid_alerts": [],
                "choices": choices,
            }));
        }
        let finished =
            voting::run_encrypt(ctx, election.cli()?, &style, &Json::Array(selections), None)?;
        if finished.code != 0 {
            return Err(assertion(format!(
                "step-cli load encrypt failed: {}",
                py::tail(&finished.stderr, 500)
            )));
        }
        let ballot = Portal::encrypted(&finished)?;
        let token = election
            .tokens
            .get(&number)
            .cloned()
            .ok_or_else(|| Failure::fail(format!("KeyError: {number}")))?;
        let (receipt, errors) = Portal::cast(&token, &ballot)?;
        let refused = errors
            .as_ref()
            .is_some_and(|e| !super::settings::is_falsy(e));
        let Some(receipt) = receipt.filter(|_| !refused) else {
            return Err(assertion(format!(
                "Voter {number}'s declined ballot was refused: {}",
                errors.as_ref().map_or_else(|| "None".into(), py::repr)
            )));
        };
        if receipt.get("ballot_id") != ballot.get("ballotId") {
            return Err(assertion("The receipt names another ballot ID"));
        }
        ctx.info(format!(
            "Voter {number}'s declined ballot was accepted, unopened."
        ));
        Ok(())
    })
}

/// The library definition.
pub fn library() -> LibraryDef {
    LibraryDef {
        name: "BallotStack".into(),
        scope: Scope::Test,
        create: || Box::new(BallotStack),
        keywords: vec![
            KeywordDef::native(
                "voter ${number} submits a ballot for Alice with a legacy tracker",
                &[],
                cast_legacy,
            ),
            KeywordDef::native(
                "voter ${number:\\d+} declines to vote in the election",
                &[],
                decline,
            ),
        ],
    }
}
