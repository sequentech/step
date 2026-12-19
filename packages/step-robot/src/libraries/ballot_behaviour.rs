// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `BallotBehaviour`: what the voting portal does with a ballot the voter
//! marks, through ordinary voter actions. Ported from
//! `scripts/e2e/robot/battery/portal/BallotBehaviour.py`.
//!
//! Fixture steps give one event several elections, each with its own contest,
//! so one import, key ceremony and publication serve every value of a setting;
//! shared events ([`super::shared_events`]) serve many cases with one import.
//! Page steps mark the options the configured voting screen offers, press
//! Next, answer the validation dialog and challenge or cast the ballot; they
//! record what the voter met in this library's state, which the checks below
//! compare. The challenged ballot is opened outside the portal with
//! `battery_audit_ballot` and read by stored candidate ids; a cast ballot is
//! never opened.

use std::collections::{BTreeMap, BTreeSet};

use indexmap::IndexMap;
use regex::Regex;
use serde_json::{json, Map, Value as Json};

use super::ballot_layout::{self, status_values};
use super::battery_election::BatteryElection;
use super::browser::{flat, texts, voter_page, Page};
use super::journeys::client::{tenant_id, Hasura};
use super::observations::{self as seen, tuples_repr};
use super::portal_voter::{self, PortalVoter, CREDENTIAL_POLICY};
use super::product::is_ovcs;
use super::py::{self, assertion, repr, repr_str};
use super::settings::{self, english_name, is_falsy, show};
use super::shared_events::{self, with_target};
use super::{fixtures, instructions};
use crate::browser::session::{self, the_one, Elements, Surface, ACTION_MS, TRANSITION_MS};
use crate::browser::{Filter, Locator, TextMatch, Wait, WaitFor, WaitState};
use crate::exec::Ctx;
use crate::library::{Args, Failure, KeywordDef, KwResult, Library, LibraryDef, Scope};
use crate::value::Value;

/// The election annotation that holds the slate configuration.
pub const SLATES: &str = "sequent.slates";
/// The event's elections with their titles.
pub const ELECTIONS_QUERY: &str = "query ($tenant: uuid!, $event: uuid!) {
  rows: sequent_backend_election(where: {tenant_id: {_eq: $tenant}, election_event_id: {_eq: $event}}) {
    id presentation
  }
}";

// Selectors, each from the OVCS source (README.md).
pub const VOTING_ITEM: &str = ".voting-screen .contest .candidate-item";
pub const ITEM_TITLE: &str = ".candidate-title";
pub const ITEM_INPUT: &str = "input.candidate-input";
pub const WRITE_IN_FIELD: &str = ".candidate-writein-textfield input";
pub const POSITION_SELECT: &str = ".candidate-position-select [role=combobox]";
pub const POSITION_OPTION: &str = ".candidate-preference-options li.candidate-preference-option";
pub const NEXT: &str = ".voting-screen .next-button";
pub const NEXT_DIALOG: &str = ".ballot-validation-dialog .dialog-paper";
pub const DIALOG_TITLE: &str = ".dialog-title-text";
pub const REVIEW_CAST: &str = ".review-screen .cast-ballot-button";
pub const REVIEW_BALLOT_ID: &str = ".review-screen .hash-text";
pub const REVIEW_NOTES: &str =
    ".review-screen .contest-validation-info, .review-screen .contest-validation-warning";
pub const REVIEW_BLANK_LABEL: &str = ".review-screen .contest .blank-answer .candidate-title";
pub const NOTE_SEVERITY: &str = ".warn-box-severity";
pub const NOTE_CONTENT: &str = ".warn-box-content";
pub const REVIEW_CONTEST_TITLE: &str = ".review-screen .contest .contest-title-text";
pub const START_BUTTON: &str = ".start-voting-button";
pub const DECLINE_BUTTON: &str = ".decline-to-vote-button";
pub const LOGIN_BUTTON: &str = "#kc-login";
pub const CONFIRM_OK: &str = ".confirm-cast-ballot-dialog .ok-button";
pub const RECEIPT: &str = ".confirmation-screen";
pub const CAST_ERROR: &str = ".review-screen .cast-ballot-error";
pub const RECEIPT_ID: &str = ".confirmation-screen .ballot-id-value-desktop";

/// The names of a comma-separated list; "nobody" is none.
pub fn names(text: &str) -> Vec<String> {
    if text.trim() == "nobody" {
        return Vec::new();
    }
    ballot_layout::names(text)
}

/// The challenged ballot with only the alphabet that reads its write-ins
/// changed: the negative control of "the write-in should decode only with".
///
/// # Errors
/// When the ballot does not carry the requested alphabet.
pub fn other_alphabet(ballot: &Json, base32: bool) -> Result<Json, Failure> {
    let mut control = ballot.clone();
    let contests = py::list_mut(py::at_mut(py::at_mut(&mut control, "config")?, "contests")?)?;
    if contests.len() != 1 {
        return Err(py::value_error(py::unpack_message(1, contests.len())));
    }
    let presentation = py::at_mut(&mut contests[0], "presentation")?;
    if presentation.get("base32_writeins") != Some(&Json::Bool(base32)) {
        return Err(assertion(
            "The challenged ballot does not carry the requested write-in alphabet",
        ));
    }
    py::set(presentation, "base32_writeins", json!(!base32))?;
    Ok(control)
}

/// The event's first election, contest, area link and candidates as they were
/// before any setting was written: what each added election copies.
#[derive(Clone, Debug)]
pub struct Pristine {
    pub election: Json,
    pub contest: Json,
    pub link: Json,
    pub candidates: Vec<Json>,
}

/// The library's state. The page keywords fill `next_seen`, `cast_seen` and
/// `receipts` as the Python attributes of the same names.
#[derive(Default)]
pub struct BallotBehaviour {
    /// The election titles authored so far, in order.
    pub titled: Vec<String>,
    /// The fixture before the first title was written.
    pub pristine: Option<Pristine>,
    /// The election of the shared event this case reads.
    pub case_title: Option<String>,
    /// What Next led to ([`seen::next_outcome`]), set by "the voter presses Next".
    pub next_seen: Option<String>,
    /// What Cast led to, set by "the voter casts the ballot from the review":
    /// "the login form", "the cast confirmation", "the receipt" or "a cast error".
    pub cast_seen: Option<String>,
    /// The receipt's ballot ID by election title, set by "the receipt for ... should show a ballot ID".
    pub receipts: IndexMap<String, String>,
}

impl Library for BallotBehaviour {
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

fn list_mut<'a>(
    election: &'a mut BatteryElection,
    key: &str,
) -> Result<&'a mut Vec<Json>, Failure> {
    py::list_mut(py::at_mut(&mut election.document, key)?)
}

fn list<'a>(election: &'a BatteryElection, key: &str) -> Result<&'a Vec<Json>, Failure> {
    py::list(py::at(&election.document, key)?)
}

fn first(items: &[Json]) -> Result<Json, Failure> {
    items
        .first()
        .cloned()
        .ok_or_else(|| Failure::fail("IndexError: list index out of range"))
}

fn named_as(item: &Json, name: &str) -> bool {
    english_name(item) == Some(json!(name))
}

fn none_pristine() -> Failure {
    Failure::fail("TypeError: 'NoneType' object is not subscriptable")
}

impl BallotBehaviour {
    /// Names the event's first election and contest, or adds another election
    /// with its own contest. Each added election, contest and candidate is
    /// copied from the fixture as it was before any setting was written, so no
    /// row inherits another row's values. Returns the election's and the
    /// contest's indexes.
    ///
    /// # Errors
    /// When the document lacks what is copied.
    pub fn election_for(
        &mut self,
        election: &mut BatteryElection,
        title: &str,
        contest_name: Option<&str>,
    ) -> Result<(usize, usize), Failure> {
        let contest_name = contest_name.map_or_else(|| format!("{title} seats"), str::to_string);
        let indexes = if self.titled.is_empty() {
            let first_election = first(list(election, "elections")?)?;
            let first_contest = first(list(election, "contests")?)?;
            let link = first(list(election, "area_contests")?)?;
            let contest_id = py::at(&first_contest, "id")?.clone();
            let mut candidates = Vec::new();
            for candidate in list(election, "candidates")? {
                if py::at(candidate, "contest_id")? == &contest_id {
                    candidates.push(candidate.clone());
                }
            }
            self.pristine = Some(Pristine {
                election: first_election,
                contest: first_contest,
                link,
                candidates,
            });
            fixtures::set_name_checked(&mut list_mut(election, "elections")?[0], title)?;
            fixtures::set_name_checked(&mut list_mut(election, "contests")?[0], &contest_name)?;
            (0, 0)
        } else {
            self.clean_election(election, title, &contest_name)?
        };
        election.overlay.push((
            format!("election {title}"),
            "(election)".into(),
            Some(json!(format!("contest {contest_name}"))),
        ));
        self.titled.push(title.to_string());
        Ok(indexes)
    }

    fn clean_election(
        &self,
        election: &mut BatteryElection,
        title: &str,
        contest_name: &str,
    ) -> Result<(usize, usize), Failure> {
        let pristine = self.pristine.as_ref().ok_or_else(none_pristine)?;
        let elections = list_mut(election, "elections")?;
        let number = elections.len() + 1;
        let mut added = pristine.election.clone();
        let external = py::str(py::at(&added, "external_id")?);
        py::set(&mut added, "id", json!(py::uuid4()))?;
        py::set(
            &mut added,
            "external_id",
            json!(format!("{external}-{number}")),
        )?;
        fixtures::set_name_checked(&mut added, title)?;
        let added_id = added["id"].clone();
        elections.push(added);
        let index = elections.len() - 1;
        let contest = self.clean_contest(election, &added_id, contest_name, &[])?;
        Ok((index, contest))
    }

    fn clean_contest(
        &self,
        election: &mut BatteryElection,
        election_id: &Json,
        contest_name: &str,
        candidates: &[String],
    ) -> Result<usize, Failure> {
        let pristine = self.pristine.as_ref().ok_or_else(none_pristine)?;
        let contests = list_mut(election, "contests")?;
        let number = contests.len() + 1;
        let mut contest = pristine.contest.clone();
        let external = Some(py::at(&contest, "external_id")?)
            .filter(|id| !is_falsy(id))
            .map_or_else(|| "contest".to_string(), py::str);
        py::set(&mut contest, "id", json!(py::uuid4()))?;
        py::set(
            &mut contest,
            "external_id",
            json!(format!("{external}-{number}")),
        )?;
        py::set(&mut contest, "election_id", election_id.clone())?;
        fixtures::set_name_checked(&mut contest, contest_name)?;
        let contest_id = contest["id"].clone();
        contests.push(contest);
        let index = contests.len() - 1;
        let mut link = pristine.link.clone();
        py::set(&mut link, "id", json!(py::uuid4()))?;
        py::set(&mut link, "contest_id", contest_id.clone())?;
        list_mut(election, "area_contests")?.push(link);
        let templates = &pristine.candidates;
        let names: Vec<String> = if candidates.is_empty() {
            templates
                .iter()
                .map(|candidate| {
                    english_name(candidate).map_or_else(|| "None".into(), |name| py::str(&name))
                })
                .collect()
        } else {
            candidates.to_vec()
        };
        if !names.is_empty() && templates.is_empty() {
            return Err(Failure::fail("ZeroDivisionError: integer modulo by zero"));
        }
        for (position, name) in names.iter().enumerate() {
            let mut candidate = templates[position % templates.len()].clone();
            py::set(&mut candidate, "id", json!(py::uuid4()))?;
            py::set(&mut candidate, "contest_id", contest_id.clone())?;
            fixtures::set_name_checked(&mut candidate, name)?;
            list_mut(election, "candidates")?.push(candidate);
        }
        Ok(index)
    }
}

