// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `BallotLayout`: what the voting portal shows for read-back-only ballot
//! presentation fields. Ported from
//! `scripts/e2e/robot/battery/portal/BallotLayout.py`, without the keywords that
//! drive the page (see [`super::browser`]).
//!
//! Fixture steps extend the case's own event before import (a second contest,
//! an explicit invalid option), or the shared event being built
//! ([`super::shared_events`]); page steps read the start and voting screens of
//! the browser session `PortalVoter` opened and record what they saw in this
//! library's state, which the checks below compare.

use std::collections::BTreeSet;

use serde_json::{json, Map, Value as Json};

use super::battery_election::BatteryElection;
use super::journeys::client::wait_until;
use super::observations::tuples_repr;
use super::portal_voter::PortalVoter;
use super::py::{self, assertion, repr};
use super::settings::{english_name, is_falsy};
use super::shared_events::with_target;
use super::{fixtures, product};
use crate::exec::Ctx;
use crate::library::{Args, Failure, KeywordDef, KwResult, Library, LibraryDef, Scope};
use crate::value::Value;

// Selectors and their OVCS source lines are listed in README.md.
pub const START_TITLE: &str = ".screen-title-text";
pub const START_DESCRIPTION: &str = ".screen-description";
pub const START_BUTTON: &str = ".start-voting-button";
pub const DECLARATION: &str = ".security-confirmation-checkbox";
pub const CLICK_TO_VOTE: &str = ".election-item .click-to-vote-button";
pub const ELECTION_ITEM: &str = ".election-item";
pub const ELECTION_TITLE: &str = ".election-item .election-title";
pub const VOTING_SCREEN: &str = ".voting-screen";
pub const VOTING_CONTEST_TITLE: &str = ".voting-screen .contest .contest-title-text";
pub const CONTEST_DESCRIPTION: &str = ".voting-screen .contest .contest-description";
pub const VOTING_ITEM: &str = ".voting-screen .contest .candidate-item";
pub const ITEM_TITLE: &str = ".candidate-title";
pub const ITEM_INPUT: &str = "input.candidate-input";
pub const NEXT: &str = ".voting-screen .next-button";
pub const BACK: &str = ".voting-screen .back-button";
pub const REVIEW_CAST: &str = ".review-screen .cast-ballot-button";
pub const NEXT_WARNING: &str = ".ballot-validation-dialog .dialog-paper";
pub const INVALID_TOP: &str = ".voting-screen .candidates-top-blank-invalid .candidate-title";
pub const INVALID_BOTTOM: &str = ".voting-screen .candidates-bottom-blank-invalid .candidate-title";
pub const LIST_TOGGLE: &str = ".voting-screen .candidates-list-toggle";
pub const LIST_CHECKBOX: &str = ".voting-screen .candidates-list-checkbox";
pub const LIST_TITLE: &str = ".voting-screen .candidates-list-title";
pub const SUBTYPE_TITLE: &str = ".voting-screen .candidates-subtype-title";
pub const SINGLES: &str = ".voting-screen .candidates-singles-container";
pub const SLATE_CARD: &str = ".voting-screen .slate-card";
pub const SLATE_NAME: &str = ".slate-name";
pub const SLATE_TOGGLE: &str = ".slate-candidate-list-toggle";
pub const SLATE_LIST: &str = ".slate-candidate-list";
pub const SLATE_APPLY: &str = ".slate-apply-button";
pub const OWN_LIST_TOGGLE: &str = "xpath=ancestor::*[contains(concat(' ', normalize-space(@class), ' '), ' candidates-list ')][1]//*[contains(concat(' ', normalize-space(@class), ' '), ' candidates-list-toggle ')]";
/// A phone-sized viewport: 390 px is below the theme's `sm` breakpoint (750 px).
pub const PHONE: (u32, u32) = (390, 844);
pub const ROUND_ICON: &str = ".candidate-unchecked-icon, .candidate-checked-icon";

