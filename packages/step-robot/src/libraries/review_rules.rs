// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `ReviewRules`: the product's sequent-core decisions behind the review family,
//! without a stack. Ported from `scripts/e2e/robot/battery/portal/ReviewRules.py`.
//!
//! The ballot style is built by `create_ballot_style` (the publication
//! function) from the exported release fixture with the five settings written
//! in; the voting-screen and review checks are the ones the portal reaches
//! through WASM. All of it runs through the ballot stream's
//! `battery_audit_ballot` tool.

use std::collections::HashSet;
use std::path::PathBuf;

use serde_json::{json, Value as Json};

use super::py::{self, assertion, repr_str};
use super::settings::{self, is_falsy};
use super::{audit_tool, fixtures};
use crate::exec::Ctx;
use crate::library::{Args, Failure, KeywordDef, KwResult, Library, LibraryDef, Scope};
use crate::value::Value;

const UNDER_VOTE: &str = "errors.implicit.underVote";

/// OVCS publishes a real election key only for an election whose keys
/// ceremony ran (windmill ballot_styles/ballot_style.rs:135); a ballot style
/// with a real key and no ceremony is refused at encryption. A fixed synthetic
/// ID keeps runs replayable.
const KEYS_CEREMONY_ID: &str = "7b1c0000-0000-4000-8000-0000000000e1";

fn custom_position(name: &str) -> Option<i64> {
    match name {
        "Carol" => Some(0),
        "Alice" => Some(1),
        "Bob" => Some(2),
        _ => None,
    }
}

/// The publish tool's request for the fixture's one election, contest and area.
fn publish_request(document: &Json, public_key: &Json, style_id: &str) -> Result<Json, Failure> {
    let one = |key: &str| -> Result<Json, Failure> {
        py::single(
            document
                .get(key)
                .and_then(Json::as_array)
                .cloned()
                .unwrap_or_default(),
        )
    };
    let mut election = one("elections")?;
    election["keys_ceremony_id"] = json!(KEYS_CEREMONY_ID);
    Ok(json!({
        "style_id": style_id,
        "area": one("areas")?,
        "election_event": document["election_event"],
        "election": election,
        "contests": [one("contests")?],
        "candidates": document["candidates"],
        "public_key": public_key,
    }))
}

#[derive(Default)]
struct ReviewRules {
    private: Option<PathBuf>,
    public_key: Option<Json>,
    style: Option<Json>,
    refusal: Option<Json>,
    screen: Option<Json>,
    names: Vec<(Json, Option<String>)>,
}

impl Library for ReviewRules {
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn close(&mut self) {
        if let Some(private) = self.private.take() {
            let _ = std::fs::remove_dir_all(private);
        }
    }
}

impl ReviewRules {
    fn directory(&mut self) -> Result<PathBuf, Failure> {
        if self.private.is_none() {
            let directory = tempfile::Builder::new()
                .prefix("review-rules-")
                .tempdir()
                .map_err(|e| assertion(format!("creating a temporary directory: {e}")))?
                .keep();
            self.private = Some(directory);
        }
        Ok(self.private.clone().expect("set above"))
    }

    fn public_key(&mut self, ctx: &mut Ctx<'_>) -> Result<Json, Failure> {
        if self.public_key.is_none() {
            let directory = self.directory()?;
            let result = audit_tool::run(ctx, "keygen", &json!({}), &directory)?;
            self.public_key = Some(py::at(&result, "public_key")?.clone());
        }
        Ok(self.public_key.clone().expect("set above"))
    }

    fn screen(&self) -> Result<&Json, Failure> {
        self.screen
            .as_ref()
            .ok_or_else(|| assertion("The voter has not selected anything yet"))
    }
}

fn not_null(value: Option<&Json>) -> Option<Json> {
    value.filter(|v| !v.is_null()).cloned()
}