/// The index of the one election titled `title`, and the indexes of its contests.
///
/// # Errors
/// When not exactly one election has the title.
pub fn named(election: &BatteryElection, title: &str) -> Result<(usize, Vec<usize>), Failure> {
    let matches: Vec<usize> = list(election, "elections")?
        .iter()
        .enumerate()
        .filter(|(_, item)| named_as(item, title))
        .map(|(index, _)| index)
        .collect();
    if matches.len() != 1 {
        return Err(assertion(format!(
            "{} elections are titled {}",
            matches.len(),
            repr_str(title)
        )));
    }
    let id = py::at(&list(election, "elections")?[matches[0]], "id")?.clone();
    let mut contests = Vec::new();
    for (index, contest) in list(election, "contests")?.iter().enumerate() {
        if py::at(contest, "election_id")? == &id {
            contests.push(index);
        }
    }
    Ok((matches[0], contests))
}

/// The index of the one contest of the election titled `title` (named
/// `contest_name`, when given).
///
/// # Errors
/// When there is not exactly one.
pub fn contest_in(
    election: &BatteryElection,
    title: &str,
    contest_name: Option<&str>,
) -> Result<usize, Failure> {
    let (_, mut contests) = named(election, title)?;
    if let Some(name) = contest_name {
        let all = list(election, "contests")?;
        contests.retain(|index| named_as(&all[*index], name));
    }
    if contests.len() != 1 {
        return Err(assertion(format!(
            "{} has {} contests{}",
            repr_str(title),
            contests.len(),
            contest_name.map_or_else(String::new, |name| format!(" named {}", repr_str(name)))
        )));
    }
    Ok(contests[0])
}

fn write(item: &mut Json, path: &str, value: &Json) -> Result<(), Failure> {
    settings::write(item, path, Some(value))
}

fn literal(args: &Args) -> Result<Json, Failure> {
    Ok(py::literal_value(args.get("value")?))
}

/// Runs a fixture step on this library and the event being authored.
fn fixture(
    ctx: &mut Ctx<'_>,
    f: impl FnOnce(&mut BallotBehaviour, &mut BatteryElection) -> Result<(), Failure>,
) -> KwResult {
    ctx.on::<BallotBehaviour>(|me, ctx| {
        with_target(ctx, |election, _| f(me, election))?;
        Ok(Value::None)
    })
}

fn kw_plain_election(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (title, contest) = (args.string("title")?, args.string("contest_name")?);
    fixture(ctx, |me, election| {
        me.election_for(election, &title, Some(&contest))
            .map(|_| ())
    })
}

fn kw_election_setting_in(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (title, path, value) = (args.string("title")?, args.string("path")?, literal(args)?);
    fixture(ctx, |_, election| {
        let (index, _) = named(election, &title)?;
        write(&mut list_mut(election, "elections")?[index], &path, &value)?;
        election
            .overlay
            .push((format!("election {title}"), path, Some(value)));
        Ok(())
    })
}

fn kw_contest_setting_in(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (title, path, value) = (args.string("title")?, args.string("path")?, literal(args)?);
    fixture(ctx, |_, election| {
        let index = contest_in(election, &title, None)?;
        write(&mut list_mut(election, "contests")?[index], &path, &value)?;
        election
            .overlay
            .push((format!("contest of {title}"), path, Some(value)));
        Ok(())
    })
}

fn kw_named_contest_setting_in(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (title, contest, path, value) = (
        args.string("title")?,
        args.string("contest_name")?,
        args.string("path")?,
        literal(args)?,
    );
    fixture(ctx, |_, election| {
        let index = contest_in(election, &title, Some(&contest))?;
        write(&mut list_mut(election, "contests")?[index], &path, &value)?;
        election
            .overlay
            .push((format!("contest {contest} of {title}"), path, Some(value)));
        Ok(())
    })
}

fn kw_contest_setting_left_out(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (title, path) = (args.string("title")?, args.string("path")?);
    fixture(ctx, |_, election| {
        let index = contest_in(election, &title, None)?;
        settings::write(&mut list_mut(election, "contests")?[index], &path, None)?;
        election
            .overlay
            .push((format!("contest of {title}"), path, None));
        Ok(())
    })
}

fn kw_candidate_setting_in(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (title, name, path, value) = (
        args.string("title")?,
        args.string("name")?,
        args.string("path")?,
        literal(args)?,
    );
    fixture(ctx, |_, election| {
        let mut parts = name.split(" in ");
        let candidate_name = parts.next().unwrap_or_default().to_string();
        let contest_name = parts.next().map(str::to_string);
        let contest = contest_in(election, &title, contest_name.as_deref())?;
        let contest_id = py::at(&list(election, "contests")?[contest], "id")?.clone();
        let mut found = Vec::new();
        for (index, candidate) in list(election, "candidates")?.iter().enumerate() {
            if py::at(candidate, "contest_id")? == &contest_id
                && named_as(candidate, &candidate_name)
            {
                found.push(index);
            }
        }
        let index = py::single(found)?;
        let candidate = &mut list_mut(election, "candidates")?[index];
        if path == "type" {
            py::set(candidate, "type", value.clone())?;
        } else {
            write(candidate, &path, &value)?;
        }
        election.overlay.push((
            format!("candidate {candidate_name} of {title}"),
            path,
            Some(value),
        ));
        Ok(())
    })
}

fn kw_second_contest_in(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (title, contest, candidates) = (
        args.string("title")?,
        args.string("contest_name")?,
        args.string("names")?,
    );
    fixture(ctx, |me, election| {
        let (index, _) = named(election, &title)?;
        let election_id = py::at(&list(election, "elections")?[index], "id")?.clone();
        me.clean_contest(election, &election_id, &contest, &names(&candidates))?;
        election.overlay.push((
            format!("contest {contest} of {title}"),
            "(added)".into(),
            Some(json!(candidates)),
        ));
        Ok(())
    })
}

fn kw_slates_in(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    // `{Alice}` stands for the id of Alice in the election's contest.
    let (title, mut text) = (args.string("title")?, args.string("text")?);
    fixture(ctx, |_, election| {
        let (owner, _) = named(election, &title)?;
        let contest = contest_in(election, &title, None)?;
        let contest_id = py::at(&list(election, "contests")?[contest], "id")?.clone();
        for candidate in list(election, "candidates")? {
            if py::at(candidate, "contest_id")? == &contest_id {
                let name = english_name(candidate).unwrap_or(Json::Null);
                text = text.replace(
                    &format!("{{{}}}", py::str(&name)),
                    &py::str(py::at(candidate, "id")?),
                );
            }
        }
        text = text.replace("{contest}", &py::str(&contest_id));
        py::json_loads(&text)?;
        let owner = &mut list_mut(election, "elections")?[owner];
        let mut annotations = owner
            .get("annotations")
            .filter(|value| !is_falsy(value))
            .and_then(Json::as_object)
            .cloned()
            .unwrap_or_default();
        annotations.insert(SLATES.into(), json!(text));
        py::set(owner, "annotations", Json::Object(annotations))?;
        election.overlay.push((
            format!("election {title}"),
            format!("annotations.{SLATES}"),
            Some(json!(text)),
        ));
        Ok(())
    })
}

fn kw_offer_kiosk(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    // Enable the event's kiosk channel. Each election keeps its own channel settings.
    fixture(ctx, |_, election| offer_kiosk(election))
}

/// "the event offers the kiosk channel and opens it with online voting".
///
/// # Errors
/// When the event has no voting channels.
pub fn offer_kiosk(election: &mut BatteryElection) -> Result<(), Failure> {
    let channels = py::at_mut(
        py::at_mut(&mut election.document, "election_event")?,
        "voting_channels",
    )?;
    py::set(channels, "kiosk", json!(true))?;
    election.overlay.push((
        "event".into(),
        "voting_channels.kiosk".into(),
        Some(json!(true)),
    ));
    election.opens_kiosk = true;
    Ok(())
}

/// Opens the shared event's kiosk channel and checks each election's kiosk status.
///
/// # Errors
/// When the status change fails or an election's status differs.
pub fn open_kiosk(ctx: &mut Ctx<'_>, builder: &mut BatteryElection) -> Result<(), Failure> {
    let event = builder.event()?;
    builder.step(
        ctx,
        &[
            "update-event-voting-status",
            "--election-event-id",
            &event,
            "--voting-status",
            "OPEN",
            "--voting-channel",
            "KIOSK",
        ],
        true,
    )?;
    if !is_ovcs()? {
        // Release 10.1 opens the event's KIOSK channel in every election
        // (windmill election_event_status.rs:247-254).
        let statuses = status_values(
            &builder.stored_rows("election", "status")?,
            "kiosk_voting_status",
        )?;
        if statuses.iter().any(|status| status != "OPEN") {
            return Err(assertion(format!(
                "Election kiosk statuses {}, expected all OPEN",
                repr(&Json::Array(statuses))
            )));
        }
        return Ok(());
    }
    // With seal at close, an event-wide start only opens channels enabled by the
    // individual election (windmill election_event_status.rs:1949). Match by
    // title, since import assigns new IDs and Hasura can reorder rows.
    let expected = kiosk_expected(&builder.document)?;
    if !expected.iter().any(|row| row[1] == "OPEN") {
        return Err(assertion(
            "The kiosk fixture needs an election that offers kiosk voting",
        ));
    }
    let rows = builder.stored_rows("election", "presentation status")?;
    let actual = kiosk_actual(&rows)?;
    if actual != expected {
        return Err(assertion(format!(
            "Election kiosk statuses {}, expected {}",
            tuples_repr(&actual),
            tuples_repr(&expected)
        )));
    }
    Ok(())
}

fn sort_rows(rows: &mut [Vec<Json>]) {
    rows.sort_by_key(|row| row.iter().map(py::str).collect::<Vec<_>>());
}

/// `(title, kiosk status)` each election should reach, sorted.
fn kiosk_expected(document: &Json) -> Result<Vec<Vec<Json>>, Failure> {
    let mut rows: Vec<Vec<Json>> = py::list(py::at(document, "elections")?)?
        .iter()
        .map(|election| {
            let offered = election
                .get("voting_channels")
                .filter(|channels| !is_falsy(channels))
                .and_then(|channels| channels.get("kiosk"))
                .is_some_and(|kiosk| !is_falsy(kiosk));
            vec![
                english_name(election).unwrap_or(Json::Null),
                json!(if offered { "OPEN" } else { "NOT_STARTED" }),
            ]
        })
        .collect();
    sort_rows(&mut rows);
    Ok(rows)
}

fn kiosk_actual(rows: &[Json]) -> Result<Vec<Vec<Json>>, Failure> {
    let statuses = status_values(rows, "kiosk_voting_status")?;
    let mut actual: Vec<Vec<Json>> = rows
        .iter()
        .zip(statuses)
        .map(|(row, status)| vec![english_name(row).unwrap_or(Json::Null), status])
        .collect();
    sort_rows(&mut actual);
    Ok(actual)
}

