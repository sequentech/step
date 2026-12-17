// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `BallotLayout`: what the voting portal shows for read-back-only ballot
//! presentation fields. Ported from
//! `scripts/e2e/robot/battery/portal/BallotLayout.py`.
//!
//! Fixture steps extend the case's own event before import (a second contest,
//! an explicit invalid option), or the shared event being built
//! ([`super::shared_events`]); page steps read the start and voting screens of
//! the browser session `PortalVoter` opened and record what they saw in this
//! library's state, which the checks below compare.

use std::collections::BTreeSet;

use serde_json::{json, Map, Value as Json};

use super::battery_election::BatteryElection;
use super::browser::{flat, page_of, seconds, texts, voter_page, Page};
use super::journeys::client::env;
use super::journeys::client::wait_until;
use super::observations::tuples_repr;
use super::portal_voter::{self, PortalVoter};
use super::py::{self, assertion, repr, repr_str};
use super::settings::{english_name, is_falsy};
use super::shared_events::with_target;
use super::{fixtures, product, voter_options};
use crate::browser::session::{self, the_one, Elements, Surface, ACTION_MS, TRANSITION_MS};
use crate::browser::{Filter, Locator, TextMatch, Viewport, Wait, WaitFor, WaitState};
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
/// The voting screen's rendered contest: what a check of what the voting screen
/// lacks waits for first.
pub const VOTING_CONTEST: &str = ".voting-screen .contest";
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
    Ok(slate_applied_for(product::is_ovcs()?))
}

/// [`slate_applied`] on OVCS (`ovcs`) or release-10.1.
pub fn slate_applied_for(ovcs: bool) -> &'static str {
    if ovcs {
        ".slate-apply-status"
    } else {
        ".slate-applied-notice-text"
    }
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

// ----- Page keywords ---------------------------------------------------------------------------

/// The page of an element whose box and outermost hidden ancestor it describes.
pub const HIDDEN_BY: &str = r#"(element) => {
    const box = element.getBoundingClientRect();
    let hider = null;
    for (let node = element; node; node = node.parentElement) {
        const style = getComputedStyle(node);
        if (style.display === "none" || style.visibility !== "visible") {
            hider = `${node.tagName.toLowerCase()}.${[...node.classList].filter((c) => !c.startsWith("css-")).join(".")}`
                + ` (display ${style.display}, visibility ${style.visibility})`;
        }
    }
    return `its box is ${Math.round(box.width)}x${Math.round(box.height)}, outermost hidden ancestor ${hider || "none"}`;
}"#;

fn first_visible<'a>(page: &Page, choices: &[(&'a str, &str)]) -> Result<&'a str, Failure> {
    session::first_visible(page, choices, TRANSITION_MS)
}