/// Author the five settings on the fixture and build the ballot style from it.
fn publish(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let arg = |name: &str| args.get(name).map(py::from_value);
    let (max_votes, unfilled, confirm, audit, order) = (
        args.get("max_votes")?.clone(),
        arg("unfilled")?,
        args.get("confirm")?.clone(),
        arg("audit")?,
        arg("order")?,
    );
    ctx.on::<ReviewRules>(|me, ctx| {
        let mut document = fixtures::council_event("http://127.0.0.1:3000", &py::uuid_hex(12))
            .map_err(|e| assertion(format!("{e:#}")))?;
        {
            let contest = &mut document["contests"][0];
            contest["min_votes"] = json!(0);
            contest["winning_candidates_num"] = json!(1);
            contest["max_votes"] = py::literal_value(&max_votes);
            contest["presentation"]["under_vote_policy"] = unfilled;
            contest["presentation"]["candidates_order"] = order;
        }
        {
            let election = &mut document["elections"][0];
            election["presentation"]["cast_vote_confirm"] = py::literal_value(&confirm);
            election["presentation"]["audit_button_cfg"] = audit;
        }
        let mut names = Vec::new();
        for candidate in document["candidates"].as_array_mut().into_iter().flatten() {
            let name = fixtures::display_name(candidate).map(str::to_string);
            let position = name
                .as_deref()
                .and_then(custom_position)
                .ok_or_else(|| py::key_error(name.as_deref().unwrap_or("None")))?;
            candidate["presentation"]["sort_order"] = json!(position);
            names.push((candidate["id"].clone(), name));
        }
        let public_key = me.public_key(ctx)?;
        let request = publish_request(&document, &public_key, &py::uuid4())?;
        let directory = me.directory()?;
        let result = audit_tool::run(ctx, "publish", &request, &directory)?;
        me.style = not_null(result.get("ballot_style"));
        me.refusal = not_null(result.get("refusal"));
        me.names = names;
        Ok(Value::None)
    })
}

fn check_style(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let expected: Vec<(String, Value)> = args
        .kwargs
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    ctx.on::<ReviewRules>(|me, _| {
        let Some(style) = &me.style else {
            let refusal = me
                .refusal
                .as_ref()
                .map_or_else(|| "None".to_string(), py::str);
            return Err(assertion(format!("No ballot style was built: {refusal}")));
        };
        for (path, value) in &expected {
            let actual = settings::read(style, path)?;
            let wanted = py::literal_value(value);
            if !actual
                .as_ref()
                .is_some_and(|actual| py::eq(actual, &wanted))
            {
                return Err(assertion(format!(
                    "Ballot style {path} is {}, expected {}",
                    settings::show(actual.as_ref()),
                    value.to_robot_string()
                )));
            }
        }
        Ok(Value::None)
    })
}

fn select(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let names = args.string("names")?;
    let wanted: HashSet<String> = names
        .split(',')
        .map(|name| name.trim().to_string())
        .collect();
    ctx.on::<ReviewRules>(|me, ctx| {
        let style = me
            .style
            .clone()
            .ok_or_else(|| Failure::fail("TypeError: 'NoneType' object is not subscriptable"))?;
        let contest = py::single(
            style
                .get("contests")
                .and_then(Json::as_array)
                .cloned()
                .unwrap_or_default(),
        )?;
        let mut choices = Vec::new();
        for candidate in contest
            .get("candidates")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
        {
            let id = candidate.get("id").cloned().unwrap_or(Json::Null);
            let name = me
                .names
                .iter()
                .find(|(known, _)| *known == id)
                .map(|(_, name)| name.clone())
                .ok_or_else(|| py::key_error(&py::str(&id)))?;
            let selected = if name.is_some_and(|name| wanted.contains(&name)) {
                0
            } else {
                -1
            };
            choices.push(json!({"id": id, "selected": selected, "write_in_text": null}));
        }
        let selection = json!({
            "contest_id": contest.get("id").cloned().unwrap_or(Json::Null),
            "is_explicit_invalid": false,
            "is_decline_to_vote": false,
            "is_blank_ballot": false,
            "invalid_errors": [],
            "invalid_alerts": [],
            "choices": choices,
        });
        let directory = me.directory()?;
        me.screen = Some(audit_tool::run(
            ctx,
            "screen",
            &json!({"ballot_style": style, "selections": [selection]}),
            &directory,
        )?);
        Ok(Value::None)
    })
}

fn check_next(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let expected = args.string("expected")?;
    ctx.on::<ReviewRules>(|me, _| {
        let screen = me.screen()?;
        let refusal = py::at(screen, "refusal")?;
        if !is_falsy(refusal) {
            return Err(assertion(format!(
                "The selection was refused: {}",
                py::str(refusal)
            )));
        }
        let actual = if !is_falsy(py::at(screen, "next_refused")?) {
            "a refusal to continue"
        } else if !is_falsy(py::at(screen, "warning_dialog")?) {
            "a warning"
        } else {
            "no warning"
        };
        if actual != expected {
            return Err(assertion(format!(
                "At Next the voting screen shows {actual}, expected {expected}"
            )));
        }
        Ok(Value::None)
    })
}