fn kw_shared_event(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    // Prepare the shared event once per run with the suite keyword `The <name> event`,
    // then read it in this case as if the case had imported it. A failed preparation
    // is remembered: every case that needs the event fails with its reason.
    let (name, title) = (args.string("name")?, args.string("title")?);
    if let Some(reason) = shared_events::failure(&name) {
        return Err(assertion(format!(
            "The shared {name} event could not be prepared, so {} cannot be checked: {reason}",
            repr_str(&title)
        )));
    }
    if !shared_events::is_ready(&name) {
        build_shared(ctx, &name)?;
    }
    let (event, titles, mine) =
        ctx.with_library::<BatteryElection, _>("BatteryElection", |case, _| {
            shared_events::with_ready(&name, |shared| {
                case.adopt(shared)?;
                let titles: Vec<Json> = list(shared, "elections")?
                    .iter()
                    .map(|election| english_name(election).unwrap_or(Json::Null))
                    .collect();
                let mine: Vec<String> = shared
                    .overlay
                    .iter()
                    .filter(|(owner, _, _)| {
                        format!(" {owner}").contains(&format!(" {title}"))
                            && (owner.ends_with(title.as_str())
                                || owner.contains(&format!("{title} ")))
                    })
                    .map(|(owner, path, value)| {
                        format!("{owner}: {path} = {}", show(value.as_ref()))
                    })
                    .collect();
                Ok((shared.event.clone(), titles, mine))
            })
        })??;
    if !titles.contains(&json!(title)) {
        return Err(assertion(format!(
            "The shared {name} event has no election {}; it has {}",
            repr_str(&title),
            repr(&Json::Array(titles))
        )));
    }
    ctx.on::<BallotBehaviour>(|me, _| {
        me.case_title = Some(title.clone());
        Ok(Value::None)
    })?;
    ctx.info(format!(
        "Shared {name} event {}; the {title} election is configured with:\n{}",
        event.unwrap_or_else(|| "None".into()),
        mine.join("\n")
    ));
    Ok(Value::None)
}

/// Imports, keys, publishes and opens the shared event `name`, authored by the
/// suite keyword `The <name> event` while it is the fixture keywords' target.
fn build_shared(ctx: &mut Ctx<'_>, name: &str) -> Result<(), Failure> {
    let mut builder = BatteryElection::default();
    builder.new_event(1)?;
    let realm = py::at_mut(&mut builder.document, "keycloak_event_realm")?;
    let attributes = py::object(realm, "realm")?
        .entry("attributes")
        .or_insert_with(|| json!({}));
    py::set(attributes, CREDENTIAL_POLICY, json!("standard"))?;
    builder.overlay.push((
        "event realm".into(),
        format!("attributes.{CREDENTIAL_POLICY}"),
        Some(json!("standard")),
    ));
    let (titled, pristine) = ctx.with_this::<BallotBehaviour, _>(|me, _| {
        (std::mem::take(&mut me.titled), me.pristine.take())
    })?;
    shared_events::start_building(builder);
    let authored = ctx.run_keyword(&format!("The {name} event"), Vec::new());
    let mut builder = shared_events::stop_building().unwrap_or_default();
    let outcome = match authored {
        Err(failure) => Err(format!(
            "UserKeywordExecutionFailed: {}",
            py::head(&failure.message, 400)
        )),
        Ok(_) => prepare(ctx, name, &mut builder).map_err(|failure| py::described(&failure, 400)),
    };
    ctx.with_this::<BallotBehaviour, _>(|me, _| {
        me.titled = titled;
        me.pristine = pristine;
    })?;
    if let Err(reason) = outcome {
        shared_events::fail(name, reason.clone());
        builder.cleanup();
        return Err(assertion(format!(
            "The shared {name} event could not be prepared: {reason}"
        )));
    }
    let event = builder.event.clone().unwrap_or_else(|| "None".into());
    shared_events::ready(name, builder);
    ctx.info(format!(
        "The shared {name} event was imported and published as {event}."
    ));
    Ok(())
}

fn prepare(ctx: &mut Ctx<'_>, name: &str, builder: &mut BatteryElection) -> Result<(), Failure> {
    instructions::follow_selection_limits(&mut builder.document)?;
    builder.import_event(ctx)?;
    ctx.info(format!(
        "Effective configuration of the shared {name} event:\n{}",
        builder.overlay_text()
    ));
    ballot_layout::prepare_and_open_all(ctx, builder)?;
    if builder.opens_kiosk {
        open_kiosk(ctx, builder)?;
    }
    Ok(())
}

fn kw_election_with_contest_setting(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (title, path, value) = (args.string("title")?, args.string("path")?, literal(args)?);
    fixture(ctx, |me, election| {
        let (_, contest) = me.election_for(election, &title, None)?;
        write(&mut list_mut(election, "contests")?[contest], &path, &value)?;
        election
            .overlay
            .push((format!("contest {title} seats"), path, Some(value)));
        Ok(())
    })
}

fn kw_election_with_setting(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (title, path, value) = (args.string("title")?, args.string("path")?, literal(args)?);
    fixture(ctx, |me, election| {
        let (index, _) = me.election_for(election, &title, None)?;
        write(&mut list_mut(election, "elections")?[index], &path, &value)?;
        election
            .overlay
            .push((format!("election {title}"), path, Some(value)));
        Ok(())
    })
}

fn kw_every_contest(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (path, value) = (args.string("path")?, literal(args)?);
    fixture(ctx, |_, election| {
        for contest in list_mut(election, "contests")? {
            write(contest, &path, &value)?;
        }
        election
            .overlay
            .push(("every contest".into(), path, Some(value)));
        Ok(())
    })
}

fn kw_every_election(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (path, value) = (args.string("path")?, literal(args)?);
    fixture(ctx, |_, election| {
        for item in list_mut(election, "elections")? {
            write(item, &path, &value)?;
        }
        election
            .overlay
            .push(("every election".into(), path, Some(value)));
        Ok(())
    })
}

fn kw_every_candidate_listed(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let name = args.string("name")?;
    fixture(ctx, |_, election| {
        for candidate in list_mut(election, "candidates")? {
            py::set(candidate, "type", json!(name))?;
        }
        election
            .overlay
            .push(("every candidate".into(), "type".into(), Some(json!(name))));
        Ok(())
    })
}

/// "every contest offers ${kind} option": `kind` is "an explicit invalid"
/// (listed at the top) or "a write-in".
///
/// # Errors
/// `KeyError` for another kind.
pub fn every_contest_offers(
    election: &mut BatteryElection,
    kind: &str,
    name: &str,
) -> Result<(), Failure> {
    let flags = match kind {
        "an explicit invalid" => {
            json!({"is_explicit_invalid": true, "invalid_vote_position": "top"})
        }
        "a write-in" => json!({"is_write_in": true}),
        other => return Err(py::key_error(other)),
    };
    let contest_ids = list(election, "contests")?
        .iter()
        .map(|contest| py::at(contest, "id").cloned())
        .collect::<Result<Vec<_>, _>>()?;
    for contest_id in contest_ids {
        let index = ballot_layout::new_candidate(election, &contest_id, name)?;
        let presentation = py::at_mut(
            &mut list_mut(election, "candidates")?[index],
            "presentation",
        )?;
        for (key, value) in flags.as_object().into_iter().flatten() {
            py::set(presentation, key, value.clone())?;
        }
    }
    election.overlay.push((
        format!("every contest's {name}"),
        "presentation".into(),
        Some(flags),
    ));
    Ok(())
}

fn kw_every_contest_offers(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (kind, name) = (args.string("kind")?, args.string("name")?);
    fixture(ctx, |_, election| {
        every_contest_offers(election, &kind, &name)
    })
}

fn option_text(value: Option<&String>) -> String {
    value.cloned().unwrap_or_else(|| "None".into())
}

fn kw_check_next(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    // `expected` quotes the OVCS dialog title; another product's own wording is compared (P8).
    let expected = seen::portal_text(&args.string("expected")?)?;
    ctx.on::<BallotBehaviour>(|me, _| {
        if me.next_seen.as_deref() != Some(expected.as_str()) {
            return Err(assertion(format!(
                "Next led to {}, expected {expected}",
                option_text(me.next_seen.as_ref())
            )));
        }
        Ok(Value::None)
    })
}

fn kw_check_cast(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let expected = args.string("expected")?;
    ctx.on::<BallotBehaviour>(|me, _| {
        if me.cast_seen.as_deref() != Some(expected.as_str()) {
            return Err(assertion(format!(
                "Casting led to {}, expected {expected}",
                option_text(me.cast_seen.as_ref())
            )));
        }
        Ok(Value::None)
    })
}

fn kw_check_alphabet(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    // After a verified opening and the expected name, read those numbers with the other alphabet.
    let alphabet = args.string("alphabet")?;
    ctx.with_library::<PortalVoter, _>("PortalVoter", |voter, ctx| {
        let correct = py::single(py::list(py::at(voter.audit()?, "contests")?)?.clone())?;
        if is_falsy(py::at(&correct, "write_ins")?) {
            return Err(assertion("The control needs a non-empty write-in"));
        }
        let wrong = other_alphabet(voter.challenged()?, alphabet == "base32")?;
        let alternate = ctx
            .with_library::<BatteryElection, _>("BatteryElection", |election, ctx| {
                voter.verify(ctx, election, &wrong)
            })??;
        if is_falsy(py::at(&alternate, "decode_error")?) {
            let decoded = py::single(py::list(py::at(&alternate, "contests")?)?.clone())?;
            if py::at(&decoded, "write_ins")? == py::at(&correct, "write_ins")? {
                return Err(assertion(format!(
                    "The write-in still reads the same without {alphabet}"
                )));
            }
        }
        Ok(Value::None)
    })?
}

fn kw_check_decoded(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    // Compare the given parts of the decoded contest: selected, ranks, flags, errors, alerts, write_ins.
    let expected: Vec<(String, String)> = py::kwargs_text(args);
    let audit =
        ctx.with_library::<PortalVoter, _>("PortalVoter", |voter, _| voter.audit().cloned())??;
    let decode_error = py::at(&audit, "decode_error")?;
    if !is_falsy(decode_error) {
        return Err(assertion(format!(
            "The ballot did not decode: {}",
            py::str(decode_error)
        )));
    }
    let contest = py::single(py::list(py::at(&audit, "contests")?)?.clone())?;
    let rows = with_target(ctx, |election, _| {
        election.stored_rows("candidate", "id contest_id presentation")
    })?;
    let contest_id = py::at(&contest, "contest_id")?;
    let mut names = BTreeMap::new();
    for row in &rows {
        if py::at(row, "contest_id")? == contest_id {
            names.insert(
                py::str(py::at(row, "id")?),
                english_name(row).unwrap_or(Json::Null),
            );
        }
    }
    let reading = seen::decoded_reading(&contest, &names)?;
    ctx.info(format!(
        "Decoded challenged ballot: {}",
        reading
            .iter()
            .map(|(part, value)| format!("{part}: {}", py::str(value)))
            .collect::<Vec<_>>()
            .join("; ")
    ));
    let mut unknown: Vec<&String> = expected
        .iter()
        .map(|(part, _)| part)
        .filter(|part| !reading.contains_key(*part))
        .collect();
    if !unknown.is_empty() {
        unknown.sort();
        unknown.dedup();
        let mut known: Vec<&String> = reading.keys().collect();
        known.sort();
        return Err(py::value_error(format!(
            "Unknown parts {}; use {}",
            py::repr_list(&unknown),
            py::repr_list(&known)
        )));
    }
    let mut wrong = Map::new();
    let mut wanted = Map::new();
    for (part, value) in &expected {
        if reading[part] != json!(value) {
            wrong.insert(part.clone(), reading[part].clone());
        }
    }
    for (part, value) in &expected {
        if wrong.contains_key(part) {
            wanted.insert(part.clone(), json!(value));
        }
    }
    if !wrong.is_empty() {
        return Err(assertion(format!(
            "The challenged ballot reads {}, expected {}",
            repr(&Json::Object(wrong)),
            repr(&Json::Object(wanted))
        )));
    }
    let chosen = names_of(&reading["selected"]);
    let wanted: Vec<String> = names
        .iter()
        .filter(|(_, name)| {
            name.as_str()
                .is_some_and(|name| chosen.iter().any(|c| c == name))
        })
        .map(|(id, _)| id.clone())
        .collect();
    let mut selected: Vec<String> = py::list(py::at(&contest, "selected_candidate_ids")?)?
        .iter()
        .map(py::str)
        .collect();
    selected.sort();
    if selected != wanted {
        return Err(assertion(
            "The decoded selection is not the stored ids of the named candidates",
        ));
    }
    Ok(Value::None)
}