/// Runs a page keyword with this library's state and the voter's page.
fn on_page(
    ctx: &mut Ctx<'_>,
    f: impl FnOnce(&mut BallotLayout, &Page, &mut Ctx<'_>) -> Result<(), Failure>,
) -> KwResult {
    let page = voter_page(ctx)?;
    on(ctx, |me, ctx| f(me, &page, ctx))
}

/// Runs a page keyword that keeps no state.
/// How many elements match `selector` once the view `anchor` shows and its
/// render settled ([`voter_options::settle`]): the browser layer reads a
/// selector once, so what a view lacks is read only from the rendered view,
/// never from the screen before it.
///
/// # Errors
/// When the view does not show, or the driver's error.
pub(crate) fn count_settled<S: Surface>(
    page: &S,
    anchor: &str,
    selector: &str,
) -> Result<usize, Failure> {
    voter_options::settle(page, anchor)?;
    Ok(page.locator(selector).count()?)
}

/// The texts of `selector` once the view `anchor` shows and its render settled.
///
/// # Errors
/// See [`count_settled`].
pub(crate) fn texts_settled<S: Surface>(
    page: &S,
    anchor: &str,
    selector: &str,
) -> Result<Vec<String>, Failure> {
    voter_options::settle(page, anchor)?;
    texts(page, selector)
}

fn with_page(
    ctx: &mut Ctx<'_>,
    f: impl FnOnce(&Page, &mut Ctx<'_>) -> Result<(), Failure>,
) -> KwResult {
    let page = voter_page(ctx)?;
    f(&page, ctx).map(|()| Value::None)
}

fn kw_election_list(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let expected = titles(args);
    with_page(ctx, |page, _| {
        first_visible(page, &[("list", ELECTION_TITLE)])?;
        let actual = texts(page, ELECTION_TITLE)?;
        if actual != expected {
            return Err(assertion(format!(
                "The election list reads {}, expected {}",
                strings(&actual),
                strings(&expected)
            )));
        }
        Ok(())
    })
}

/// The election cards titled exactly `title`.
fn election_items(page: &Page, title: &str) -> Locator {
    page.locator(ELECTION_ITEM)
        .filter(Filter::default().has(page.locator_with(
            ".election-title",
            Filter::default().has_text(TextMatch::trimmed_exact(title)),
        )))
}

/// "the voter opens the election \"${title}\"": its card's vote button, then
/// the start screen.
///
/// # Errors
/// When not exactly one election has the title, or the start screen does not appear.
pub fn open_election(page: &Page, title: &str) -> Result<(), Failure> {
    let item = election_items(page, title);
    let count = item.count()?;
    if count != 1 {
        return Err(assertion(format!(
            "{count} elections are titled {}",
            repr_str(title)
        )));
    }
    item.locator(".click-to-vote-button").click()?;
    first_visible(page, &[("start", START_BUTTON)])?;
    Ok(())
}

fn kw_open_election(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let title = args.string("title")?;
    with_page(ctx, |page, _| open_election(page, &title))
}

fn kw_kiosk_sign_in(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    // The portal signs in with the `voting-portal-kiosk` client when the login
    // address carries `kiosk` (voting-portal AuthContextProvider.tsx:173-215); with
    // KIOSK_VOTING_PORTAL_URL and KIOSK_KEYCLOAK_URL empty it stays on the same
    // portal and Keycloak (global-settings.json:8-9, utils/kioskUrls.ts:5-30).
    let (page, language) = ctx.with_library::<PortalVoter, _>("PortalVoter", |voter, _| {
        Ok::<_, Failure>((page_of(&voter.page, "goto")?, voter.language.clone()))
    })??;
    let (username, event) = with_target(ctx, |election, _| {
        Ok((election.voter(1)?, election.event()?))
    })?;
    let tenant = env("SUPER_ADMIN_TENANT_ID")?;
    let portal = env("VOTING_PORTAL_URL")?.trim_end_matches('/').to_string();
    page.goto(&format!(
        "{portal}/tenant/{tenant}/event/{event}/login?kiosk&lang={language}"
    ))?;
    if first_visible(&page, &[("login", "#kc-login"), ("chooser", ELECTION_ITEM)])? == "login" {
        // The synthetic census sets each voter's password to the username.
        session::keycloak_login(&page, &[("username", &username)], &username)?;
    }
    first_visible(&page, &[("chooser", ELECTION_ITEM)])?;
    let client = page.evaluate("() => new URLSearchParams(window.location.search).has('kiosk')")?;
    ctx.info(format!(
        "Signed in through the kiosk entry; the election list address keeps kiosk: {}",
        py::str(&client)
    ));
    Ok(Value::None)
}

/// The one election card titled exactly `title`.
fn election_item(page: &Page, title: &str) -> Result<Locator, Failure> {
    the_one(
        &election_items(page, title),
        &format!("The election {}", repr_str(title)),
    )
}

fn kw_check_listed(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    // Both the status label and the vote button on this election card. OVCS reads
    // Open, Paused, Closed or Not started (ui-essentials SelectElection.tsx:382-392);
    // release 10.1 only Open or Closed (SelectElection.tsx:367-368).
    let title = args.string("title")?;
    let state = args.string("state")?;
    let buttons = args.string("buttons")?;
    with_page(ctx, |page, _| {
        let item = election_item(page, &title)?;
        let shown = item
            .locator(".election-open-status")
            .inner_text()?
            .trim()
            .to_string();
        let count = item.locator(".click-to-vote-button").count()?;
        let offered = match count {
            1 => "a".to_string(),
            0 => "no".to_string(),
            other => other.to_string(),
        };
        if (shown.as_str(), offered.as_str()) != (state.as_str(), buttons.as_str()) {
            return Err(assertion(format!(
                "{title} is listed as {shown} with {offered} vote button, expected {state} with {buttons} vote button"
            )));
        }
        Ok(())
    })
}

fn kw_check_listed_status(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    // Open or Closed follows the channel and voting status only, not the voter's casts.
    let title = args.string("title")?;
    let state = args.string("state")?;
    with_page(ctx, |page, _| {
        let item = election_item(page, &title)?;
        let shown = item
            .locator(".election-open-status")
            .inner_text()?
            .trim()
            .to_string();
        if shown != state {
            return Err(assertion(format!(
                "{title} shows the status {shown}, expected {state}"
            )));
        }
        Ok(())
    })
}

fn kw_start_title(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let text = args.string("text")?;
    with_page(ctx, |page, _| {
        let actual = page.locator(START_TITLE).inner_text()?.trim().to_string();
        if actual != text {
            return Err(assertion(format!(
                "The start screen title reads {}, expected {}",
                repr_str(&actual),
                repr_str(&text)
            )));
        }
        Ok(())
    })
}

/// Fails unless the texts under `selector` are exactly `[text]`, with `what`.
fn one_text(page: &Page, selector: &str, text: &str, what: &str) -> Result<(), Failure> {
    let actual = texts(page, selector)?;
    if actual != [text] {
        return Err(assertion(format!(
            "{what} reads {}, expected {}",
            strings(&actual),
            py::repr_list(&[text])
        )));
    }
    Ok(())
}

fn kw_start_description(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let text = args.string("text")?;
    with_page(ctx, |page, _| {
        one_text(
            page,
            START_DESCRIPTION,
            &text,
            "The start screen description",
        )
    })
}

fn kw_declaration_required(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with_page(ctx, |page, _| {
        if !page.locator(DECLARATION).is_visible()? {
            return Err(assertion("No declaration checkbox on the start screen"));
        }
        if page.locator(START_BUTTON).is_enabled()? {
            return Err(assertion(
                "Start Voting is enabled before the declaration is ticked",
            ));
        }
        Ok(())
    })
}

fn kw_no_declaration(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with_page(ctx, |page, _| {
        if count_settled(page, START_BUTTON, DECLARATION)? > 0 {
            return Err(assertion("The start screen shows a declaration checkbox"));
        }
        if !page.locator(START_BUTTON).is_enabled()? {
            return Err(assertion("Start Voting is disabled"));
        }
        Ok(())
    })
}

fn kw_page_contests(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let expected = names(&args.string("titles")?);
    with_page(ctx, |page, _| {
        let actual = texts(page, VOTING_CONTEST_TITLE)?;
        if actual != expected {
            return Err(assertion(format!(
                "The voting page shows {}, expected {}",
                strings(&actual),
                strings(&expected)
            )));
        }
        Ok(())
    })
}

fn kw_contest_description(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let text = args.string("text")?;
    with_page(ctx, |page, _| {
        one_text(page, CONTEST_DESCRIPTION, &text, "The contest description")
    })
}

fn kw_no_contest_description(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with_page(ctx, |page, _| {
        let actual = texts_settled(page, VOTING_CONTEST, CONTEST_DESCRIPTION)?;
        if !actual.is_empty() {
            return Err(assertion(format!(
                "The contest description reads {}, expected none",
                strings(&actual)
            )));
        }
        Ok(())
    })
}

fn kw_checkbox_shape(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let shape = args.string("shape")?;
    with_page(ctx, |page, _| {
        let items = page.locator(VOTING_ITEM);
        let total = items.count()?;
        let mut rounded = 0;
        for index in 0..total {
            if items.nth(index as i64).locator(ROUND_ICON).count()? > 0 {
                rounded += 1;
            }
        }
        let actual = if total > 0 && rounded == total {
            "round".to_string()
        } else if rounded == 0 {
            "square".to_string()
        } else {
            format!("mixed ({rounded} of {total} round)")
        };
        if actual != shape {
            return Err(assertion(format!(
                "The candidates show {actual} checkboxes, expected {shape}"
            )));
        }
        Ok(())
    })
}

fn kw_columns(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let count = args.string("count")?;
    with_page(ctx, |page, _| {
        let singles = the_one(&page.locator(SINGLES), "The candidate list")?;
        let actual = singles.evaluate("element => getComputedStyle(element).columnCount")?;
        if actual != Json::String(count.clone()) {
            return Err(assertion(format!(
                "The candidates are laid out with column-count {}, expected {count}",
                py::str(&actual)
            )));
        }
        Ok(())
    })
}

fn kw_visit_voting_screen(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    // Record the list headings and candidates, then go back to the start screen and start again.
    let times: usize = args.string("times")?.parse().map_err(py::value_error)?;
    on_page(ctx, |me, page, ctx| {
        me.visits.clear();
        me.visited_candidates.clear();
        for visit in 0..times {
            if visit > 0 {
                page.locator(BACK).click()?;
                first_visible(page, &[("start", START_BUTTON)])?;
                portal_voter::start_voting(page)?;
            }
            first_visible(page, &[("lists", LIST_TITLE)])?;
            me.visits.push(texts(page, LIST_TITLE)?);
            me.visited_candidates
                .push(texts(page, &format!("{VOTING_ITEM} {ITEM_TITLE}"))?);
        }
        ctx.info(format!("List headings per visit: {}", lists(&me.visits)));
        ctx.info(format!(
            "Candidates per visit: {}",
            lists(&me.visited_candidates)
        ));
        Ok(())
    })
}

fn kw_select_through_pages(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let names = args.string("names")?;
    on_page(ctx, |me, page, ctx| {
        select_through_pages(me, page, ctx, &names, TRANSITION_MS)
    })
}

/// "the voter selects ${names} on each page until the review": on each voting
/// page marks the named candidates it offers, checks that every one of them is
/// still marked before Next, and at the review checks that every name was
/// offered. `timeout_ms` bounds the wait after each Next.
///
/// # Errors
/// When a mark does not hold, a warning appears, a name was never offered, or
/// no review appears after ten pages.
pub fn select_through_pages(
    me: &mut BallotLayout,
    page: &Page,
    ctx: &mut Ctx<'_>,
    names_text: &str,
    timeout_ms: f64,
) -> Result<(), Failure> {
    let mut walk = OnPage {
        page,
        ctx,
        timeout_ms,
    };
    walk_pages(me, page, &mut walk, names_text)
}

/// What the page walk does beyond reading and marking the voting page: Next and
/// what it leads to, and what its failures describe.
pub trait Walk {
    /// Presses Next and returns what it led to (see [`after_next`]).
    ///
    /// # Errors
    /// When Next cannot be pressed or nothing changes.
    fn next(&mut self, contests: &[String]) -> Result<&'static str, Failure>;
    /// The validation dialog shown at Next.
    fn warning(&mut self) -> String;
    /// [`selection_controls`].
    ///
    /// # Errors
    /// The driver's error.
    fn controls(&mut self) -> Result<String, Failure>;
    /// [`published_contests`].
    fn published(&mut self) -> String;
    /// Logs `message`.
    fn info(&mut self, message: String);
}

/// The walk on the voter's page.
struct OnPage<'a, 'c> {
    page: &'a Page,
    ctx: &'a mut Ctx<'c>,
    timeout_ms: f64,
}

impl Walk for OnPage<'_, '_> {
    fn next(&mut self, contests: &[String]) -> Result<&'static str, Failure> {
        session::click(self.page, NEXT, "Next on the voting page", ACTION_MS)?;
        after_next(self.page, contests, self.timeout_ms)
    }
    fn warning(&mut self) -> String {
        session::shown(self.page, NEXT_WARNING)
    }
    fn controls(&mut self) -> Result<String, Failure> {
        selection_controls(self.page)
    }
    fn published(&mut self) -> String {
        published_contests(self.ctx)
    }
    fn info(&mut self, message: String) {
        self.ctx.info(message);
    }
}

/// [`select_through_pages`] on `page`, with Next and the descriptions from `walk`.
fn walk_pages<P: Surface>(
    me: &mut BallotLayout,
    page: &P,
    walk: &mut impl Walk,
    names_text: &str,
) -> Result<(), Failure> {
    let wanted: BTreeSet<String> = names(names_text).into_iter().collect();
    me.pages.clear();
    let mut offered: Vec<String> = Vec::new();
    let mut marked: BTreeSet<String> = BTreeSet::new();
    for _ in 0..10 {
        me.pages.push(texts(page, VOTING_CONTEST_TITLE)?);
        let items = page.locator(VOTING_ITEM);
        let mut here: Vec<(String, P::Found)> = Vec::new();
        for index in 0..items.count()? {
            let item = items.nth(index);
            let title = item.locator(ITEM_TITLE);
            let name = title.inner_text()?.trim().to_string();
            offered.push(name.clone());
            if !wanted.contains(&name) {
                continue;
            }
            here.retain(|(known, _)| *known != name);
            here.push((name.clone(), item.clone()));
            if !item.locator(ITEM_INPUT).is_checked()? {
                title.click()?;
                if !item.locator(ITEM_INPUT).is_checked()? {
                    return Err(assertion(format!(
                        "Could not select {name}; {}",
                        walk.controls()?
                    )));
                }
            }
        }
        let mut kept = BTreeSet::new();
        for (name, item) in &here {
            if item.locator(ITEM_INPUT).is_checked()? {
                kept.insert(name.clone());
            }
        }
        let here_names: BTreeSet<String> = here.iter().map(|(name, _)| name.clone()).collect();
        if kept != here_names {
            let kept_text = kept.iter().cloned().collect::<Vec<_>>().join(", ");
            return Err(assertion(format!(
                "After marking {} only {} stayed marked; {}",
                here_names.iter().cloned().collect::<Vec<_>>().join(", "),
                if kept_text.is_empty() {
                    "nobody".to_string()
                } else {
                    kept_text
                },
                walk.controls()?
            )));
        }
        marked.extend(kept);
        let contests = me.pages.last().cloned().unwrap_or_default();
        match walk.next(&contests)? {
            "warning" => {
                return Err(assertion(format!(
                    "A warning appeared at Next: {}",
                    walk.warning()
                )))
            }
            "review" => {
                walk.info(format!("Voting pages: {}", lists(&me.pages)));
                let missing: Vec<String> = wanted.difference(&marked).cloned().collect();
                if !missing.is_empty() {
                    return Err(assertion(format!(
                        "{} never appeared on the voting pages, which offered {}; {}",
                        missing.join(", "),
                        strings(&offered),
                        walk.published()
                    )));
                }
                return Ok(());
            }
            _ => {}
        }
    }
    Err(assertion(
        "The review did not appear after ten voting pages",
    ))
}

/// The contests on the page as the voter sees them: maximum, minimum and the
/// kind of control each candidate has (Question.tsx renders data-min and
/// data-max on the title).
fn selection_controls(page: &Page) -> Result<String, Failure> {
    let mut described = Vec::new();
    for contest in page.locator(".voting-screen .contest").all()? {
        let title = contest
            .locator(".contest-title-text")
            .inner_text()?
            .trim()
            .to_string();
        let limits = contest.locator(".contest-title");
        let attribute = |name: &str| -> Result<String, Failure> {
            Ok(limits.get_attribute(name)?.unwrap_or_else(|| "None".into()))
        };
        let kinds: BTreeSet<String> = py::list(
            &contest
                .locator(ITEM_INPUT)
                .evaluate_all("(inputs) => inputs.map((i) => i.type)")?,
        )?
        .iter()
        .map(py::str)
        .collect();
        described.push(format!(
            "{} min {} max {} with controls {}",
            repr_str(&title),
            attribute("data-min")?,
            attribute("data-max")?,
            py::repr_list(&kinds.into_iter().collect::<Vec<_>>())
        ));
    }
    Ok(format!("the page shows {}", described.join("; ")))
}

/// What the published ballot styles say of each contest: maximum, per-type
/// limit, list and subtype of each candidate, and the configured list
/// presentation.
fn published_contests(ctx: &mut Ctx<'_>) -> String {
    let styles = match ctx
        .with_library::<BatteryElection, _>("BatteryElection", |election, _| {
            election.published_styles().map_err(Failure::from)
        })
        .and_then(|styles| styles)
    {
        Ok(styles) => styles,
        Err(error) => {
            return format!(
                "the published ballot styles could not be read ({})",
                py::exception_parts(&error).0
            )
        }
    };
    describe_published(&styles).unwrap_or_else(|error| {
        format!(
            "the published ballot styles could not be read ({})",
            py::exception_parts(&error).0
        )
    })
}

/// [`published_contests`]' reading of the styles.
fn describe_published(styles: &[Json]) -> Result<String, Failure> {
    let get = |value: &Json, key: &str| value.get(key).cloned().unwrap_or(Json::Null);
    let mut described = Vec::new();
    for style in styles {
        for contest in py::list(py::at(py::at(style, "ballot_eml")?, "contests")?)? {
            let presentation = contest
                .get("presentation")
                .filter(|value| !is_falsy(value))
                .cloned()
                .unwrap_or_else(|| json!({}));
            let candidates: Vec<String> = contest
                .get("candidates")
                .and_then(Json::as_array)
                .map(|candidates| {
                    candidates
                        .iter()
                        .map(|candidate| {
                            let subtype = candidate
                                .get("presentation")
                                .filter(|value| !is_falsy(value))
                                .map_or(Json::Null, |presentation| get(presentation, "subtype"));
                            format!(
                                "{} (type {}, subtype {})",
                                py::str(&english_name(candidate).unwrap_or(Json::Null)),
                                py::str(&get(candidate, "candidate_type")),
                                py::str(&subtype)
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            described.push(format!(
                "{} max_votes {}, max_selections_per_type {}, types_presentation {}, candidates {}",
                repr(&english_name(contest).unwrap_or(Json::Null)),
                py::str(&get(contest, "max_votes")),
                py::str(&get(&presentation, "max_selections_per_type")),
                py::dumps(&get(&presentation, "types_presentation")),
                candidates.join(", ")
            ));
        }
    }
    Ok(format!(
        "the published contests are {}",
        described.join("; ")
    ))
}

/// Waits for what Next leads to: the review, a validation dialog, or the next
/// page, whose contests differ (VotingScreen.tsx handleNext). The voting page
/// and its Next button stay on screen while the ballot is encrypted for the
/// review, so Next being visible is not an outcome.
///
/// # Errors
/// When nothing changes within `timeout_ms`, or the driver fails.
pub fn after_next<P: Surface>(
    page: &P,
    contests: &[String],
    timeout_ms: f64,
) -> Result<&'static str, Failure> {
    let deadline = page.monotonic() + timeout_ms / 1000.0;
    while page.monotonic() < deadline {
        if page.locator(REVIEW_CAST).first().is_visible()? {
            return Ok("review");
        }
        if page.locator(NEXT_WARNING).first().is_visible()? {
            return Ok("warning");
        }
        let shown = texts(page, VOTING_CONTEST_TITLE)?;
        if !shown.is_empty() && shown != contests && page.locator(NEXT).first().is_visible()? {
            return Ok("page");
        }
        page.wait_for_timeout(250.0)?;
    }
    Err(assertion(format!(
        "Next stayed on the voting page of {} for {}s; the page shows {}",
        strings(contests),
        seconds(timeout_ms),
        page.shown(NEXT)
    )))
}

fn kw_review_repeats_pages(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    // OVCS draws a random contest order once per ballot and browser session and the
    // review repeats it (voting-portal services/ContestsOrder.ts:38-53, :66-71).
    on_page(ctx, |me, page, ctx| {
        let shown: Vec<String> = me.pages.iter().flatten().cloned().collect();
        let actual = texts(page, ".review-screen .contest .contest-title-text")?;
        if shown.is_empty() || actual != shown {
            return Err(assertion(format!(
                "The review lists {}, the voting pages showed {}",
                strings(&actual),
                strings(&shown)
            )));
        }
        ctx.info(format!(
            "The review repeats the voting pages' order {}.",
            strings(&shown)
        ));
        Ok(())
    })
}

fn kw_go_back(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on_page(ctx, |me, page, _| {
        page.locator(BACK).click()?;
        me.landed = Some(
            first_visible(
                page,
                &[
                    ("the start screen", START_BUTTON),
                    ("the election list", CLICK_TO_VOTE),
                ],
            )?
            .to_string(),
        );
        Ok(())
    })
}

fn kw_invalid_place(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let place = args.string("place")?;
    with_page(ctx, |page, _| {
        let top = texts_settled(page, VOTING_CONTEST, INVALID_TOP)?;
        let bottom = texts(page, INVALID_BOTTOM)?;
        let actual = match (top.is_empty(), bottom.is_empty()) {
            (false, true) => "top".to_string(),
            (true, false) => "bottom".to_string(),
            _ => format!("top {}, bottom {}", strings(&top), strings(&bottom)),
        };
        if actual != place {
            return Err(assertion(format!(
                "The explicit invalid option is at the {actual}, expected the {place}"
            )));
        }
        Ok(())
    })
}

fn kw_toggle(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let state = args.string("state")?;
    with_page(ctx, |page, _| {
        let toggles = page.locator(LIST_TOGGLE);
        let actual = if count_settled(page, VOTING_CONTEST, LIST_TOGGLE)? == 0 {
            "absent"
        } else {
            match toggles.first().get_attribute("aria-expanded")?.as_deref() {
                Some("true") => "expanded",
                Some("false") => "collapsed",
                Some(other) => return Err(py::key_error(other)),
                None => return Err(Failure::fail("KeyError: None")),
            }
        };
        if actual != state {
            return Err(assertion(format!(
                "The list toggle is {actual}, expected {state}"
            )));
        }
        Ok(())
    })
}

fn kw_candidate_visible(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let name = args.string("name")?;
    let state = args.string("state")?;
    with_page(ctx, |page, _| {
        candidate_visible(page, &name, &state, ACTION_MS)
    })
}

/// "${name} should be ${state} on the voting screen". Visible: waits, up to
/// `timeout_ms`, for the candidate itself to become visible, since an opening
/// list shows its panel before the candidate rows finish their transition.
/// Hidden: reads once, at a settled state, that the candidate is on the page,
/// that its own list's toggle reads aria-expanded false, and that the
/// candidate is not visible.
///
/// # Errors
/// When the candidate is not in the state, with what hides it.
pub fn candidate_visible<P: Surface>(
    page: &P,
    name: &str,
    state: &str,
    timeout_ms: f64,
) -> Result<(), Failure> {
    let title = page
        .locator_has_text(&format!("{VOTING_ITEM} {ITEM_TITLE}"), name)
        .first();
    if title.count()? == 0 {
        return Err(assertion(format!(
            "{name} is not on the voting screen, expected {state}"
        )));
    }
    if state == "visible" {
        return match title.wait_visible(timeout_ms) {
            Ok(()) => Ok(()),
            Err(error) if error.is_timeout() => Err(assertion(format!(
                "{name} stayed hidden for {}s, expected visible; {}",
                seconds(timeout_ms),
                visibility(page, &title)?
            ))),
            Err(error) => Err(error.into()),
        };
    }
    let toggle = title.locator(OWN_LIST_TOGGLE);
    let expanded = if toggle.count()? == 1 {
        toggle.get_attribute("aria-expanded")?
    } else {
        None
    };
    if expanded.as_deref() != Some("false") || title.is_visible()? {
        return Err(assertion(format!(
            "{name} is not hidden in a collapsed list; {}",
            visibility(page, &title)?
        )));
    }
    Ok(())
}

fn visibility<P: Surface>(page: &P, title: &P::Found) -> Result<String, Failure> {
    let mut expanded = Vec::new();
    for toggle in page.locator(LIST_TOGGLE).all()? {
        expanded.push(toggle.get_attribute("aria-expanded")?);
    }
    Ok(format!(
        "the list toggles read aria-expanded {}; {}",
        repr(&json!(expanded)),
        py::str(&title.evaluate(HIDDEN_BY)?)
    ))
}

fn kw_expand(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    // Press each collapsed list's toggle and wait until it reads aria-expanded true and
    // the panel it controls (aria-controls) is visible (ui-essentials
    // CandidatesList.tsx:196-216, :275-283). Only toggles reading false are pressed, so
    // an open list is never collapsed.
    with_page(ctx, |page, _| {
        let toggles = page.locator(LIST_TOGGLE);
        for index in 0..toggles.count()? {
            let toggle = toggles.nth(index as i64);
            if toggle.get_attribute("aria-expanded")?.as_deref() != Some("false") {
                continue;
            }
            toggle.click()?;
            let controls = toggle
                .get_attribute("aria-controls")?
                .unwrap_or_else(|| "None".into());
            let panel = page.locator(&format!("[id=\"{controls}\"]"));
            let opened = (|| -> Result<(), crate::browser::Error> {
                let handle = toggle.element_handle()?;
                page.wait_for_function(
                    "(toggle) => toggle.getAttribute('aria-expanded') === 'true'",
                    Some((&handle).into()),
                    Wait::default(),
                )?;
                panel.wait_for_with(WaitFor::default().state(WaitState::Visible))
            })();
            if let Err(error) = opened {
                return Err(assertion(format!(
                    "The candidate list did not open after its toggle was pressed ({}); \
                     the toggle reads aria-expanded {}, the page shows {}",
                    error.name,
                    toggle
                        .get_attribute("aria-expanded")?
                        .unwrap_or_else(|| "None".into()),
                    session::shown(page, LIST_TOGGLE)
                )));
            }
        }
        Ok(())
    })
}

fn kw_list_checkbox(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let verb = args.string("verb")?;
    with_page(ctx, |page, _| {
        let present = count_settled(page, VOTING_CONTEST, LIST_CHECKBOX)? > 0;
        if present != (verb == "have") {
            return Err(assertion(format!(
                "The list checkbox is {}",
                if present { "present" } else { "absent" }
            )));
        }
        Ok(())
    })
}

fn kw_list_titles(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let expected = titles(args);
    with_page(ctx, |page, _| {
        let actual = texts(page, LIST_TITLE)?;
        if actual != expected {
            return Err(assertion(format!(
                "List headings read {}, expected {}",
                strings(&actual),
                strings(&expected)
            )));
        }
        Ok(())
    })
}

fn kw_subtype_titles(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let expected = titles(args);
    with_page(ctx, |page, _| {
        let actual = texts(page, SUBTYPE_TITLE)?;
        if actual != expected {
            return Err(assertion(format!(
                "Subtype headings read {}, expected {}",
                strings(&actual),
                strings(&expected)
            )));
        }
        Ok(())
    })
}

fn kw_phone(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    // 390 px is below the theme's `sm` breakpoint (ui-essentials theme.ts:134, 750 px),
    // where SlateCandidateList offers its toggle.
    with_page(ctx, |page, _| {
        page.set_viewport_size(Viewport {
            width: PHONE.0,
            height: PHONE.1,
        })?;
        Ok(())
    })
}

fn slate_cards(page: &Page) -> Result<Locator, Failure> {
    first_visible(page, &[("slates", SLATE_CARD)])?;
    Ok(page.locator(SLATE_CARD))
}

fn kw_slate_lists(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let state = args.string("state")?;
    with_page(ctx, |page, ctx| {
        let cards = slate_cards(page)?;
        let mut seen = Vec::new();
        for index in 0..cards.count()? {
            let card = cards.nth(index as i64);
            let toggle = the_one(
                &card.locator(SLATE_TOGGLE),
                &format!("The candidate list toggle of slate {}", index + 1),
            )?;
            let expanded = toggle.get_attribute("aria-expanded")?;
            let visible = card.locator(SLATE_LIST).is_visible()?;
            seen.push(json!({
                "slate": card.get_attribute("data-slate-id")?,
                "aria-expanded": expanded,
                "list shown": visible,
            }));
        }
        let seen = Json::Array(seen);
        ctx.info(format!("Slate candidate lists: {}", repr(&seen)));
        let wanted = match state.as_str() {
            "collapsed" => ("false", false),
            "expanded" => ("true", true),
            other => return Err(py::key_error(other)),
        };
        let entries = py::list(&seen)?;
        let wrong = entries.iter().any(|entry| {
            (
                entry["aria-expanded"].as_str(),
                entry["list shown"].as_bool(),
            ) != (Some(wanted.0), Some(wanted.1))
        });
        if entries.is_empty() || wrong {
            return Err(assertion(format!(
                "Expected every slate list {state}; read {}",
                repr(&seen)
            )));
        }
        Ok(())
    })
}

fn kw_slate_cards(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    // Each card reads `<id> titled <name>`, in the order shown.
    let mut expected = Vec::new();
    for card in titles(args) {
        let Some((slate, name)) = card.split_once(" titled ") else {
            return Err(py::value_error(format!(
                "Write {} as '<id> titled <name>'",
                repr_str(&card)
            )));
        };
        expected.push(json!({"id": slate.trim(), "name": name.trim()}));
    }
    with_page(ctx, |page, _| {
        let located = slate_cards(page)?;
        let mut actual = Vec::new();
        for index in 0..located.count()? {
            let card = located.nth(index as i64);
            actual.push(json!({
                "id": card.get_attribute("data-slate-id")?,
                "name": card.locator(SLATE_NAME).inner_text()?.trim(),
            }));
        }
        if actual != expected {
            return Err(assertion(format!(
                "The slate cards read {}, expected {}",
                repr(&Json::Array(actual)),
                repr(&Json::Array(expected))
            )));
        }
        Ok(())
    })
}

fn kw_choose_slate(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let name = args.string("name")?;
    with_page(ctx, |page, ctx| {
        let card = the_one(
            &slate_cards(page)?.filter(Filter::default().has(page.locator_with(
                SLATE_NAME,
                Filter::default().has_text(TextMatch::trimmed_exact(&name)),
            ))),
            &format!("The slate card {}", repr_str(&name)),
        )?;
        card.locator(SLATE_APPLY).click()?;
        let applied = slate_applied()?;
        let status = if product::is_ovcs()? {
            card.locator(applied)
                .filter(Filter::default().has_text(TextMatch::regex(r"\S")))
        } else {
            page.locator(applied)
        };
        status.wait_for_with(WaitFor::default().timeout(TRANSITION_MS))?;
        ctx.info(format!(
            "Applied slate {name}: {}",
            flat(&status.inner_text()?)
        ));
        Ok(())
    })
}

/// The keywords that drive the voter's page.
fn page_keywords() -> Vec<KeywordDef> {
    vec![
        KeywordDef::native(
            "the election list should read",
            &["*titles"],
            kw_election_list,
        ),
        KeywordDef::native(
            "the voter opens the election \"${title}\"",
            &[],
            kw_open_election,
        ),
        KeywordDef::native(
            "the voter signs in through the kiosk entry",
            &[],
            kw_kiosk_sign_in,
        ),
        KeywordDef::native(
            "the election \"${title}\" should be listed as ${state} with ${buttons} vote button",
            &[],
            kw_check_listed,
        ),
        KeywordDef::native(
            "the election \"${title}\" should show the status ${state}",
            &[],
            kw_check_listed_status,
        ),
        KeywordDef::native(
            "the start screen title should read \"${text}\"",
            &[],
            kw_start_title,
        ),
        KeywordDef::native(
            "the start screen description should read \"${text}\"",
            &[],
            kw_start_description,
        ),
        KeywordDef::native(
            "the start screen should ask for the declaration before voting",
            &[],
            kw_declaration_required,
        ),
        KeywordDef::native(
            "the start screen should let the voter start without a declaration",
            &[],
            kw_no_declaration,
        ),
        KeywordDef::native(
            "the voting page should show the contests ${titles}",
            &[],
            kw_page_contests,
        ),
        KeywordDef::native(
            "the council contest description should read \"${text}\"",
            &[],
            kw_contest_description,
        ),
        KeywordDef::native(
            "the council contest should show no description",
            &[],
            kw_no_contest_description,
        ),
        KeywordDef::native(
            "the candidates should show ${shape} checkboxes",
            &[],
            kw_checkbox_shape,
        ),
        KeywordDef::native(
            "the candidate column count should be ${count}",
            &[],
            kw_columns,
        ),
        KeywordDef::native(
            "the voter opens the voting screen ${times:\\d+} times from the start screen",
            &[],
            kw_visit_voting_screen,
        ),
        KeywordDef::native(
            "the voter selects ${names} on each page until the review",
            &[],
            kw_select_through_pages,
        ),
        KeywordDef::native(
            "the review should list the contests in the order the voting pages showed them",
            &[],
            kw_review_repeats_pages,
        ),
        KeywordDef::native(
            "the voter goes back from the first voting page",
            &[],
            kw_go_back,
        ),
        KeywordDef::native(
            "the explicit invalid option should be listed at the ${place} of the contest",
            &[],
            kw_invalid_place,
        ),
        KeywordDef::native(
            "the candidate list toggle should be ${state}",
            &[],
            kw_toggle,
        ),
        KeywordDef::native(
            "${name} should be ${state} on the voting screen",
            &[],
            kw_candidate_visible,
        ),
        KeywordDef::native("the voter expands the candidate lists", &[], kw_expand),
        KeywordDef::native(
            "the candidate list should ${verb} a checkbox of its own",
            &[],
            kw_list_checkbox,
        ),
        KeywordDef::native(
            "the candidate list headings should read",
            &["*titles"],
            kw_list_titles,
        ),
        KeywordDef::native(
            "the subtype headings should read",
            &["*titles"],
            kw_subtype_titles,
        ),
        KeywordDef::native("the voter uses a phone-sized screen", &[], kw_phone),
        KeywordDef::native(
            "every slate candidate list should be ${state}",
            &[],
            kw_slate_lists,
        ),
        KeywordDef::native("the slate cards should be", &["*cards"], kw_slate_cards),
        KeywordDef::native(
            "the voter chooses the slate \"${name}\"",
            &[],
            kw_choose_slate,
        ),
    ]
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

/// Ported from the AfterNext, PageWalk and CandidateVisibility tests of
/// portal/test_ballot_layout.py, on the scripted [`FakePage`].
#[cfg(test)]
mod pages {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::*;
    use crate::libraries::fake_page::{FakePage, Shown, State};

    /// One step of the voting page: the contest titles shown, and whether the
    /// review's cast button is visible.
    type Step = (&'static [&'static str], bool);

    fn show(state: &mut State, (titles, review): Step, warning: bool) {
        state.shown.insert(
            VOTING_CONTEST_TITLE.into(),
            Shown {
                count: titles.len(),
                visible: true,
                text: titles.first().copied().unwrap_or_default().into(),
                ..Shown::default()
            },
        );
        for (selector, visible) in [
            (REVIEW_CAST, review),
            (NEXT_WARNING, warning),
            (NEXT, !review),
        ] {
            state.attach(selector);
            state.shown.get_mut(selector).unwrap().visible = visible;
        }
    }

    /// Python's `ScriptedPage`: the state moves one step per wait.
    fn scripted(steps: &'static [Step], warning: bool) -> FakePage {
        let page = FakePage::default();
        show(&mut page.state.borrow_mut(), steps[0], warning);
        let waited = Rc::new(Cell::new(0));
        page.state.borrow_mut().on_wait = Some(Rc::new(move |state: &mut State| {
            waited.set(waited.get() + 1);
            show(state, steps[waited.get().min(steps.len() - 1)], warning);
        }));
        page.state.borrow_mut().tick = 0.03;
        page
    }

    fn after(page: &FakePage) -> Result<&'static str, Failure> {
        after_next(page, &["Council seats".to_string()], TRANSITION_MS)
    }

    const COUNCIL: Step = (&["Council seats"], false);

    /// What a view lacks is read once the view shows and its render settled: on a
    /// page still showing the screen before it, the read fails instead of finding nothing.
    #[test]
    fn an_absence_is_read_only_once_its_view_shows_and_settled() {
        let page = FakePage::default();
        page.state.borrow_mut().on_wait_visible.insert(
            VOTING_CONTEST.into(),
            Rc::new(|state: &mut State| {
                state.show(VOTING_CONTEST, "");
                state.show(LIST_CHECKBOX, "");
            }),
        );
        assert_eq!(
            count_settled(&page, VOTING_CONTEST, LIST_CHECKBOX).unwrap(),
            1
        );
        assert_eq!(
            page.calls(),
            [
                format!("wait {VOTING_CONTEST}"),
                format!("evaluate {}", voter_options::SETTLE),
                format!("count {LIST_CHECKBOX}"),
            ]
        );
        let before = FakePage::default();
        assert!(count_settled(&before, VOTING_CONTEST, LIST_CHECKBOX).is_err());
        assert!(texts_settled(&before, VOTING_CONTEST, CONTEST_DESCRIPTION).is_err());
    }

    /// From `AfterNext.test_the_review_after_a_slow_encryption_is_not_read_as_the_same_page`.
    #[test]
    fn the_review_after_a_slow_encryption_is_not_read_as_the_same_page() {
        let page = scripted(
            &[COUNCIL, COUNCIL, COUNCIL, COUNCIL, COUNCIL, (&[], true)],
            false,
        );
        assert_eq!(after(&page).unwrap(), "review");
    }

    /// From `AfterNext.test_a_new_page_of_contests_is_the_next_page`.
    #[test]
    fn a_new_page_of_contests_is_the_next_page() {
        let page = scripted(&[COUNCIL, (&["Board seats"], false)], false);
        assert_eq!(after(&page).unwrap(), "page");
    }

    /// From `AfterNext.test_a_validation_dialog_is_reported`.
    #[test]
    fn a_validation_dialog_is_reported() {
        assert_eq!(after(&scripted(&[COUNCIL], true)).unwrap(), "warning");
    }

    /// From `AfterNext.test_a_page_that_never_moves_fails_with_what_it_shows`: a
    /// clock that moves 30 ms a read.
    #[test]
    fn a_page_that_never_moves_fails_with_what_it_shows() {
        let page = scripted(&[COUNCIL], false);
        let message = after(&page).unwrap_err().message;
        assert_eq!(
            message,
            format!(
                "Next stayed on the voting page of ['Council seats'] for {}s; the page shows {}",
                seconds(TRANSITION_MS),
                page.shown(NEXT)
            )
        );
    }

    /// Python's `Candidate` rows: a checkbox that follows clicks on the title;
    /// clicking `drops` row's title unmarks row `drops.1`.
    fn voting_page(names: &[&str], drops: Option<(usize, usize)>) -> FakePage {
        let page = FakePage::default();
        let mut state = page.state.borrow_mut();
        state.shown.insert(
            VOTING_ITEM.into(),
            Shown {
                count: names.len(),
                visible: true,
                ..Shown::default()
            },
        );
        for (index, name) in names.iter().enumerate() {
            state.show(
                &format!("{VOTING_ITEM} >> nth={index} >> {ITEM_TITLE}"),
                name,
            );
            state.attach(&input(index));
        }
        state.show(VOTING_CONTEST_TITLE, "Council seats");
        drop(state);
        for index in 0..names.len() {
            page.on_click(
                &format!("{VOTING_ITEM} >> nth={index} >> {ITEM_TITLE}"),
                move |state| {
                    let input = state.shown.get_mut(&input(index)).unwrap();
                    input.checked = !input.checked;
                    if let Some((_, dropped)) = drops.filter(|(row, _)| *row == index) {
                        state
                            .shown
                            .get_mut(&super::pages::input(dropped))
                            .unwrap()
                            .checked = false;
                    }
                },
            );
        }
        page
    }

    fn input(index: usize) -> String {
        format!("{VOTING_ITEM} >> nth={index} >> {ITEM_INPUT}")
    }

    fn checked(page: &FakePage, index: usize) -> bool {
        page.state.borrow().shown[&input(index)].checked
    }

    /// The Python test's mocks: Next leads to the review.
    struct ToReview;

    impl Walk for ToReview {
        fn next(&mut self, _contests: &[String]) -> Result<&'static str, Failure> {
            Ok("review")
        }
        fn warning(&mut self) -> String {
            String::new()
        }
        fn controls(&mut self) -> Result<String, Failure> {
            Ok("the page shows max 2".into())
        }
        fn published(&mut self) -> String {
            "the published max_votes 2".into()
        }
        fn info(&mut self, _message: String) {}
    }

    fn walk(page: &FakePage, names: &str) -> Result<(), Failure> {
        walk_pages(&mut BallotLayout::default(), page, &mut ToReview, names)
    }

    /// From `PageWalk.test_both_marks_kept_reach_the_review`.
    #[test]
    fn both_marks_kept_reach_the_review() {
        let page = voting_page(&["Alice", "Bob"], None);
        walk(&page, "Alice, Bob").unwrap();
        assert!(checked(&page, 0) && checked(&page, 1));
    }

    /// From `PageWalk.test_a_candidate_never_offered_fails_with_what_was_published`.
    #[test]
    fn a_candidate_never_offered_fails_with_what_was_published() {
        let page = voting_page(&["Bob", "Carol"], None);
        assert_eq!(
            walk(&page, "Alice, Bob").unwrap_err().message,
            "Alice never appeared on the voting pages, which offered ['Bob', 'Carol']; the published max_votes 2"
        );
    }

    /// From `PageWalk.test_a_mark_lost_before_next_fails_with_the_page_controls`.
    #[test]
    fn a_mark_lost_before_next_fails_with_the_page_controls() {
        let page = voting_page(&["Alice", "Bob"], Some((1, 0)));
        assert_eq!(
            walk(&page, "Alice, Bob").unwrap_err().message,
            "After marking Alice, Bob only Bob stayed marked; the page shows max 2"
        );
    }

    const TITLE: &str =
        ".voting-screen .contest .candidate-item .candidate-title >> has-text=Alice";

    /// Python's `Title`: Alice's title, present or not, that becomes visible
    /// when waited for if `visible_after_wait`, or is visible from the start;
    /// its own list's toggle and the page's one toggle read `toggle`.
    fn title_page(
        present: bool,
        visible: bool,
        visible_after_wait: bool,
        toggle: &str,
    ) -> FakePage {
        let page = FakePage::default();
        let mut state = page.state.borrow_mut();
        if present {
            state.attach(TITLE);
            state.shown.get_mut(TITLE).unwrap().visible = visible;
        }
        for selector in [
            format!("{TITLE} >> nth=0 >> {OWN_LIST_TOGGLE}"),
            LIST_TOGGLE.to_string(),
        ] {
            state.attach(&selector);
            state
                .shown
                .get_mut(&selector)
                .unwrap()
                .attributes
                .insert("aria-expanded".into(), toggle.into());
        }
        if visible_after_wait {
            state.on_wait_visible.insert(
                TITLE.into(),
                Rc::new(|state: &mut State| state.shown.get_mut(TITLE).unwrap().visible = true),
            );
        }
        drop(state);
        page
    }

    fn check(page: &FakePage, state: &str) -> Result<(), Failure> {
        candidate_visible(page, "Alice", state, ACTION_MS)
    }

    /// From `CandidateVisibility.test_a_candidate_that_becomes_visible_after_a_transition_passes`.
    #[test]
    fn a_candidate_that_becomes_visible_after_a_transition_passes() {
        let page = title_page(true, false, true, "true");
        check(&page, "visible").unwrap();
        assert!(page.calls().contains(&format!("wait {TITLE}")));
    }

    /// From `CandidateVisibility.test_a_candidate_that_stays_hidden_fails_with_what_hides_it`.
    #[test]
    fn a_candidate_that_stays_hidden_fails_with_what_hides_it() {
        let page = title_page(true, false, false, "true");
        assert_eq!(
            check(&page, "visible").unwrap_err().message,
            format!(
                "Alice stayed hidden for 30s, expected visible; the list toggles read aria-expanded ['true']; element \"{TITLE}\""
            )
        );
        assert!(page.calls().contains(&format!("evaluate {HIDDEN_BY}")));
    }

    /// From `CandidateVisibility.test_hidden_fails_when_the_candidate_is_absent`.
    #[test]
    fn hidden_fails_when_the_candidate_is_absent() {
        assert_eq!(
            check(&title_page(false, false, false, "false"), "hidden")
                .unwrap_err()
                .message,
            "Alice is not on the voting screen, expected hidden"
        );
    }

    /// From `CandidateVisibility.test_hidden_passes_when_present_and_hidden_in_a_collapsed_list`.
    #[test]
    fn hidden_passes_when_present_and_hidden_in_a_collapsed_list() {
        check(&title_page(true, false, false, "false"), "hidden").unwrap();
    }

    /// From `CandidateVisibility.test_hidden_fails_when_its_list_reads_expanded`.
    #[test]
    fn hidden_fails_when_its_list_reads_expanded() {
        let message = check(&title_page(true, false, false, "true"), "hidden")
            .unwrap_err()
            .message;
        assert!(
            message.starts_with("Alice is not hidden in a collapsed list"),
            "{message}"
        );
    }

    /// From `CandidateVisibility.test_hidden_fails_when_the_candidate_is_visible`.
    #[test]
    fn hidden_fails_when_the_candidate_is_visible() {
        let message = check(&title_page(true, true, false, "false"), "hidden")
            .unwrap_err()
            .message;
        assert!(
            message.starts_with("Alice is not hidden in a collapsed list"),
            "{message}"
        );
    }
}