fn check_flag(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let expected = args.string("expected")?;
    ctx.on::<ReviewRules>(|me, ctx| {
        let screen = me.screen()?;
        let contest = py::single(
            screen
                .get("contests")
                .and_then(Json::as_array)
                .cloned()
                .unwrap_or_default(),
        )?;
        let alerts = py::at(&contest, "invalid_alerts")?;
        let errors = py::at(&contest, "invalid_errors")?;
        let flagged = alerts
            .as_array()
            .is_some_and(|list| list.contains(&json!(UNDER_VOTE)));
        let actual = if flagged { "flagged" } else { "not flagged" };
        ctx.info(format!(
            "Alerts {}, errors {}",
            py::dumps(alerts),
            py::dumps(errors)
        ));
        if actual != expected {
            return Err(assertion(format!(
                "The checker flags the contest as {actual}, expected {expected}"
            )));
        }
        if !is_falsy(errors) {
            return Err(assertion(format!(
                "Unexpected ballot errors {}",
                py::repr(errors)
            )));
        }
        Ok(Value::None)
    })
}

fn check_refused(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let text = args.string("text")?;
    ctx.on::<ReviewRules>(|me, ctx| {
        let Some(refusal) = &me.refusal else {
            return Err(assertion("The ballot style was built"));
        };
        let refusal = py::str(refusal);
        if !refusal.contains(&text) {
            return Err(assertion(format!(
                "The refusal does not name {}: {refusal}",
                repr_str(&text)
            )));
        }
        ctx.info(format!("Refused: {refusal}"));
        Ok(Value::None)
    })
}

fn cleanup(ctx: &mut Ctx<'_>, _args: &Args) -> KwResult {
    ctx.on::<ReviewRules>(|me, _| {
        if let Some(private) = me.private.take() {
            let _ = std::fs::remove_dir_all(private);
        }
        Ok(Value::None)
    })
}

/// The library definition.
pub fn library() -> LibraryDef {
    LibraryDef {
        name: "ReviewRules".into(),
        scope: Scope::Suite,
        create: || Box::new(ReviewRules::default()),
        keywords: vec![
            KeywordDef::native(
                "the council contest is published with",
                &["max_votes", "unfilled", "confirm", "audit", "order"],
                publish,
            ),
            KeywordDef::native(
                "the ballot style should carry",
                &["**expected"],
                check_style,
            ),
            KeywordDef::native("the voter selects only ${names}", &[], select),
            KeywordDef::native(
                "at Next the voting screen should show ${expected}",
                &[],
                check_next,
            ),
            KeywordDef::native(
                "the council contest should be ${expected} by the under-vote check",
                &[],
                check_flag,
            ),
            KeywordDef::native(
                "publishing should be refused, naming \"${text}\"",
                &[],
                check_refused,
            ),
            KeywordDef::native("remove the private rule files", &[], cleanup),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document() -> Json {
        json!({
            "election_event": {"id": "event"},
            "elections": [{"id": "election", "keys_ceremony_id": null}],
            "contests": [{"id": "contest"}],
            "areas": [{"id": "area"}],
            "candidates": [{"id": "alice"}],
        })
    }

    /// From test_review_rules.py `test_a_real_key_comes_with_a_synthetic_keys_ceremony`.
    #[test]
    fn a_real_key_comes_with_a_synthetic_keys_ceremony() {
        let request = publish_request(&document(), &json!("PK"), "style").unwrap();
        assert_eq!(
            request["election"]["keys_ceremony_id"],
            json!(KEYS_CEREMONY_ID)
        );
        assert_eq!(request["public_key"], json!("PK"));
    }

    /// From test_review_rules.py `test_the_ceremony_id_is_fixed_and_the_fixture_is_untouched`.
    #[test]
    fn the_ceremony_id_is_fixed_and_the_fixture_is_untouched() {
        let document = document();
        let first = publish_request(&document, &json!("PK"), "style").unwrap();
        let second = publish_request(&document, &json!("PK"), "style").unwrap();
        assert_eq!(
            first["election"]["keys_ceremony_id"],
            second["election"]["keys_ceremony_id"]
        );
        assert_eq!(document["elections"][0]["keys_ceremony_id"], Json::Null);
    }
}