fn names_of(value: &Json) -> Vec<String> {
    names(&py::str(value))
}

/// Stored election id to English title, in this tenant and this case's event,
/// in Hasura's order. The election row has no name column: the title is in
/// `presentation.i18n`.
fn election_titles(election: &BatteryElection) -> Result<Vec<(Json, Json)>, Failure> {
    let rows = Hasura::admin()?.rows(
        ELECTIONS_QUERY,
        json!({"tenant": tenant_id()?, "event": election.event}),
    )?;
    let mut titles: Vec<(Json, Json)> = Vec::new();
    for row in rows {
        let id = py::at(&row, "id")?.clone();
        let title = english_name(&row).unwrap_or(Json::Null);
        match titles.iter_mut().find(|(known, _)| *known == id) {
            Some(entry) => entry.1 = title,
            None => titles.push((id, title)),
        }
    }
    Ok(titles)
}

/// A stored cast vote by election title: `(title, ballot_id, status, ballot_id_source)`.
type Stored = (Json, Json, Json, Json);

/// Stored election id and title, in Hasura's order.
type Titles = Vec<(Json, Json)>;

/// The election titles and every stored cast vote. OVCS keeps accepted ballots
/// in its ballot box; `BatteryElection::stored_ballots` reads them as each
/// census voter sees them (release 10.1: the administrator's accepted
/// `sequent_backend_cast_vote` rows of census voters).
fn stored_by_election(
    ctx: &mut Ctx<'_>,
    election: &mut BatteryElection,
) -> Result<(Titles, Vec<Stored>), Failure> {
    let titles = election_titles(election)?;
    let rows = election.stored_ballots(ctx)?;
    let mut stored = Vec::new();
    for row in rows {
        let election_id = py::at(&row, "election_id")?;
        let title = titles
            .iter()
            .find(|(id, _)| id == election_id)
            .map_or(Json::Null, |(_, title)| title.clone());
        stored.push((
            title,
            py::at(&row, "ballot_id")?.clone(),
            py::at(&row, "status")?.clone(),
            row.get("ballot_id_source").cloned().unwrap_or(Json::Null),
        ));
    }
    Ok((titles, stored))
}

fn counts_repr(counts: &[(Json, i64)]) -> String {
    format!(
        "{{{}}}",
        counts
            .iter()
            .map(|(key, count)| format!("{}: {count}", repr(key)))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn kw_stored_per_election(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    // Each expectation reads `<election> holds <n> ballot(s)`, counted in the event's
    // accepted ballot-box ballots, the voter's only ballots.
    let expectations: Vec<String> = args.varargs.iter().map(Value::to_robot_string).collect();
    let pattern = Regex::new(r"^(.+) holds (\d+) ballots?$").map_err(py::value_error)?;
    with_target(ctx, |election, ctx| {
        let (titles, stored) = stored_by_election(ctx, election)?;
        let mut counts: Vec<(Json, i64)> = Vec::new();
        for (title, ..) in &stored {
            match counts.iter_mut().find(|(known, _)| known == title) {
                Some((_, count)) => *count += 1,
                None => counts.push((title.clone(), 1)),
            }
        }
        let mut wrong = Vec::new();
        for expectation in &expectations {
            let found = pattern.captures(expectation.trim()).ok_or_else(|| {
                py::value_error(format!(
                    "Write {} as '<election> holds <n> ballot(s)'",
                    repr_str(expectation)
                ))
            })?;
            let (title, count) = (
                found[1].to_string(),
                found[2].parse::<i64>().unwrap_or(i64::MAX),
            );
            if !titles.iter().any(|(_, known)| *known == json!(title)) {
                let mut known: Vec<Json> = titles.iter().map(|(_, title)| title.clone()).collect();
                known.sort_by_key(py::str);
                return Err(py::value_error(format!(
                    "No stored election is titled {}; the event has {}",
                    repr_str(&title),
                    repr(&Json::Array(known))
                )));
            }
            let held = counts
                .iter()
                .find(|(known, _)| *known == json!(title))
                .map_or(0, |(_, count)| *count);
            if held != count {
                wrong.push(format!("{title} holds {held}, expected {count}"));
            }
        }
        ctx.info(format!(
            "Stored ballots per election: {}",
            if counts.is_empty() {
                "none".into()
            } else {
                counts_repr(&counts)
            }
        ));
        if !wrong.is_empty() {
            return Err(assertion(wrong.join("; ")));
        }
        Ok(Value::None)
    })
}

fn json_int(value: &Json) -> Result<i64, Failure> {
    match value {
        Json::Number(number) => Ok(number
            .as_i64()
            .unwrap_or_else(|| number.as_f64().unwrap_or(0.0).trunc() as i64)),
        Json::Bool(flag) => Ok(i64::from(*flag)),
        Json::String(text) => py::int(&Value::Str(text.clone())),
        other => Err(Failure::fail(format!(
            "TypeError: int() argument must be a string, a bytes-like object or a real number, not '{}'",
            py::type_name(other)
        ))),
    }
}

fn kw_stored_channel(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    // One ballot stored for the election, with the receipt's ID when the stored row
    // carries the ballot box's own ID; and its one voter counted on `channel` and on
    // no other (OVCS: ballot_box_ballot.voting_channel through the election
    // statistics; release 10.1: the cast vote's annotations).
    let (title, channel) = (args.string("title")?, args.string("channel")?);
    let receipts = ctx.with_this::<BallotBehaviour, _>(|me, _| me.receipts.clone())?;
    with_target(ctx, |election, ctx| {
        let (titles, stored) = stored_by_election(ctx, election)?;
        let mine: Vec<(Json, Json)> = stored
            .iter()
            .filter(|(owner, ..)| *owner == json!(title))
            .map(|(_, ballot_id, _, source)| (ballot_id.clone(), source.clone()))
            .collect();
        if mine.len() != 1 {
            return Err(assertion(format!(
                "{title} stores {} ballots, expected 1",
                mine.len()
            )));
        }
        let (ballot_id, source) = &mine[0];
        if *source == json!("box") {
            let receipt = receipts.get(&title).ok_or_else(|| py::key_error(&title))?;
            if *ballot_id != json!(receipt) {
                return Err(assertion(format!(
                    "{title} stores ballot {}, the receipt shows {receipt}",
                    py::str(ballot_id)
                )));
            }
        } else {
            ctx.info(format!(
                "The stored row of {title} carries the {} ID, so the receipt is not compared with it.",
                repr(source)
            ));
        }
        let ids: Vec<&Json> = titles
            .iter()
            .filter(|(_, known)| *known == json!(title))
            .map(|(id, _)| id)
            .collect();
        let election_id = py::str(py::single(ids)?);
        let mut counts: Vec<(Json, i64)> = Vec::new();
        for (name, count) in election.channel_counts(&election_id)? {
            let count = json_int(&count)?;
            if count != 0 {
                counts.push((name, count));
            }
        }
        if counts != vec![(json!(channel), 1)] {
            return Err(assertion(format!(
                "{title} counts voters per channel {}, expected {{{}: 1}}",
                counts_repr(&counts),
                repr_str(&channel)
            )));
        }
        ctx.info(format!(
            "{title} stores one ballot, its voter counted on the {channel} channel only."
        ));
        Ok(Value::None)
    })
}

fn kw_stored_receipts(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    let receipts: Vec<String> =
        ctx.with_this::<BallotBehaviour, _>(|me, _| me.receipts.values().cloned().collect())?;
    with_target(ctx, |election, ctx| {
        let rows = election.stored_ballots(ctx)?;
        let hidden = rows
            .iter()
            .filter(|row| row.get("ballot_id_source") != Some(&json!("box")))
            .count();
        if hidden > 0 {
            return Err(assertion(format!(
                "{hidden} stored row(s) carry no ballot-box ID, so they cannot be compared with the receipts"
            )));
        }
        let mut stored: Vec<Vec<Json>> = rows
            .iter()
            .map(|row| {
                Ok(vec![
                    py::at(row, "ballot_id")?.clone(),
                    py::at(row, "status")?.clone(),
                ])
            })
            .collect::<Result<_, Failure>>()?;
        sort_rows(&mut stored);
        let mut expected: Vec<Vec<Json>> = receipts
            .iter()
            .map(|id| vec![json!(id), json!("valid")])
            .collect();
        sort_rows(&mut expected);
        if stored != expected {
            return Err(assertion(format!(
                "Stored ballots {}, expected {}",
                tuples_repr(&stored),
                tuples_repr(&expected)
            )));
        }
        Ok(Value::None)
    })
}

// ----- Page keywords ---------------------------------------------------------------------------

/// The script that reads a review note's message without its severity label.
pub const NOTE_MESSAGE: &str = "content => {
                    const copy = content.cloneNode(true)
                    copy.querySelectorAll('.warn-box-severity').forEach(label => label.remove())
                    return copy.textContent
                }";

fn first_visible<'a>(page: &Page, choices: &[(&'a str, &str)]) -> Result<&'a str, Failure> {
    session::first_visible(page, choices, TRANSITION_MS)
}