/// What shows a slate was applied. OVCS: the card's status line, filled once its
/// slate is chosen (SlateApplyAction.tsx:121-129). Release 10.1 has no status
/// line on the card: the chooser's one applied notice
/// (SlateSelectionChooser.tsx:182).
///
/// # Errors
/// When the product is unknown.
pub fn slate_applied() -> Result<&'static str, Failure> {
    Ok(if product::is_ovcs()? {
        ".slate-apply-status"
    } else {
        ".slate-applied-notice-text"
    })
}

/// The names of a comma-separated list.
pub fn names(text: &str) -> Vec<String> {
    text.split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect()
}

/// The library's state: what the page keywords saw.
#[derive(Default)]
pub struct BallotLayout {
    /// The contest titles of each voting page, filled by "the voter selects
    /// ${names} on each page until the review".
    pub pages: Vec<Vec<String>>,
    /// The list headings of each visit of the voting screen.
    pub visits: Vec<Vec<String>>,
    /// The candidates of each visit of the voting screen.
    pub visited_candidates: Vec<Vec<String>>,
    /// Where Back from the first voting page led: "the start screen" or "the
    /// election list". The Python attribute exists only once set.
    pub landed: Option<String>,
}

impl Library for BallotLayout {
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

/// `items[0]`, copied.
fn first(items: &[Json]) -> Result<Json, Failure> {
    items
        .first()
        .cloned()
        .ok_or_else(|| Failure::fail("IndexError: list index out of range"))
}

fn contests_mut(election: &mut BatteryElection) -> Result<&mut Vec<Json>, Failure> {
    py::list_mut(py::at_mut(&mut election.document, "contests")?)
}

/// Adds a candidate named `name` to the contest `contest_id`: a copy of the
/// event's first candidate with a new id, no list and none of the first
/// candidate's invalid-option or subtype presentation. Returns its index in
/// `candidates`.
///
/// # Errors
/// When the document has no candidate to copy.
pub fn new_candidate(
    election: &mut BatteryElection,
    contest_id: &Json,
    name: &str,
) -> Result<usize, Failure> {
    let candidates = py::list_mut(py::at_mut(&mut election.document, "candidates")?)?;
    let mut candidate = first(candidates)?;
    py::set(&mut candidate, "id", json!(py::uuid4()))?;
    py::set(&mut candidate, "contest_id", contest_id.clone())?;
    py::set(&mut candidate, "type", Json::Null)?;
    let presentation: Map<String, Json> = py::at(&candidate, "presentation")?
        .as_object()
        .ok_or_else(|| Failure::fail("AttributeError: object has no attribute 'items'"))?
        .iter()
        .filter(|(key, _)| {
            !matches!(
                key.as_str(),
                "is_explicit_invalid" | "invalid_vote_position" | "subtype"
            )
        })
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    py::set(&mut candidate, "presentation", Json::Object(presentation))?;
    fixtures::set_name_checked(&mut candidate, name)?;
    candidates.push(candidate);
    Ok(candidates.len() - 1)
}

/// "a second contest ...": a copy of the first contest with its own ids, area
/// link and candidates. Returns its index in `contests`.
///
/// # Errors
/// When the document lacks a contest or area link to copy.
pub fn add_contest(
    election: &mut BatteryElection,
    name: &str,
    candidates: &str,
) -> Result<usize, Failure> {
    let contests = contests_mut(election)?;
    let template = first(contests)?;
    let mut contest = template.clone();
    let number = contests.len() + 1;
    let external = Some(py::at(&template, "external_id")?)
        .filter(|id| !is_falsy(id))
        .map_or_else(|| "contest".to_string(), py::str);
    py::set(&mut contest, "id", json!(py::uuid4()))?;
    py::set(
        &mut contest,
        "external_id",
        json!(format!("{external}-{number}")),
    )?;
    fixtures::set_name_checked(&mut contest, name)?;
    let contest_id = contest["id"].clone();
    contests.push(contest);
    let index = contests.len() - 1;
    let links = py::list_mut(py::at_mut(&mut election.document, "area_contests")?)?;
    let mut link = first(links)?;
    py::set(&mut link, "id", json!(py::uuid4()))?;
    py::set(&mut link, "contest_id", contest_id.clone())?;
    links.push(link);
    for candidate in names(candidates) {
        new_candidate(election, &contest_id, &candidate)?;
    }
    election.overlay.push((
        format!("contest {name}"),
        "(added)".into(),
        Some(json!(format!("candidates {candidates}"))),
    ));
    Ok(index)
}

/// "a second election ...": a copy of the first election with its own contest.
/// Returns the election's and the contest's indexes.
///
/// # Errors
/// When the document lacks an election to copy.
pub fn add_election(
    election: &mut BatteryElection,
    title: &str,
    contest: &str,
    candidates: &str,
) -> Result<(usize, usize), Failure> {
    let elections = py::list_mut(py::at_mut(&mut election.document, "elections")?)?;
    let first = first(elections)?;
    let mut second = first.clone();
    let number = elections.len() + 1;
    py::set(&mut second, "id", json!(py::uuid4()))?;
    py::set(
        &mut second,
        "external_id",
        json!(format!(
            "{}-{number}",
            py::str(py::at(&first, "external_id")?)
        )),
    )?;
    fixtures::set_name_checked(&mut second, title)?;
    let second_id = second["id"].clone();
    elections.push(second);
    let election_index = elections.len() - 1;
    let added = add_contest(election, contest, candidates)?;
    py::set(
        &mut contests_mut(election)?[added],
        "election_id",
        second_id,
    )?;
    election.overlay.push((
        format!("election {title}"),
        "(added)".into(),
        Some(json!(format!("contest {contest}"))),
    ));
    Ok((election_index, added))
}

/// "the administrator prepares the event and opens online voting in every
/// election": key ceremony, publication, one published style per election, and
/// online voting open in each.
///
/// # Errors
/// When a step fails or an election is not open.
pub fn prepare_and_open_all(
    ctx: &mut Ctx<'_>,
    election: &mut BatteryElection,
) -> Result<(), Failure> {
    election.key_ceremony(ctx)?;
    election.publish(ctx)?;
    let count = election.elections.len();
    {
        let election = &*election;
        wait_until(
            ctx,
            &format!("{count} published ballot styles"),
            |_| Ok((election.published_styles()?.len() == count).then_some(())),
            300,
            2.0,
        )?;
    }
    let event = election.event()?;
    election.step(
        ctx,
        &[
            "update-event-voting-status",
            "--election-event-id",
            &event,
            "--voting-status",
            "OPEN",
            "--voting-channel",
            "ONLINE",
        ],
        true,
    )?;
    let statuses = status_values(
        &election.stored_rows("election", "status")?,
        "voting_status",
    )?;
    if statuses != vec![json!("OPEN"); count] {
        return Err(assertion(format!(
            "Election online statuses {}, expected all OPEN",
            repr(&Json::Array(statuses))
        )));
    }
    Ok(())
}

/// `[(row["status"] or {}).get(key) for row in rows]`.
///
/// # Errors
/// When a row has no `status`.
pub fn status_values(rows: &[Json], key: &str) -> Result<Vec<Json>, Failure> {
    rows.iter()
        .map(|row| {
            let status = py::at(row, "status")?;
            Ok(if is_falsy(status) {
                Json::Null
            } else {
                status.get(key).cloned().unwrap_or(Json::Null)
            })
        })
        .collect()
}

fn contest_named(election: &BatteryElection, name: &str) -> Result<Json, Failure> {
    let found: Vec<Json> = py::list(py::at(&election.document, "contests")?)?
        .iter()
        .filter(|contest| english_name(contest) == Some(json!(name)))
        .cloned()
        .collect();
    py::single(found)
}

fn kw_add_contest(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (name, candidates) = (args.string("name")?, args.string("names")?);
    with_target(ctx, |election, _| {
        let index = add_contest(election, &name, &candidates)?;
        Ok(py::to_value(&election.document["contests"][index]))
    })
}

fn kw_add_election(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (title, contest, candidates) = (
        args.string("election")?,
        args.string("contest")?,
        args.string("names")?,
    );
    with_target(ctx, |election, _| {
        let (second, added) = add_election(election, &title, &contest, &candidates)?;
        Ok(Value::List(vec![
            py::to_value(&election.document["elections"][second]),
            py::to_value(&election.document["contests"][added]),
        ]))
    })
}

fn kw_prepare_all(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with_target(ctx, |election, ctx| prepare_and_open_all(ctx, election))?;
    Ok(Value::None)
}

fn kw_invalid_option(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (contest, name) = (args.string("contest")?, args.string("name")?);
    with_target(ctx, |election, _| {
        let contest_id = py::at(&contest_named(election, &contest)?, "id")?.clone();
        let index = new_candidate(election, &contest_id, &name)?;
        let candidate =
            &mut py::list_mut(py::at_mut(&mut election.document, "candidates")?)?[index];
        py::set(
            py::at_mut(candidate, "presentation")?,
            "is_explicit_invalid",
            json!(true),
        )?;
        election.overlay.push((
            format!("candidate {name}"),
            "presentation.is_explicit_invalid".into(),
            Some(json!(true)),
        ));
        Ok(Value::None)
    })
}

fn lists(items: &[Vec<String>]) -> String {
    repr(&json!(items))
}

fn strings(items: &[String]) -> String {
    py::repr_list(items)
}

fn sorted(mut items: Vec<String>) -> Vec<String> {
    items.sort();
    items
}

fn titles(args: &Args) -> Vec<String> {
    args.varargs.iter().map(Value::to_robot_string).collect()
}

fn orders(visits: &[Vec<String>]) -> Vec<Vec<String>> {
    visits
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn orders_repr(orders: &[Vec<String>]) -> String {
    let rows: Vec<Vec<Json>> = orders
        .iter()
        .map(|order| order.iter().map(|name| json!(name)).collect())
        .collect();
    tuples_repr(&rows)
}

fn on(
    ctx: &mut Ctx<'_>,
    f: impl FnOnce(&mut BallotLayout, &mut Ctx<'_>) -> Result<(), Failure>,
) -> KwResult {
    ctx.on::<BallotLayout>(|me, ctx| f(me, ctx).map(|()| Value::None))
}

fn kw_every_visit(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let expected = titles(args);
    on(ctx, |me, _| {
        if me.visits.is_empty() || me.visits.iter().any(|visit| *visit != expected) {
            return Err(assertion(format!(
                "Visits listed {}, expected {} every time",
                lists(&me.visits),
                strings(&expected)
            )));
        }
        Ok(())
    })
}

fn kw_every_visit_unordered(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let expected = sorted(titles(args));
    on(ctx, |me, _| {
        if me.visits.is_empty()
            || me
                .visits
                .iter()
                .any(|visit| sorted(visit.clone()) != expected)
        {
            return Err(assertion(format!(
                "Visits listed {}, expected {} in some order",
                lists(&me.visits),
                strings(&expected)
            )));
        }
        Ok(())
    })
}

fn kw_orders_seen(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let count = py::int(args.get("count")?)?;
    on(ctx, |me, ctx| {
        let orders = orders(&me.visits);
        if (orders.len() as i64) < count {
            return Err(assertion(format!(
                "{} visits showed {} order(s): {}",
                me.visits.len(),
                orders.len(),
                orders_repr(&orders)
            )));
        }
        ctx.info(format!(
            "{} visits showed {} different orders.",
            me.visits.len(),
            orders.len()
        ));
        Ok(())
    })
}

fn kw_candidates_one_order(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let text = args.string("names")?;
    let expected = sorted(names(&text));
    on(ctx, |me, _| {
        let orders = orders(&me.visited_candidates);
        if orders.len() != 1 || sorted(orders[0].clone()) != expected {
            return Err(assertion(format!(
                "Visits listed the candidates as {}, expected {text} in one order",
                orders_repr(&orders)
            )));
        }
        Ok(())
    })
}

fn kw_candidate_orders(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let text = args.string("names")?;
    let count = py::int(args.get("count")?)?;
    let expected = sorted(names(&text));
    on(ctx, |me, ctx| {
        let orders = orders(&me.visited_candidates);
        if orders.iter().any(|order| sorted(order.clone()) != expected) {
            return Err(assertion(format!(
                "Visits listed the candidates as {}, expected {text}",
                orders_repr(&orders)
            )));
        }
        if (orders.len() as i64) < count {
            return Err(assertion(format!(
                "{} visits showed {} candidate order(s)",
                me.visited_candidates.len(),
                orders.len()
            )));
        }
        ctx.info(format!(
            "{} visits showed {} candidate orders.",
            me.visited_candidates.len(),
            orders.len()
        ));
        Ok(())
    })
}

fn kw_check_pages(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let pages = args.string("pages")?;
    let expected: Vec<Vec<String>> = pages.split(" then ").map(names).collect();
    on(ctx, |me, _| {
        if me.pages != expected {
            return Err(assertion(format!(
                "The voting pages showed {}, expected {}",
                lists(&me.pages),
                lists(&expected)
            )));
        }
        Ok(())
    })
}

fn kw_check_landing(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let place = args.string("place")?;
    on(ctx, |me, _| {
        let landed = me.landed.as_ref().ok_or_else(|| {
            Failure::fail("AttributeError: 'BallotLayout' object has no attribute 'landed'")
        })?;
        if *landed != place {
            return Err(assertion(format!("Back led to {landed}, expected {place}")));
        }
        Ok(())
    })
}

/// The challenged ballot's selection by contest name, every contest decoding
/// as neither blank nor invalid.
///
/// # Errors
/// When a decoded contest is blank or invalid, or an id is unknown.
pub fn challenged_selection(
    audit: &Json,
    contests: &Map<String, Json>,
    names: &std::collections::BTreeMap<String, Json>,
) -> Result<Map<String, Json>, Failure> {
    let mut actual = Map::new();
    for contest in py::list(py::at(audit, "contests")?)? {
        let mut chosen = Vec::new();
        for id in py::list(py::at(contest, "selected_candidate_ids")?)? {
            let id = py::str(id);
            chosen.push(py::str(names.get(&id).ok_or_else(|| py::key_error(&id))?));
        }
        let contest_id = py::str(py::at(contest, "contest_id")?);
        let contest_name = || -> Result<String, Failure> {
            Ok(py::str(
                contests
                    .get(&contest_id)
                    .ok_or_else(|| py::key_error(&contest_id))?,
            ))
        };
        if !chosen.is_empty() {
            actual.insert(contest_name()?, json!(sorted(chosen)));
        }
        let flagged = ["is_explicit_invalid", "is_blank_ballot", "invalid_errors"]
            .iter()
            .map(|key| py::at(contest, key))
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .any(|value| !is_falsy(value));
        if flagged {
            return Err(assertion(format!(
                "{} decodes as blank or invalid",
                contest_name()?
            )));
        }
    }
    Ok(actual)
}

/// `selection` reads "Alice in Council seats, Dan in Board seats": the
/// candidates by contest name, each list sorted.
pub fn expected_selection(selection: &str) -> Map<String, Json> {
    let mut expected: Vec<(String, Vec<String>)> = Vec::new();
    for part in names(selection) {
        let (candidate, contest) = part.split_once(" in ").unwrap_or((part.as_str(), ""));
        let (candidate, contest) = (candidate.trim().to_string(), contest.trim().to_string());
        match expected.iter_mut().find(|(name, _)| *name == contest) {
            Some((_, chosen)) => chosen.push(candidate),
            None => expected.push((contest, vec![candidate])),
        }
    }
    expected
        .into_iter()
        .map(|(contest, chosen)| (contest, json!(sorted(chosen))))
        .collect()
}

fn kw_check_selection(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let selection = args.string("selection")?;
    let audit =
        ctx.with_library::<PortalVoter, _>("PortalVoter", |voter, _| voter.audit().cloned())??;
    with_target(ctx, |election, ctx| {
        let contests: Map<String, Json> = election
            .stored_rows("contest", "id presentation")?
            .iter()
            .map(|row| {
                Ok((
                    py::str(py::at(row, "id")?),
                    english_name(row).unwrap_or(Json::Null),
                ))
            })
            .collect::<Result<_, Failure>>()?;
        let expected = expected_selection(&selection);
        let actual = challenged_selection(&audit, &contests, &election.names)?;
        if !py::eq(
            &Json::Object(actual.clone()),
            &Json::Object(expected.clone()),
        ) {
            return Err(assertion(format!(
                "The challenged ballot selects {}, expected {}",
                repr(&Json::Object(actual)),
                repr(&Json::Object(expected))
            )));
        }
        ctx.info(format!(
            "The challenged ballot selects the stored candidate ids of {}.",
            repr(&Json::Object(expected))
        ));
        Ok(Value::None)
    })
}

/// The keywords that drive the voter's page: the browser driver adds them here
/// (see [`super::browser`]). Until then they stay pending.
fn page_keywords() -> Vec<KeywordDef> {
    Vec::new()
}

/// The library definition.
pub fn library() -> LibraryDef {
    let mut keywords = vec![
        KeywordDef::native("a second contest \"${name}\" for ${names}", &[], kw_add_contest),
        KeywordDef::native(
            "a second election \"${election}\" with a contest \"${contest}\" for ${names}",
            &[],
            kw_add_election,
        ),
        KeywordDef::native(
            "the administrator prepares the event and opens online voting in every election",
            &[],
            kw_prepare_all,
        ),
        KeywordDef::native(
            "the contest ${contest} offers an explicit invalid option \"${name}\"",
            &[],
            kw_invalid_option,
        ),
        KeywordDef::native("every visit should list", &["*titles"], kw_every_visit),
        KeywordDef::native("every visit should list, in any order", &["*titles"], kw_every_visit_unordered),
        KeywordDef::native(
            "the visits should have shown at least ${count:\\d+} different orders",
            &[],
            kw_orders_seen,
        ),
        KeywordDef::native(
            "every visit should list the candidates ${names} in one order",
            &[],
            kw_candidates_one_order,
        ),
        KeywordDef::native(
            "the visits should have listed the candidates ${names} in at least ${count:\\d+} different orders",
            &[],
            kw_candidate_orders,
        ),
        KeywordDef::native("the voting pages should have shown ${pages}", &[], kw_check_pages),
        KeywordDef::native("the voter should be on ${place}", &[], kw_check_landing),
        KeywordDef::native(
            "the challenged ballot should select exactly ${selection}",
            &[],
            kw_check_selection,
        ),
    ];
    keywords.extend(page_keywords());
    LibraryDef {
        name: "BallotLayout".into(),
        scope: Scope::Test,
        create: || Box::new(BallotLayout::default()),
        keywords,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn election() -> BatteryElection {
        BatteryElection {
            document: fixtures::council_event("http://localhost:3000", "t").expect("fixture"),
            ..BatteryElection::default()
        }
    }

    fn candidates_of(election: &BatteryElection, contest: &Json) -> Vec<Json> {
        election.document["candidates"]
            .as_array()
            .expect("candidates")
            .iter()
            .filter(|c| c["contest_id"] == contest["id"])
            .map(|c| english_name(c).unwrap_or(Json::Null))
            .collect()
    }

    #[test]
    fn a_second_contest_has_its_own_ids_area_link_and_candidates() {
        let mut election = election();
        let index = add_contest(&mut election, "Board seats", "Dan, Erin").expect("added");
        let document = &election.document;
        let (first, second) = (&document["contests"][0], &document["contests"][index]);
        assert_ne!(first["id"], second["id"]);
        assert_eq!(english_name(second), Some(json!("Board seats")));
        assert!(second["external_id"]
            .as_str()
            .expect("external id")
            .ends_with("-2"));
        let links: Vec<&Json> = document["area_contests"]
            .as_array()
            .expect("links")
            .iter()
            .filter(|link| link["contest_id"] == second["id"])
            .collect();
        assert_eq!(links.len(), 1);
        assert_eq!(
            candidates_of(&election, second),
            vec![json!("Dan"), json!("Erin")]
        );
        let added = &election.document["candidates"]
            .as_array()
            .expect("candidates")
            .last()
            .cloned()
            .expect("one");
        assert_eq!(added["type"], Json::Null);
        assert_eq!(
            election.overlay.last().cloned(),
            Some((
                "contest Board seats".into(),
                "(added)".into(),
                Some(json!("candidates Dan, Erin"))
            ))
        );
    }

    #[test]
    fn a_second_election_has_its_own_external_id_contest_and_candidates() {
        let mut election = election();
        let (second, contest) =
            add_election(&mut election, "Board", "Board seats", "Dan").expect("added");
        let document = &election.document;
        assert_eq!(
            document["contests"][contest]["election_id"],
            document["elections"][second]["id"]
        );
        assert_ne!(
            document["elections"][0]["external_id"],
            document["elections"][second]["external_id"]
        );
        assert_eq!(
            english_name(&document["elections"][second]),
            Some(json!("Board"))
        );
    }

    #[test]
    fn an_explicit_invalid_option_joins_the_named_contest() {
        let mut election = election();
        let contest_id = election.document["contests"][0]["id"].clone();
        let index = new_candidate(&mut election, &contest_id, "Invalid vote").expect("added");
        let candidate = &election.document["candidates"][index];
        assert_eq!(candidate["contest_id"], contest_id);
        assert!(candidate["presentation"]
            .get("is_explicit_invalid")
            .is_none());
    }

    #[test]
    fn the_challenged_selection_is_read_by_contest() {
        let audit = json!({"contests": [
            {"contest_id": "c1", "selected_candidate_ids": ["a"], "is_explicit_invalid": false,
             "is_blank_ballot": false, "invalid_errors": []},
            {"contest_id": "c2", "selected_candidate_ids": ["d"], "is_explicit_invalid": false,
             "is_blank_ballot": false, "invalid_errors": []},
        ]});
        let contests: Map<String, Json> = [("c1", "Council seats"), ("c2", "Board seats")]
            .into_iter()
            .map(|(k, v)| (k.into(), json!(v)))
            .collect();
        let names = [("a", "Alice"), ("d", "Dan")]
            .into_iter()
            .map(|(k, v)| (k.to_string(), json!(v)))
            .collect();
        let actual = challenged_selection(&audit, &contests, &names).expect("read");
        let expected = expected_selection("Dan in Board seats, Alice in Council seats");
        assert!(py::eq(&Json::Object(actual), &Json::Object(expected)));
        let extra = expected_selection("Alice in Council seats");
        assert_eq!(repr(&Json::Object(extra)), "{'Council seats': ['Alice']}");
        let mut invalid = audit;
        invalid["contests"][1]["invalid_errors"] = json!(["e"]);
        assert_eq!(
            challenged_selection(&invalid, &contests, &names)
                .expect_err("invalid")
                .message,
            "Board seats decodes as blank or invalid"
        );
    }

    #[test]
    fn orders_are_python_sets_of_tuples() {
        let visits = vec![
            vec!["b".to_string(), "a".to_string()],
            vec!["a".to_string()],
            vec!["b".to_string(), "a".to_string()],
        ];
        let orders = orders(&visits);
        assert_eq!(orders.len(), 2);
        assert_eq!(orders_repr(&orders), "[('a',), ('b', 'a')]");
        assert_eq!(
            names(" Alice, ,Bob "),
            vec!["Alice".to_string(), "Bob".to_string()]
        );
        assert_eq!(
            status_values(
                &[
                    json!({"status": null}),
                    json!({"status": {"voting_status": "OPEN"}})
                ],
                "voting_status"
            )
            .expect("statuses"),
            vec![Json::Null, json!("OPEN")]
        );
    }
}