/// Runs a page keyword with this library's state and the voter's page.
fn on_page(
    ctx: &mut Ctx<'_>,
    f: impl FnOnce(&mut BallotBehaviour, &Page, &mut Ctx<'_>) -> Result<(), Failure>,
) -> KwResult {
    let page = voter_page(ctx)?;
    ctx.on::<BallotBehaviour>(|me, ctx| f(me, &page, ctx).map(|()| Value::None))
}

/// Runs a page keyword that keeps no state of this library.
fn with_page(
    ctx: &mut Ctx<'_>,
    f: impl FnOnce(&Page, &mut Ctx<'_>) -> Result<(), Failure>,
) -> KwResult {
    let page = voter_page(ctx)?;
    f(&page, ctx).map(|()| Value::None)
}

/// Runs `f` with `PortalVoter`'s state.
fn with_voter<R>(
    ctx: &mut Ctx<'_>,
    f: impl FnOnce(&mut PortalVoter, &mut Ctx<'_>) -> Result<R, Failure>,
) -> Result<R, Failure> {
    ctx.with_library::<PortalVoter, _>("PortalVoter", f)?
}

/// The one voting option titled exactly `name`.
fn item(page: &Page, name: &str) -> Result<Locator, Failure> {
    let items = page
        .locator(VOTING_ITEM)
        .filter(Filter::default().has(page.locator_with(
            ITEM_TITLE,
            Filter::default().has_text(TextMatch::trimmed_exact(name)),
        )));
    the_one(&items, &format!("The option {}", repr_str(name)))
}

fn kw_open_and_start(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let title = args.string("title")?;
    with_page(ctx, |page, _| {
        ballot_layout::open_election(page, &title)?;
        portal_voter::start_voting(page)
    })
}

fn kw_mark(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    // Click each option's name in turn, as a voter does; what the screen keeps is checked apart.
    let wanted = names(&args.string("names")?);
    with_page(ctx, |page, _| {
        for name in &wanted {
            item(page, name)?.locator(ITEM_TITLE).click()?;
        }
        Ok(())
    })
}

fn kw_check_marked(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let expected_text = args.string("names")?;
    with_page(ctx, |page, _| {
        let items = page.locator(VOTING_ITEM);
        let mut marked = Vec::new();
        for index in 0..items.count()? {
            let item = items.nth(index as i64);
            let checkbox = item.locator(ITEM_INPUT);
            if checkbox.count()? > 0 && checkbox.first().is_checked()? {
                marked.push(item.locator(ITEM_TITLE).inner_text()?.trim().to_string());
            }
        }
        if marked != names(&expected_text) {
            return Err(assertion(format!(
                "The marked options are {}, expected {expected_text}",
                if marked.is_empty() {
                    "none".to_string()
                } else {
                    py::repr_list(&marked)
                }
            )));
        }
        Ok(())
    })
}

fn kw_no_candidate_boxes(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with_page(ctx, |page, _| {
        let boxes = ballot_layout::count_settled(
            page,
            ballot_layout::VOTING_CONTEST,
            &format!("{VOTING_ITEM} {ITEM_INPUT}"),
        )?;
        if boxes > 0 {
            return Err(assertion(format!("{boxes} candidate checkboxes are shown")));
        }
        Ok(())
    })
}

fn kw_rank(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let name = args.string("name")?;
    let position = seen::ordinal(&args.string("ordinal")?)?;
    with_page(ctx, |page, _| {
        item(page, &name)?.locator(POSITION_SELECT).click()?;
        let options = page.locator(POSITION_OPTION);
        options.nth(position as i64).click()?;
        options
            .first()
            .wait_for_with(WaitFor::default().state(WaitState::Hidden))?;
        Ok(())
    })
}

fn kw_write_in(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let text = args.string("text")?;
    let name = args.string("name")?;
    with_page(ctx, |page, _| {
        let item = item(page, &name)?;
        if !item.locator(ITEM_INPUT).is_checked()? {
            item.locator(ITEM_TITLE).click()?;
        }
        the_one(
            &item.locator(WRITE_IN_FIELD),
            &format!("The write-in field of {name}"),
        )?
        .fill(&text)?;
        Ok(())
    })
}

fn kw_write_in_field(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let name = args.string("name")?;
    let what = args.string("what")?;
    with_page(ctx, |page, _| {
        let fields = item(page, &name)?.locator(WRITE_IN_FIELD).count()?;
        let actual = match fields {
            1 => "a".to_string(),
            0 => "no".to_string(),
            other => other.to_string(),
        };
        if actual != what {
            return Err(assertion(format!(
                "{name} offers {actual} write-in field(s), expected {what}"
            )));
        }
        Ok(())
    })
}

fn kw_press_next(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on_page(ctx, |me, page, ctx| {
        session::click(page, NEXT, "Next on the voting page", ACTION_MS)?;
        let reached = first_visible(page, &[("review", REVIEW_CAST), ("dialog", NEXT_DIALOG)])?;
        let outcome = if reached == "review" {
            seen::next_outcome(None, false)
        } else {
            let paper = the_one(&page.locator(NEXT_DIALOG), "The validation dialog")?;
            let title = paper.locator(DIALOG_TITLE).inner_text()?.trim().to_string();
            let content = flat(&paper.locator(".dialog-content").first().inner_text()?);
            ctx.info(format!(
                "The validation dialog {} reads: {content}",
                repr_str(&title)
            ));
            seen::next_outcome(Some(&title), paper.locator(".cancel-button").count()? > 0)
        };
        ctx.info(format!("Next led to {outcome}."));
        me.next_seen = Some(outcome);
        Ok(())
    })
}

fn dismiss(page: &Page) -> Result<(), Failure> {
    let paper = the_one(&page.locator(NEXT_DIALOG), "The validation dialog")?;
    paper.locator(".ok-button").click()?;
    paper.wait_for_with(WaitFor::default().state(WaitState::Hidden))?;
    Ok(())
}

fn kw_continue_past(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with_page(ctx, |page, _| {
        dismiss(page)?;
        page.locator(REVIEW_CAST)
            .wait_for_with(WaitFor::default().timeout(TRANSITION_MS))?;
        Ok(())
    })
}

fn kw_back_to_ballot(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with_page(ctx, |page, _| {
        dismiss(page)?;
        page.locator(NEXT).wait_for()?;
        Ok(())
    })
}

fn kw_check_decline(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let verb = args.string("verb")?;
    with_page(ctx, |page, _| {
        first_visible(page, &[("start", START_BUTTON)])?;
        let shown = page.locator(DECLINE_BUTTON).count()? > 0;
        if shown != (verb == "offer") {
            return Err(assertion(format!(
                "The decline to vote control is {}",
                if shown { "shown" } else { "absent" }
            )));
        }
        Ok(())
    })
}

/// Each review note as the WarnBox renders it (ui-essentials WarnBox.tsx:98-106):
/// a visually hidden severity label, then the message. Both are read in their
/// own scope.
fn review_notes(page: &Page, ctx: &mut Ctx<'_>) -> Result<Vec<Json>, Failure> {
    let notes = page.locator(REVIEW_NOTES);
    let mut read = Vec::new();
    for index in 0..notes.count()? {
        let note = notes.nth(index as i64);
        let labels: Vec<String> = note
            .locator(NOTE_SEVERITY)
            .all_text_contents()?
            .iter()
            .map(|label| label.trim().trim_end_matches(':').trim().to_string())
            .collect();
        let message = note.locator(NOTE_CONTENT).evaluate(NOTE_MESSAGE)?;
        read.push(json!({
            "severity": labels.join(" | "),
            "message": flat(&py::str(&message)),
            "key": note.get_attribute("data-warn-id")?,
        }));
    }
    ctx.info(format!("The review notes: {}", repr(&json!(read))));
    Ok(read)
}

fn kw_blank_label(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    // The review labels an empty contest with BlankAnswer (ui-essentials BlankAnswer.tsx:33):
    // "Blank ballot" for a wholly blank ballot (Question.tsx:489-491), otherwise the
    // default "Blank Vote" (Question.tsx:509-515).
    let label = args.string("label")?;
    with_page(ctx, |page, _| {
        let shown = texts(page, REVIEW_BLANK_LABEL)?;
        if shown != [label.clone()] {
            return Err(assertion(format!(
                "The review labels the empty choice {}, expected [{}]",
                py::repr_list(&shown),
                repr_str(&label)
            )));
        }
        Ok(())
    })
}

fn kw_no_review_notes(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with_page(ctx, |page, ctx| {
        let notes = review_notes(page, ctx)?;
        if !notes.is_empty() {
            return Err(assertion(format!(
                "The review shows {} note(s): {}",
                notes.len(),
                repr(&json!(notes))
            )));
        }
        Ok(())
    })
}

/// The note `given` describes: `severity`, `message` and optionally `key` (the
/// message key). The message quotes the OVCS text; another product's own wording
/// is compared (P8).
fn expected_note(given: &[(String, String)]) -> Result<Map<String, Json>, Failure> {
    let parts: BTreeSet<&str> = given.iter().map(|(part, _)| part.as_str()).collect();
    let known = ["severity", "message", "key"];
    if parts.iter().any(|part| !known.contains(part))
        || !parts.contains("severity")
        || !parts.contains("message")
    {
        return Err(py::value_error(format!(
            "Give severity= and message= (and optionally key=), not {}",
            py::repr_list(&parts.into_iter().collect::<Vec<_>>())
        )));
    }
    let mut expected = Map::new();
    for (part, value) in given {
        let value = if part == "message" {
            seen::portal_text(value)?
        } else {
            value.clone()
        };
        expected.insert(part.clone(), json!(value));
    }
    Ok(expected)
}

/// The review must show exactly one note, as `expected` describes it.
fn check_review_note(notes: &[Json], expected: &Map<String, Json>) -> Result<(), Failure> {
    if notes.len() != 1 {
        return Err(assertion(format!(
            "The review shows {} notes, expected exactly 1: {}",
            notes.len(),
            repr(&json!(notes))
        )));
    }
    let note = &notes[0];
    let mut wrong = Map::new();
    let mut wanted = Map::new();
    for (part, value) in expected {
        let read = note.get(part).cloned().unwrap_or(Json::Null);
        if read != *value {
            wrong.insert(part.clone(), read);
            wanted.insert(part.clone(), value.clone());
        }
    }
    if !wrong.is_empty() {
        return Err(assertion(format!(
            "The review note reads {}, expected {}",
            repr(&Json::Object(wrong)),
            repr(&Json::Object(wanted))
        )));
    }
    Ok(())
}

fn kw_review_note(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    // Exactly one note: `severity`, `message` and optionally `key` (the message key).
    let expected = expected_note(&py::kwargs_text(args))?;
    with_page(ctx, |page, ctx| {
        check_review_note(&review_notes(page, ctx)?, &expected)
    })
}

/// The review's contest titles, each stripped.
fn review_contests(page: &Page) -> Result<Vec<String>, Failure> {
    texts(page, REVIEW_CONTEST_TITLE)
}

fn varargs(args: &Args) -> Vec<String> {
    args.varargs.iter().map(Value::to_robot_string).collect()
}

fn kw_review_contests(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let expected = varargs(args);
    with_page(ctx, |page, _| {
        let actual = review_contests(page)?;
        if actual != expected {
            return Err(assertion(format!(
                "The review lists {}, expected {}",
                py::repr_list(&actual),
                py::repr_list(&expected)
            )));
        }
        Ok(())
    })
}

fn kw_review_contests_unordered(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let mut expected = varargs(args);
    expected.sort();
    with_page(ctx, |page, ctx| {
        let actual = review_contests(page)?;
        let mut sorted = actual.clone();
        sorted.sort();
        if sorted != expected {
            return Err(assertion(format!(
                "The review lists {}, expected {} in some order",
                py::repr_list(&actual),
                py::repr_list(&expected)
            )));
        }
        ctx.info(format!("The review lists {}.", py::repr_list(&actual)));
        Ok(())
    })
}

/// "the ballot ID shown on the review is noted": into `PortalVoter`'s `review_id`.
fn note_review_id(voter: &mut PortalVoter, page: &Page, ctx: &mut Ctx<'_>) -> Result<(), Failure> {
    let shown = the_one(&page.locator(REVIEW_BALLOT_ID), "The review's ballot ID")?;
    let review_id = seen::ballot_id(&shown.inner_text()?)?;
    ctx.info(format!("The review shows ballot ID {review_id}."));
    voter.review_id = Some(review_id);
    Ok(())
}

fn kw_note_review_id(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    let page = voter_page(ctx)?;
    with_voter(ctx, |voter, ctx| note_review_id(voter, &page, ctx))?;
    Ok(Value::None)
}

fn kw_challenge(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    let page = voter_page(ctx)?;
    with_voter(ctx, |voter, ctx| {
        note_review_id(voter, &page, ctx)?;
        portal_voter::challenge(voter, ctx)?;
        ctx.with_library::<BatteryElection, _>("BatteryElection", |election, ctx| {
            portal_voter::check_opens(voter, election, ctx)
        })??;
        portal_voter::check_ballot_id(voter, ctx)
    })?;
    Ok(Value::None)
}

fn kw_back_to_list(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with_voter(ctx, portal_voter::sign_in)?;
    Ok(Value::None)
}

fn kw_cast(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on_page(ctx, |me, page, ctx| {
        page.locator(REVIEW_CAST).click()?;
        let reached = first_visible(
            page,
            &[
                ("the login form", LOGIN_BUTTON),
                ("the cast confirmation", CONFIRM_OK),
                ("the receipt", RECEIPT),
                ("a cast error", CAST_ERROR),
            ],
        )?;
        ctx.info(format!("After Cast the voter met {reached}."));
        me.cast_seen = Some(reached.to_string());
        Ok(())
    })
}

fn kw_sign_in_again(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    let page = voter_page(ctx)?;
    let username = with_target(ctx, |election, _| election.voter(1))?;
    sign_in_again(&page, &username)?;
    Ok(Value::None)
}

/// "the voter signs in again to confirm the cast": the step-up login, then the receipt.
///
/// # Errors
/// When the realm refuses the sign-in, or the receipt does not appear.
pub fn sign_in_again<P: Surface>(page: &P, username: &str) -> Result<(), Failure> {
    // A step-up login may keep the username and ask only for the password.
    let fields: Vec<(&str, &str)> = if page.locator("input[name=\"username\"]").count()? > 0 {
        vec![("username", username)]
    } else {
        Vec::new()
    };
    // The synthetic census sets each voter's password to the username.
    session::keycloak_login(page, &fields, username)?;
    // With maxAge=0 the realm can run both the basic username form and
    // the gold password-only step. Never resubmit the same login form.
    if !fields.is_empty() {
        let step = session::first_visible(
            page,
            &[
                ("receipt", RECEIPT),
                ("login error", "#input-error, #kc-error-message"),
                (
                    "gold password",
                    "form:not(:has(input[name=\"username\"])) #kc-login",
                ),
            ],
            TRANSITION_MS,
        )?;
        if step == "login error" {
            return Err(assertion(
                "The realm refused the voter's sign-in before the gold step",
            ));
        }
        if step == "gold password" {
            session::keycloak_login(page, &[], username)?;
        }
    }
    page.locator(RECEIPT).wait_visible(TRANSITION_MS)?;
    Ok(())
}

fn kw_read_receipt(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let title = args.string("title")?;
    on_page(ctx, |me, page, ctx| {
        page.locator(RECEIPT_ID)
            .wait_for_with(WaitFor::default().timeout(TRANSITION_MS))?;
        let receipt = seen::ballot_id(&page.locator(RECEIPT_ID).inner_text()?)?;
        ctx.info(format!(
            "The receipt for {title} shows ballot ID {receipt}."
        ));
        me.receipts.insert(title.clone(), receipt);
        Ok(())
    })
}

/// How long the voting screen may take to settle after a refusal: the portal
/// encrypts an accepted ballot synchronously on the page's main thread
/// (useEncryptBallotForReview.ts), then its route action redirects to the
/// review with no loader in between. A page whose main thread stays busy, or
/// that never holds still on the voting screen, fails after it.
const SETTLE_MS: f64 = 30_000.0;
/// Animation frames in a row the voting screen must hold, unchanged, with
/// Next shown and no dialog or review: a frame runs only once the main thread
/// is free, so a pending encryption or route change shows within them. About
/// half a second is enough: the portal encrypts inside the click handler that
/// would wrongly continue (VotingScreen.tsx, finallyEncryptAndReview), so no
/// frame runs until it has finished, and its route action then only reads the
/// form and redirects to the review, which has no loader (electionRoutes.tsx):
/// the path changes a few tasks later, well within these frames, and a later
/// route ends the wait at once and fails the check.
const SETTLED_FRAMES: u32 = 30;
/// The review screen, whatever it shows.
const REVIEW_SCREEN: &str = ".review-screen";
/// The voting portal's route of the voting screen and those after it
/// (`packages/voting-portal/src/routes/electionRoutes.tsx`).
const VOTE_ROUTE: &str = "/vote";
const LATER_ROUTES: [&str; 2] = ["/review", "/confirmation"];

/// Why the page is not the voting screen: `None` when its route is the
/// voting screen's, Next shows and no review marker does.
fn not_voting(path: &str, next: usize, review: usize, cast: usize) -> Option<String> {
    let path = path.trim_end_matches('/');
    if let Some(later) = LATER_ROUTES.iter().find(|route| path.ends_with(*route)) {
        return Some(format!("the page moved on to {later} ({path})"));
    }
    if !path.ends_with(VOTE_ROUTE) {
        return Some(format!(
            "the page is not the voting screen's route ({path})"
        ));
    }
    if review > 0 || cast > 0 {
        return Some(format!(
            "the review shows ({review} review screen(s), {cast} cast button(s))"
        ));
    }
    (next == 0).then(|| "Next is gone".to_string())
}

/// The page function that holds until the voting screen settles: true once
/// it has shown the voting route with Next, no dialog and no review for
/// [`SETTLED_FRAMES`] frames in a row, or as soon as it moves on to a later
/// screen (which the check after it reports).
fn settled_function() -> String {
    let selectors = json!({
        "next": NEXT,
        "review": REVIEW_SCREEN,
        "cast": REVIEW_CAST,
        "dialog": DIALOG_TITLE,
        "vote": VOTE_ROUTE,
        "later": LATER_ROUTES,
        "frames": SETTLED_FRAMES,
    });
    format!(
        "() => {{\n\
         const s = {selectors};\n\
         const state = window.__stepRobotSettle ??= {{frames: 0}};\n\
         const path = location.pathname.replace(/\\/+$/, '');\n\
         if (s.later.some(route => path.endsWith(route)) || document.querySelector(s.review) || document.querySelector(s.cast)) return true;\n\
         const voting = path.endsWith(s.vote) && document.querySelector(s.next) && !document.querySelector(s.dialog);\n\
         state.frames = voting ? state.frames + 1 : 0;\n\
         return state.frames >= s.frames;\n\
         }}"
    )
}

fn kw_still_voting(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with_page(ctx, |page, ctx| {
        first_visible(page, &[("voting", NEXT)])?;
        page.evaluate("() => { delete window.__stepRobotSettle }")?;
        // Polled once per animation frame (Playwright's default): it settles as
        // soon as the page has held still, never after a fixed delay.
        let settled = page.wait_for_function(&settled_function(), None, Wait::ms(SETTLE_MS));
        if let Err(error) = settled {
            if !error.is_timeout() {
                return Err(error.into());
            }
            return Err(assertion(format!(
                "The voting screen did not settle within {}s after the refusal: its main \
                 thread, which encrypts a ballot, stayed busy, or the page kept changing; \
                 the page shows {}",
                SETTLE_MS / 1000.0,
                session::shown(page, NEXT)
            )));
        }
        let path = py::str(&page.evaluate("() => window.location.pathname")?);
        let found = not_voting(
            &path,
            page.locator(NEXT).count()?,
            page.locator(REVIEW_SCREEN).count()?,
            page.locator(REVIEW_CAST).count()?,
        );
        if let Some(problem) = found {
            return Err(assertion(format!(
                "The voter did not stay on the voting screen after the refusal: {problem}"
            )));
        }
        ctx.info(format!(
            "Still on the voting screen ({path}) after the refusal: it held still for \
             {SETTLED_FRAMES} frames with no review."
        ));
        Ok(())
    })
}

/// The keywords that drive the voter's page.
fn page_keywords() -> Vec<KeywordDef> {
    vec![
        KeywordDef::native(
            "the voter opens \"${title}\" and starts voting",
            &[],
            kw_open_and_start,
        ),
        KeywordDef::native("the voter marks ${names}", &[], kw_mark),
        KeywordDef::native("the voter unmarks ${names}", &[], kw_mark),
        KeywordDef::native(
            "the marked options should be ${names}",
            &[],
            kw_check_marked,
        ),
        KeywordDef::native(
            "the candidates should have no checkboxes",
            &[],
            kw_no_candidate_boxes,
        ),
        KeywordDef::native("the voter ranks ${name} ${ordinal}", &[], kw_rank),
        KeywordDef::native(
            "the voter writes in \"${text}\" for ${name}",
            &[],
            kw_write_in,
        ),
        KeywordDef::native(
            "${name} should offer ${what} write-in field",
            &[],
            kw_write_in_field,
        ),
        KeywordDef::native("the voter presses Next", &[], kw_press_next),
        KeywordDef::native(
            "the voter continues past the warning",
            &[],
            kw_continue_past,
        ),
        KeywordDef::native("the voter goes back to the ballot", &[], kw_back_to_ballot),
        KeywordDef::native(
            "the start screen should ${verb} the decline to vote control",
            &[],
            kw_check_decline,
        ),
        KeywordDef::native(
            "the review should show the empty choice as \"${label}\"",
            &[],
            kw_blank_label,
        ),
        KeywordDef::native("the review should note nothing", &[], kw_no_review_notes),
        KeywordDef::native("the review should note", &["**expected"], kw_review_note),
        KeywordDef::native(
            "the review should list the contests",
            &["*titles"],
            kw_review_contests,
        ),
        KeywordDef::native(
            "the review should list the contests, in any order",
            &["*titles"],
            kw_review_contests_unordered,
        ),
        KeywordDef::native(
            "the ballot ID shown on the review is noted",
            &[],
            kw_note_review_id,
        ),
        KeywordDef::native(
            "the voter challenges the ballot and it opens",
            &[],
            kw_challenge,
        ),
        KeywordDef::native(
            "the voter returns to the election list",
            &[],
            kw_back_to_list,
        ),
        KeywordDef::native("the voter casts the ballot from the review", &[], kw_cast),
        KeywordDef::native(
            "the voter signs in again to confirm the cast",
            &[],
            kw_sign_in_again,
        ),
        KeywordDef::native(
            "the receipt for \"${title}\" should show a ballot ID",
            &[],
            kw_read_receipt,
        ),
        KeywordDef::native(
            "the voting screen should still be open with no cast button",
            &[],
            kw_still_voting,
        ),
    ]
}

/// The library definition.
pub fn library() -> LibraryDef {
    let mut keywords = vec![
        KeywordDef::native("a council election \"${title}\" with its contest \"${contest_name}\"", &[], kw_plain_election),
        KeywordDef::native("in \"${title}\", the election setting \"${path}\" is ${value}", &[], kw_election_setting_in),
        KeywordDef::native("in \"${title}\", the contest setting \"${path}\" is ${value}", &[], kw_contest_setting_in),
        KeywordDef::native(
            "in \"${title}\", the contest ${contest_name} setting \"${path}\" is ${value}",
            &[],
            kw_named_contest_setting_in,
        ),
        KeywordDef::native(
            "in \"${title}\", the fixture leaves out the contest setting \"${path}\"",
            &[],
            kw_contest_setting_left_out,
        ),
        KeywordDef::native(
            "in \"${title}\", the candidate ${name} setting \"${path}\" is ${value}",
            &[],
            kw_candidate_setting_in,
        ),
        KeywordDef::native("in \"${title}\", a second contest \"${contest_name}\" for ${names}", &[], kw_second_contest_in),
        KeywordDef::native("in \"${title}\", the slate configuration is ${text}", &[], kw_slates_in),
        KeywordDef::native("the shared ${name} event is prepared for \"${title}\"", &[], kw_shared_event),
        KeywordDef::native("the event offers the kiosk channel and opens it with online voting", &[], kw_offer_kiosk),
        KeywordDef::native(
            "a council election \"${title}\" whose contest setting \"${path}\" is ${value}",
            &[],
            kw_election_with_contest_setting,
        ),
        KeywordDef::native(
            "a council election \"${title}\" whose setting \"${path}\" is ${value}",
            &[],
            kw_election_with_setting,
        ),
        KeywordDef::native("every contest setting \"${path}\" is ${value}", &[], kw_every_contest),
        KeywordDef::native("every election setting \"${path}\" is ${value}", &[], kw_every_election),
        KeywordDef::native("every candidate is on the ${name} list", &[], kw_every_candidate_listed),
        KeywordDef::native("every contest offers ${kind} option \"${name}\"", &[], kw_every_contest_offers),
        KeywordDef::native("Next should lead to ${expected}", &[], kw_check_next),
        KeywordDef::native("casting should lead to ${expected}", &[], kw_check_cast),
        KeywordDef::native("the write-in should decode only with ${alphabet:base32|UTF-8}", &[], kw_check_alphabet),
        KeywordDef::native("the challenged ballot should read", &["**expected"], kw_check_decoded),
        KeywordDef::native("the stored ballots should be", &["*expectations"], kw_stored_per_election),
        KeywordDef::native(
            "the ballot stored for \"${title}\" should be the receipt's, cast through the ${channel} channel",
            &[],
            kw_stored_channel,
        ),
        KeywordDef::native("the event should store exactly the ballots on the receipts", &[], kw_stored_receipts),
    ];
    keywords.extend(page_keywords());
    LibraryDef {
        name: "BallotBehaviour".into(),
        scope: Scope::Test,
        create: || Box::new(BallotBehaviour::default()),
        keywords,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::libraries::fake_page::{FakePage, State};

    /// Review 10.1 #2: only a missing cast button was checked, at once, so a
    /// page still encrypting on its way to the review passed.
    /// Review round 4: the refusal check slept a fixed 5 s. The page function
    /// it waits on now holds for a run of frames on the voting screen, and is
    /// done at once when the page moves on. Run with node where there is one.
    #[test]
    fn the_voting_screen_settles_after_a_run_of_still_frames() {
        let script = format!(
            "const pages = {{vote: '/t/e/election/x/vote', review: '/t/e/election/x/review'}};\n\
             let path = pages.vote, next = true, dialog = false;\n\
             globalThis.window = globalThis;\n\
             globalThis.location = {{get pathname() {{ return path }}}};\n\
             globalThis.document = {{querySelector: selector => selector === {next} ? (next || null) : \n\
               selector === {dialog} ? (dialog || null) : null}};\n\
             const settled = {function};\n\
             const frames = () => {{ let n = 0; while (!settled()) {{ n++; if (n > 100) return -1 }} return n + 1 }};\n\
             const results = [];\n\
             results.push(frames());\n\
             delete window.__stepRobotSettle; dialog = true;\n\
             for (let i = 0; i < 20; i++) settled();\n\
             dialog = false; results.push(frames());\n\
             delete window.__stepRobotSettle; path = pages.review;\n\
             results.push(frames());\n\
             delete window.__stepRobotSettle; path = pages.vote; next = false;\n\
             results.push(frames());\n\
             console.log(JSON.stringify(results));",
            next = json!(NEXT),
            dialog = json!(DIALOG_TITLE),
            function = settled_function(),
        );
        let Ok(output) = std::process::Command::new("node")
            .arg("-e")
            .arg(&script)
            .output()
        else {
            eprintln!("no node: the page function is not run");
            return;
        };
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let frames = SETTLED_FRAMES as i64;
        assert_eq!(
            serde_json::from_slice::<Json>(&output.stdout).unwrap(),
            json!([frames, frames, 1, -1])
        );
    }

    #[test]
    fn still_voting_needs_the_voting_route_next_and_no_review() {
        let vote = "/tenant/t/event/e/election/x/vote";
        assert_eq!(not_voting(vote, 1, 0, 0), None);
        assert_eq!(not_voting(&format!("{vote}/"), 1, 0, 0), None);
        for (path, next, review, cast, finding) in [
            (
                "/tenant/t/event/e/election/x/review",
                1,
                0,
                0,
                "moved on to /review",
            ),
            (
                "/tenant/t/event/e/election/x/confirmation",
                0,
                0,
                0,
                "/confirmation",
            ),
            (
                "/tenant/t/event/e/election-chooser",
                1,
                0,
                0,
                "not the voting screen",
            ),
            (vote, 1, 1, 0, "the review shows"),
            (vote, 1, 0, 1, "the review shows"),
            (vote, 0, 0, 0, "Next is gone"),
        ] {
            let found = not_voting(path, next, review, cast).expect(finding);
            assert!(found.contains(finding), "{found}");
        }
    }

    // GoldSignInTests: the step-up login before the receipt.

    const USERNAME_FIELD: &str = "input[name=\"username\"]";
    const PASSWORD_FIELD: &str = "input[name=\"password\"]";
    const GOLD: &str = "form:not(:has(input[name=\"username\"])) #kc-login";
    const LOGIN_ERROR: &str = "#input-error, #kc-error-message";

    /// A Keycloak form, with the username field when `username`; submitting it
    /// leads where `next` says.
    fn login_form(username: bool, next: impl Fn(&mut State) + 'static) -> FakePage {
        let page = FakePage::showing(&[("#kc-login", ""), (PASSWORD_FIELD, "")]);
        if username {
            page.state.borrow_mut().show(USERNAME_FIELD, "");
        }
        page.on_click("#kc-login", next);
        page
    }

    fn logins(page: &FakePage) -> Vec<String> {
        page.calls()
            .into_iter()
            .filter(|call| call.starts_with("fill ") || call.starts_with("click "))
            .collect()
    }

    #[test]
    fn two_different_forms_precede_the_receipt() {
        let page = login_form(true, |state| {
            if state.shown.contains_key(USERNAME_FIELD) {
                state.remove(USERNAME_FIELD);
                state.show(GOLD, "");
            } else {
                state.show(RECEIPT, "");
            }
        });
        sign_in_again(&page, "synthetic").expect("signed in");
        assert_eq!(
            logins(&page),
            [
                format!("fill {USERNAME_FIELD}"),
                format!("fill {PASSWORD_FIELD}"),
                "click #kc-login".to_string(),
                format!("fill {PASSWORD_FIELD}"),
                "click #kc-login".to_string(),
            ]
        );
        assert_eq!(page.state.borrow().values[PASSWORD_FIELD], "synthetic");
    }

    #[test]
    fn a_password_only_form_is_submitted_once() {
        let page = login_form(false, |state| state.show(RECEIPT, ""));
        sign_in_again(&page, "synthetic").expect("signed in");
        assert_eq!(
            logins(&page),
            [
                format!("fill {PASSWORD_FIELD}"),
                "click #kc-login".to_string()
            ]
        );
    }

    #[test]
    fn a_refused_login_is_never_resubmitted() {
        let page = login_form(true, |state| state.show(LOGIN_ERROR, "Invalid"));
        let message = sign_in_again(&page, "synthetic")
            .expect_err("refused")
            .message;
        assert!(message.contains("realm refused"), "{message}");
        let clicks = logins(&page)
            .into_iter()
            .filter(|call| call.starts_with("click"))
            .count();
        assert_eq!(clicks, 1);
    }

    fn election() -> BatteryElection {
        BatteryElection {
            document: fixtures::council_event("http://localhost:3000", "t").expect("fixture"),
            ..BatteryElection::default()
        }
    }

    fn contest_of<'a>(election: &'a BatteryElection, title: &str) -> &'a Json {
        let index = contest_in(election, title, None).expect("one contest");
        &election.document["contests"][index]
    }

    fn election_with_contest_setting(
        me: &mut BallotBehaviour,
        election: &mut BatteryElection,
        title: &str,
        path: &str,
        value: &str,
    ) {
        let (_, contest) = me.election_for(election, title, None).expect("election");
        write(
            &mut election.document["contests"][contest],
            path,
            &py::literal(value),
        )
        .expect("write");
    }

    fn election_with_setting(
        me: &mut BallotBehaviour,
        election: &mut BatteryElection,
        title: &str,
        path: &str,
        value: &str,
    ) {
        let (index, _) = me.election_for(election, title, None).expect("election");
        write(
            &mut election.document["elections"][index],
            path,
            &py::literal(value),
        )
        .expect("write");
    }

    #[test]
    fn the_negative_control_changes_only_the_write_in_alphabet() {
        for base32 in [true, false] {
            let actual = json!({"config": {"contests": [{"presentation": {"base32_writeins": base32}}]}, "choices": ["123"]});
            let control = other_alphabet(&actual, base32).expect("control");
            assert_eq!(control["choices"], actual["choices"]);
            assert_eq!(
                control["config"]["contests"][0]["presentation"]["base32_writeins"],
                json!(!base32)
            );
            assert!(other_alphabet(&actual, !base32).is_err());
        }
    }

    #[test]
    fn each_row_is_an_election_with_its_own_contest_value_and_external_ids() {
        let (mut me, mut election) = (BallotBehaviour::default(), election());
        let path = "presentation.blank_vote_policy";
        for (title, value) in [
            ("Blank allowed", "allowed"),
            ("Blank warned", "warn"),
            ("Blank refused", "not-allowed"),
        ] {
            election_with_contest_setting(&mut me, &mut election, title, path, value);
        }
        let document = &election.document;
        let titles: Vec<Json> = document["elections"]
            .as_array()
            .expect("elections")
            .iter()
            .map(|e| english_name(e).expect("name"))
            .collect();
        assert_eq!(
            titles,
            vec![
                json!("Blank allowed"),
                json!("Blank warned"),
                json!("Blank refused")
            ]
        );
        let externals: std::collections::BTreeSet<String> = document["elections"]
            .as_array()
            .expect("elections")
            .iter()
            .map(|e| py::str(&e["external_id"]))
            .collect();
        assert_eq!(externals.len(), 3);
        let contest_externals: std::collections::BTreeSet<String> = document["contests"]
            .as_array()
            .expect("contests")
            .iter()
            .map(|c| py::str(&c["external_id"]))
            .collect();
        assert_eq!(contest_externals.len(), 3);
        assert_eq!(
            settings::read(contest_of(&election, "Blank warned"), path).expect("read"),
            Some(json!("warn"))
        );
        assert_eq!(
            english_name(contest_of(&election, "Blank warned")),
            Some(json!("Blank warned seats"))
        );
        let refused = contest_of(&election, "Blank refused")["id"].clone();
        let mut names: Vec<String> = election.document["candidates"]
            .as_array()
            .expect("candidates")
            .iter()
            .filter(|c| c["contest_id"] == refused)
            .map(|c| py::str(&english_name(c).expect("name")))
            .collect();
        names.sort();
        assert_eq!(names, vec!["Alice", "Bob", "Carol"]);
    }

    #[test]
    fn an_added_election_does_not_inherit_an_earlier_rows_settings() {
        let (mut me, mut election) = (BallotBehaviour::default(), election());
        election_with_contest_setting(
            &mut me,
            &mut election,
            "Ties warned",
            "presentation.duplicated_rank_policy",
            "allowed-warn-and-dialog",
        );
        election_with_setting(
            &mut me,
            &mut election,
            "Ties warned",
            "presentation.cast_vote_confirm",
            "true",
        );
        me.election_for(&mut election, "Second", Some("Council seats"))
            .expect("second");
        let pristine = fixtures::council_event("http://localhost:3000", "t").expect("fixture");
        let second = contest_of(&election, "Second");
        assert_eq!(
            settings::read(second, "presentation.duplicated_rank_policy").expect("read"),
            settings::read(
                &pristine["contests"][0],
                "presentation.duplicated_rank_policy"
            )
            .expect("read")
        );
        let (index, _) = named(&election, "Second").expect("named");
        assert_eq!(
            settings::read(
                &election.document["elections"][index],
                "presentation.cast_vote_confirm"
            )
            .expect("read"),
            settings::read(&pristine["elections"][0], "presentation.cast_vote_confirm")
                .expect("read")
        );
        assert_eq!(english_name(second), Some(json!("Council seats")));
    }

    #[test]
    fn every_contest_gets_an_explicit_invalid_option_at_the_top() {
        let (mut me, mut election) = (BallotBehaviour::default(), election());
        election_with_contest_setting(
            &mut me,
            &mut election,
            "Invalid allowed",
            "presentation.invalid_vote_policy",
            "allowed",
        );
        election_with_contest_setting(
            &mut me,
            &mut election,
            "Invalid refused",
            "presentation.invalid_vote_policy",
            "not-allowed",
        );
        every_contest_offers(&mut election, "an explicit invalid", "Invalid vote")
            .expect("offered");
        let options: Vec<&Json> = election.document["candidates"]
            .as_array()
            .expect("candidates")
            .iter()
            .filter(|c| english_name(c) == Some(json!("Invalid vote")))
            .collect();
        assert_eq!(options.len(), 2);
        for option in options {
            assert_eq!(option["presentation"]["is_explicit_invalid"], json!(true));
            assert_eq!(
                option["presentation"]["invalid_vote_position"],
                json!("top")
            );
        }
        assert!(every_contest_offers(&mut election, "a blank", "Blank").is_err());
    }

    #[test]
    fn kiosk_statuses_match_each_election_by_title() {
        let (mut me, mut election) = (BallotBehaviour::default(), election());
        election_with_setting(
            &mut me,
            &mut election,
            "Offered",
            "voting_channels.kiosk",
            "true",
        );
        election_with_setting(
            &mut me,
            &mut election,
            "Withheld",
            "voting_channels.kiosk",
            "false",
        );
        offer_kiosk(&mut election).expect("offered");
        assert!(election.opens_kiosk);
        let expected = kiosk_expected(&election.document).expect("expected");
        assert_eq!(
            tuples_repr(&expected),
            "[('Offered', 'OPEN'), ('Withheld', 'NOT_STARTED')]"
        );
        let elections = election.document["elections"]
            .as_array()
            .expect("elections");
        let row = |election: &Json, status: &str| json!({"presentation": election["presentation"], "status": {"kiosk_voting_status": status}});
        let rows = vec![
            row(&elections[1], "NOT_STARTED"),
            row(&elections[0], "OPEN"),
        ];
        assert_eq!(kiosk_actual(&rows).expect("actual"), expected);
        let wrong = vec![
            row(&elections[1], "OPEN"),
            row(&elections[0], "NOT_STARTED"),
        ];
        assert_ne!(kiosk_actual(&wrong).expect("actual"), expected);
    }

    #[test]
    fn settings_by_election_title_reach_only_that_election() {
        let (mut me, mut election) = (BallotBehaviour::default(), election());
        me.election_for(&mut election, "One", Some("Council seats"))
            .expect("one");
        me.election_for(&mut election, "Two", Some("Council seats"))
            .expect("two");
        assert_eq!(
            named(&election, "Three").expect_err("missing").message,
            "0 elections are titled 'Three'"
        );
        assert_eq!(
            contest_in(&election, "Two", Some("Board"))
                .expect_err("missing")
                .message,
            "'Two' has 0 contests named 'Board'"
        );
        assert_eq!(names("nobody"), Vec::<String>::new());
        assert_eq!(
            names("Alice, Bob"),
            vec!["Alice".to_string(), "Bob".to_string()]
        );
        assert_eq!(
            counts_repr(&[(json!("A"), 1), (Json::Null, 2)]),
            "{'A': 1, None: 2}"
        );
    }
}

/// Ported from the kiosk, SharedEvent and ProductWording tests of
/// portal/test_ballot_behaviour.py. The stack is a fake Hasura and step-cli a
/// shell script; each test runs in a child process as its product.
#[cfg(test)]
mod logic {
    use std::ffi::OsStr;
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::output::Status;
    use crate::test_support::{
        fake_step_cli, in_child, run_suite, run_with_ctx, step_cli_lane, FakeHttp, Outcome, Probe,
        Request,
    };

    fn product(name: &str) -> [(&'static str, &OsStr); 1] {
        [("STEP_E2E_PRODUCT", OsStr::new(name))]
    }

    /// The council event with Offered offering the kiosk and Withheld not.
    fn kiosk_event() -> BatteryElection {
        let mut election = BatteryElection {
            document: fixtures::council_event("http://localhost:3000", "t").unwrap(),
            event: Some("event".into()),
            ..BatteryElection::default()
        };
        let mut me = BallotBehaviour::default();
        for (title, value) in [("Offered", "true"), ("Withheld", "false")] {
            let (index, _) = me.election_for(&mut election, title, None).unwrap();
            write(
                &mut election.document["elections"][index],
                "voting_channels.kiosk",
                &py::literal(value),
            )
            .unwrap();
        }
        offer_kiosk(&mut election).unwrap();
        election
    }

    fn row(election: &Json, status: &str) -> Json {
        json!({"presentation": election["presentation"], "status": {"kiosk_voting_status": status}})
    }

    /// `open_kiosk` with Hasura answering `rows`; its result and the fields read.
    fn open_with(election: &BatteryElection, rows: Json) -> (Result<(), String>, Vec<String>) {
        let http =
            FakeHttp::serve(move |_: &Request| (200, json!({"data": {"rows": rows}}).to_string()));
        http.point_the_stack_here();
        let mut builder = BatteryElection {
            document: election.document.clone(),
            event: election.event.clone(),
            ..BatteryElection::default()
        };
        let result = Arc::new(Mutex::new(None));
        let kept = result.clone();
        let outcome = run_with_ctx(move |ctx| {
            *kept.lock().unwrap() = Some(open_kiosk(ctx, &mut builder).map_err(|f| f.message));
            Ok(())
        });
        assert_eq!(outcome.status, Status::Pass, "{}", outcome.message);
        let result = result.lock().unwrap().take().unwrap();
        (result, http.queries())
    }

    fn fake_cli(directory: &std::path::Path) {
        fake_step_cli(
            &directory.join("bin").join("step-cli"),
            &directory.join("step-cli-calls"),
            "",
        );
    }

    /// From `Fixture.test_opening_the_kiosk_matches_each_election_even_if_rows_are_reordered`.
    #[test]
    fn opening_the_kiosk_matches_each_election_even_if_rows_are_reordered() {
        let Some(directory) = step_cli_lane(
            module_path!(),
            "opening_the_kiosk_matches_each_election_even_if_rows_are_reordered",
            &product("ovcs"),
        ) else {
            return;
        };
        fake_cli(&directory);
        let election = kiosk_event();
        let elections = election.document["elections"].as_array().unwrap().clone();
        let (offered, withheld) = (&elections[0], &elections[1]);
        assert_eq!(english_name(offered), Some(json!("Offered")));
        let (result, queries) = open_with(
            &election,
            json!([row(withheld, "NOT_STARTED"), row(offered, "OPEN")]),
        );
        result.unwrap();
        assert!(
            queries.last().unwrap().contains("{ presentation status }"),
            "{queries:?}"
        );
        let calls = std::fs::read_to_string(directory.join("step-cli-calls")).unwrap();
        assert!(
            calls.contains(
                "step update-event-voting-status --election-event-id event --voting-status OPEN --voting-channel KIOSK"
            ),
            "{calls}"
        );
        for wrong in [
            json!([row(withheld, "OPEN"), row(offered, "NOT_STARTED")]),
            json!([row(withheld, "OPEN"), row(offered, "OPEN")]),
            json!([row(offered, "OPEN")]),
            json!([]),
        ] {
            let (result, _) = open_with(&election, wrong.clone());
            assert!(result.is_err(), "{wrong}");
        }
    }

    /// From `Fixture.test_release_opens_the_kiosk_channel_in_every_election`.
    #[test]
    fn release_opens_the_kiosk_channel_in_every_election() {
        let Some(directory) = step_cli_lane(
            module_path!(),
            "release_opens_the_kiosk_channel_in_every_election",
            &product("release-10.1"),
        ) else {
            return;
        };
        fake_cli(&directory);
        let election = kiosk_event();
        let open = json!({"status": {"kiosk_voting_status": "OPEN"}});
        let (result, queries) = open_with(&election, json!([open, open]));
        result.unwrap();
        assert!(
            queries.last().unwrap().contains("{ status }"),
            "{queries:?}"
        );
        let (result, _) = open_with(
            &election,
            json!([open, {"status": {"kiosk_voting_status": "NOT_STARTED"}}]),
        );
        assert!(result.is_err());
    }

    /// From `SharedEvent.test_a_failed_preparation_fails_every_case_that_needs_it_with_the_reason`.
    #[test]
    fn a_failed_preparation_fails_every_case_that_needs_it_with_the_reason() {
        let runs = Arc::new(Mutex::new(0));
        let counted = runs.clone();
        let authored: Probe = Box::new(move |_| {
            *counted.lock().unwrap() += 1;
            Err(Failure::fail("import refused"))
        });
        let outcomes: Vec<Outcome> = run_suite(
            "*** Settings ***\nLibrary    BatteryElection\nLibrary    BallotBehaviour\n\
             Library    Probes\n\n*** Test Cases ***\nRound\n    \
             The shared looks event is prepared for \"Round icons\"\nSquare\n    \
             The shared looks event is prepared for \"Square icons\"\n\n\
             *** Keywords ***\nThe looks event\n    Probe authored\n",
            vec![("authored", authored)],
        );
        assert_eq!(outcomes[0].status, Status::Fail);
        assert!(
            outcomes[0]
                .message
                .starts_with("The shared looks event could not be prepared: ")
                && outcomes[0].message.contains("import refused"),
            "{}",
            outcomes[0].message
        );
        assert_eq!(outcomes[1].status, Status::Fail);
        assert!(
            outcomes[1]
                .message
                .contains("'Square icons' cannot be checked: ")
                && outcomes[1].message.contains("import refused"),
            "{}",
            outcomes[1].message
        );
        assert_eq!(*runs.lock().unwrap(), 1);
        assert!(!shared_events::building());
    }

    /// Runs `Next should lead to ${expected}` after Next led to `seen_title`.
    fn check_next(seen_title: &'static str, expected: &str) -> Outcome {
        let seen_next: Probe = Box::new(move |ctx| {
            ctx.with_library::<BallotBehaviour, _>("BallotBehaviour", |me, _| {
                me.next_seen = Some(seen::next_outcome(Some(seen_title), false));
            })
        });
        run_suite(
            &format!(
                "*** Settings ***\nLibrary    BallotBehaviour\nLibrary    Probes\n\n\
                 *** Test Cases ***\nCase\n    Probe seen\n    Next should lead to {expected}\n"
            ),
            vec![("seen", seen_next)],
        )
        .remove(0)
    }

    const REFUSAL: &str = "a refusal \"Your vote is invalid or blank\"";

    /// From `ProductWording.test_ovcs_compares_the_quoted_title`.
    #[test]
    fn ovcs_compares_the_quoted_title() {
        if !in_child(
            module_path!(),
            "ovcs_compares_the_quoted_title",
            &product("ovcs"),
        ) {
            return;
        }
        let passed = check_next("Your vote is invalid or blank", REFUSAL);
        assert_eq!(passed.status, Status::Pass, "{}", passed.message);
        assert_eq!(
            check_next("Invalid or blank vote", REFUSAL).status,
            Status::Fail
        );
    }

    /// From `ProductWording.test_release_compares_its_own_title`.
    #[test]
    fn release_compares_its_own_title() {
        if !in_child(
            module_path!(),
            "release_compares_its_own_title",
            &product("release-10.1"),
        ) {
            return;
        }
        let passed = check_next("Invalid or blank vote", REFUSAL);
        assert_eq!(passed.status, Status::Pass, "{}", passed.message);
        assert_eq!(
            check_next("Your vote is invalid or blank", REFUSAL).status,
            Status::Fail
        );
    }

    fn note(message: &str) -> Vec<Json> {
        vec![json!({"severity": "Information", "message": message, "key": "errors.explicit.alert"})]
    }

    fn given(parts: &[(&str, &str)]) -> Vec<(String, String)> {
        parts
            .iter()
            .map(|(part, value)| ((*part).to_string(), (*value).to_string()))
            .collect()
    }

    const COUNTED_INVALID: &str = "This selection will be counted as an invalid vote";

    /// From `ProductWording.test_release_reads_its_own_review_note`.
    #[test]
    fn release_reads_its_own_review_note() {
        if !in_child(
            module_path!(),
            "release_reads_its_own_review_note",
            &product("release-10.1"),
        ) {
            return;
        }
        let expected = expected_note(&given(&[
            ("severity", "Information"),
            ("message", COUNTED_INVALID),
            ("key", "errors.explicit.alert"),
        ]))
        .unwrap();
        check_review_note(
            &note("Selection marked will be considered invalid vote."),
            &expected,
        )
        .unwrap();
        assert!(check_review_note(&note(COUNTED_INVALID), &expected).is_err());
    }

    /// From `ProductWording.test_ovcs_reads_the_quoted_review_note`.
    #[test]
    fn ovcs_reads_the_quoted_review_note() {
        if !in_child(
            module_path!(),
            "ovcs_reads_the_quoted_review_note",
            &product("ovcs"),
        ) {
            return;
        }
        let expected = expected_note(&given(&[
            ("severity", "Information"),
            ("message", COUNTED_INVALID),
        ]))
        .unwrap();
        check_review_note(&note(COUNTED_INVALID), &expected).unwrap();
    }
}
