// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `PortalVoter`: one synthetic voter in a real browser on the voting portal.
//! Ported from `scripts/e2e/robot/battery/portal/PortalVoter.py`, without the
//! keywords that drive the page (see [`super::browser`]).
//!
//! Each case gets a fresh browser context and the first synthetic voter of the
//! case's own election event (see `BatteryElection`). The challenged ballot is
//! downloaded into a private temporary directory and opened with the product's
//! sequent-core tool (`battery_audit_ballot`, [`super::audit_tool`]) outside the
//! portal session; only its meaning and the verification verdict are logged.
//! The cast ballot is never opened.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Map, Value as Json};

use super::audit_tool;
use super::battery_election::BatteryElection;
use super::browser::Page;
use super::observations::{self as seen, tuples_repr};
use super::py::{self, assertion, repr, repr_str};
use super::settings::is_falsy;
use super::{fixtures, product};
use crate::exec::Ctx;
use crate::library::{Args, Failure, KeywordDef, KwResult, Library, LibraryDef, Scope};
use crate::value::Value;

/// The alert the portal adds to an under-voted contest.
pub const UNDER_VOTE: &str = "errors.implicit.underVote";
/// The event realm attribute the login theme reads.
pub const CREDENTIAL_POLICY: &str = "credential-input-policy";

// Selectors, each from the OVCS source; README.md lists file and line.
pub const LOGIN_BUTTON: &str = "#kc-login";
pub const CLICK_TO_VOTE: &str = ".election-item .click-to-vote-button";
/// The ballot list's error or notice in place of the description (ElectionSelectionScreen.tsx:655).
pub const CHOOSER_WARNING: &str = ".election-selection-screen .election-selection-warning";
pub const START_VOTING: &str = ".start-voting-button";
pub const DEMO_DIALOG: &str = ".demo-dialog";
pub const ELIGIBILITY_CHECKBOX: &str = ".security-confirmation-checkbox input[type=checkbox]";
pub const VOTING_SCREEN: &str = ".voting-screen.screen";
pub const VOTING_CANDIDATE: &str = ".voting-screen .contest .candidate-item";
pub const CANDIDATE_TITLE: &str = ".candidate-title";
pub const CANDIDATE_INPUT: &str = "input.candidate-input";
pub const NEXT_BUTTON: &str = ".voting-screen .next-button";
pub const NEXT_WARNING: &str = ".ballot-validation-dialog .dialog-paper";
pub const REVIEW_CAST: &str = ".review-screen .cast-ballot-button";
pub const REVIEW_CANDIDATE_TITLE: &str = ".review-screen .contest .candidate-item .candidate-title";
pub const REVIEW_BALLOT_ID: &str = ".review-screen .hash-text";
pub const REVIEW_HELP_BUTTON: &str = ".review-screen .hash-help-button";
pub const HELP_DIALOG: &str = ".review-ballot-id-help-dialog";
pub const ROW_AUDIT_BUTTON: &str = ".review-actions .actions-container .audit-button";
pub const AUDIT_CONFIRM: &str = ".audit-ballot-dialog .ok-button";
pub const AUDIT_SCREEN_DOWNLOAD: &str = ".audit-screen .download-auditable-ballot-button";
pub const RESTART: &str = ".audit-screen .restart-voting-button";
pub const AUDIT_DATA: &str = ".audit-screen .auditable-ballot-data";
pub const UNFILLED_DIALOG: &str = ".unfilled-contests-dialog";
pub const UNFILLED_OK: &str = ".unfilled-contests-dialog .ok-button";
pub const UNFILLED_ITEM: &str = ".unfilled-contests-dialog .unfilled-contest";
pub const CONFIRM_DIALOG: &str = ".confirm-cast-ballot-dialog";
pub const CONFIRM_OK: &str = ".confirm-cast-ballot-dialog .ok-button";
pub const CONFIRM_PAPER: &str = ".confirm-cast-ballot-dialog .dialog-paper";
/// The dialogs at cast whose paper a step captures or accepts.
pub const DIALOGS_AT_CAST: [&str; 2] = ["unfilled", "confirm"];
pub const RECEIPT_ID: &str = ".confirmation-screen .ballot-id-value-desktop";
pub const CONTEST_INSTRUCTION: &str = ".voting-screen .contest .contest-description";
pub const CONFIRMATION_SCREEN: &str = ".confirmation-screen";

/// The paper selector of the dialog `kind` ("unfilled" or "confirm") on the
/// product under test. On OVCS both dialogs at cast are the ui-essentials
/// Dialog (paper "dialog-paper"); release 10.1's unfilled-positions dialog is a
/// SlateDialog (paper "slate-dialog-paper").
///
/// # Errors
/// When the product is unknown, or `KeyError` for another kind.
pub fn dialog_paper(kind: &str) -> Result<String, Failure> {
    match kind {
        "confirm" => Ok(CONFIRM_PAPER.into()),
        "unfilled" if product::is_ovcs()? => Ok(format!("{UNFILLED_DIALOG} .dialog-paper")),
        "unfilled" => Ok(format!("{UNFILLED_DIALOG} .slate-dialog-paper")),
        other => Err(py::key_error(other)),
    }
}

static UNABLE_TO_FETCH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"unableToFetchData:\s*"((?:[^"\\]|\\.)*)""#).expect("regex"));

/// The ballot list's data-fetch warning as the portal renders it in the voter's
/// language: the warning Alert holding the first sentence of
/// `electionSelectionScreen.errors.unableToFetchData`. `None` when that text
/// cannot be read, so the case keeps the bounded wait.
pub fn fetch_warning(language: &str) -> Option<String> {
    let path = fixtures::repository_root()
        .join("packages/voting-portal/src/translations")
        .join(format!("{language}.ts"));
    let text = std::fs::read_to_string(path).ok()?;
    let found = UNABLE_TO_FETCH.captures(&text)?;
    let first_sentence = found[1]
        .split('.')
        .next()
        .unwrap_or_default()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    Some(format!("{CHOOSER_WARNING}:has-text(\"{first_sentence}\")"))
}

/// The voter's browser state. The page keywords fill the fields the ported
/// keywords read, as the Python attributes of the same names.
pub struct PortalVoter {
    /// The voter's page, opened by "a fresh browser session is opened for the voter".
    pub page: Option<Page>,
    /// The private directory of the challenged ballot, made with the page and
    /// removed with it ([`Self::open_private`], [`Self::close_private`]).
    pub private: Option<PathBuf>,
    /// The portal language: `en` or `fr`.
    pub language: String,
    /// What Next led to in "the voter selects only ... and continues to review":
    /// `warning` or `none`.
    pub next_dialog: Option<String>,
    /// What the voter met after Cast ([`seen::cast_dialog`]).
    pub cast_seen: Option<String>,
    /// The dialog open at cast: `unfilled`, `confirm` or none.
    pub open_dialog: Option<String>,
    /// What accepting the dialog led to: "the cast confirmation" or "the receipt".
    pub after_accept: Option<String>,
    /// The ballot ID the review showed ([`seen::ballot_id`]).
    pub review_id: Option<String>,
    /// The review's ID when the voter challenged the ballot.
    pub challenged_id: Option<String>,
    /// The audit tool's `verify` answer for the challenged ballot.
    pub audit: Option<Json>,
    /// The downloaded challenged ballot.
    pub challenged: Option<Json>,
    /// The ballot ID the receipt showed.
    pub receipt_id: Option<String>,
}

impl Default for PortalVoter {
    fn default() -> Self {
        Self {
            page: None,
            private: None,
            language: "en".into(),
            next_dialog: None,
            cast_seen: None,
            open_dialog: None,
            after_accept: None,
            review_id: None,
            challenged_id: None,
            audit: None,
            challenged: None,
            receipt_id: None,
        }
    }
}

impl Library for PortalVoter {
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn close(&mut self) {
        self.close_private();
    }
}

fn none_subscript() -> Failure {
    Failure::fail("TypeError: 'NoneType' object is not subscriptable")
}

fn repr_option(value: Option<&String>) -> String {
    value.map_or_else(|| "None".into(), |text| repr_str(text))
}

fn str_option(value: Option<&String>) -> String {
    value.cloned().unwrap_or_else(|| "None".into())
}

fn option_json(value: Option<&String>) -> Json {
    value.map_or(Json::Null, |text| json!(text))
}

impl PortalVoter {
    /// Makes the private directory of the challenged ballot (`portal-voter-*`).
    ///
    /// # Errors
    /// When it cannot be made.
    pub fn open_private(&mut self) -> Result<&Path, Failure> {
        let directory = super::scratch::private_directory("portal-voter-")
            .map_err(|error| Failure::fail(format!("OSError: {error}")))?;
        Ok(self.private.insert(directory))
    }

    /// Removes the private directory.
    pub fn close_private(&mut self) {
        if let Some(directory) = self.private.take() {
            let _ = std::fs::remove_dir_all(directory);
        }
    }

    fn directory(&self) -> Result<&Path, Failure> {
        self.private.as_deref().ok_or_else(|| {
            Failure::fail("TypeError: expected str, bytes or os.PathLike object, not NoneType")
        })
    }

    /// The audit tool's answer for the challenged ballot.
    ///
    /// # Errors
    /// Before the ballot was opened.
    pub fn audit(&self) -> Result<&Json, Failure> {
        self.audit.as_ref().ok_or_else(none_subscript)
    }

    /// The downloaded challenged ballot.
    ///
    /// # Errors
    /// Before the ballot was downloaded.
    pub fn challenged(&self) -> Result<&Json, Failure> {
        self.challenged.as_ref().ok_or_else(none_subscript)
    }

    /// The published ballot style of the election the challenged ballot belongs to.
    fn challenged_style(&self, election: &BatteryElection) -> Result<Json, Failure> {
        let election_id = py::at(py::at(self.challenged()?, "config")?, "election_id")?.clone();
        let styles: Vec<Json> = election
            .published_styles()?
            .into_iter()
            .filter(|style| style.get("election_id") == Some(&election_id))
            .collect();
        if styles.len() != 1 {
            return Err(assertion(format!(
                "Expected one published ballot style for the election, found {}",
                styles.len()
            )));
        }
        Ok(styles.into_iter().next().expect("one style"))
    }

    /// The ballot box's signed receipt the audit screen adds to the download
    /// when receipts are signed by the ballot box, or `None`.
    fn received(&self) -> Option<&Json> {
        self.challenged
            .as_ref()
            .and_then(|ballot| ballot.get("received_ballot"))
            .filter(|received| !received.is_null())
    }

    /// Verifies the auditable ballot itself, without the receipt the download
    /// wraps around it. With signed receipts the expected ID is the hash the
    /// receipt names, since the review shows the ballot box's short ID.
    ///
    /// # Errors
    /// When the tool cannot run or the style cannot be read.
    pub fn verify(
        &self,
        ctx: &mut Ctx<'_>,
        election: &BatteryElection,
        ballot: &Json,
    ) -> Result<Json, Failure> {
        let received = self.received().filter(|received| !is_falsy(received));
        let auditable: Map<String, Json> = ballot
            .as_object()
            .ok_or_else(|| Failure::fail("AttributeError: object has no attribute 'items'"))?
            .iter()
            .filter(|(key, _)| key.as_str() != "received_ballot")
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let expected = match received {
            Some(received) => py::at(received, "ballot_hash")?.clone(),
            None => option_json(self.challenged_id.as_ref()),
        };
        let request = json!({
            "auditable_ballot": auditable,
            "ballot_style": self.challenged_style(election)?,
            "expected_ballot_id": expected,
        });
        audit_tool::run(ctx, "verify", &request, self.directory()?)
    }
}

fn on(
    ctx: &mut Ctx<'_>,
    f: impl FnOnce(&mut PortalVoter, &mut Ctx<'_>) -> Result<(), Failure>,
) -> KwResult {
    ctx.on::<PortalVoter>(|me, ctx| f(me, ctx).map(|()| Value::None))
}

/// Runs `f` with this library's state and the case's `BatteryElection`.
fn with_election(
    ctx: &mut Ctx<'_>,
    f: impl FnOnce(&mut PortalVoter, &mut BatteryElection, &mut Ctx<'_>) -> Result<(), Failure>,
) -> KwResult {
    on(ctx, |me, ctx| {
        ctx.with_library::<BatteryElection, _>("BatteryElection", |election, ctx| {
            f(me, election, ctx)
        })?
    })
}

fn kw_plain_password(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    // The login theme renders a plain password field unless the realm's
    // `credential-input-policy` is `structured` or `pattern` (sequent.voting-portal
    // login.ftl:10). The synthetic census passwords are not PINs.
    with_election(ctx, |_, election, _| plain_password(election))
}

/// Authors the login theme's default password field on the event realm.
///
/// # Errors
/// When the document has no event realm.
pub fn plain_password(election: &mut BatteryElection) -> Result<(), Failure> {
    let realm = py::at_mut(&mut election.document, "keycloak_event_realm")?;
    let attributes = py::object(realm, "realm")?
        .entry("attributes")
        .or_insert_with(|| json!({}));
    py::set(attributes, CREDENTIAL_POLICY, json!("standard"))?;
    election.overlay.push((
        "event realm".into(),
        format!("attributes.{CREDENTIAL_POLICY}"),
        Some(json!("standard")),
    ));
    Ok(())
}

fn kw_language(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let language = args.string("language")?;
    let code = match language.as_str() {
        "English" => "en",
        "French" => "fr",
        other => return Err(py::key_error(other)),
    };
    on(ctx, |me, _| {
        me.language = code.into();
        Ok(())
    })
}

fn kw_no_next_warning(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on(ctx, |me, _| {
        if me.next_dialog.as_deref() != Some("none") {
            return Err(assertion(format!(
                "A {} dialog appeared at Next",
                str_option(me.next_dialog.as_ref())
            )));
        }
        Ok(())
    })
}

fn kw_check_opens(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with_election(ctx, |me, election, ctx| check_opens(me, election, ctx))
}

/// "the downloaded ballot should open correctly against the published election key".
///
/// # Errors
/// When the ballot does not open.
pub fn check_opens(
    me: &mut PortalVoter,
    election: &BatteryElection,
    ctx: &mut Ctx<'_>,
) -> Result<(), Failure> {
    let challenged = me.challenged()?.clone();
    me.audit = Some(me.verify(ctx, election, &challenged)?);
    let style = me.challenged_style(election)?;
    let published_key = py::at(py::at(&style, "public_key")?, "public_key")?.clone();
    let embedded_key = py::at(
        py::at(py::at(&challenged, "config")?, "public_key")?,
        "public_key",
    )?
    .clone();
    let audit = me.audit()?;
    let mut verdict = Map::new();
    verdict.insert(
        "ciphertext re-encrypts from the revealed plaintext and randomness".into(),
        py::at(audit, "ciphertext_verified")?.clone(),
    );
    verdict.insert(
        "embedded ballot style equals the published one".into(),
        py::at(audit, "ballot_style_matches")?.clone(),
    );
    verdict.insert(
        "embedded public key equals the published key".into(),
        json!(py::eq(&embedded_key, &published_key)),
    );
    ctx.info(format!(
        "Audit verdict: {}",
        py::dumps(&Json::Object(verdict.clone()))
    ));
    let failed: Vec<String> = verdict
        .iter()
        .filter(|(_, ok)| **ok != Json::Bool(true))
        .map(|(name, _)| name.clone())
        .collect();
    if !failed.is_empty() {
        return Err(assertion(format!(
            "The challenged ballot does not open: {}; {}",
            py::repr_list(&failed),
            py::str(py::at(audit, "verification_error")?)
        )));
    }
    Ok(())
}

fn kw_check_plaintext(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let names = args.string("names")?;
    with_election(ctx, |me, election, ctx| {
        let audit = me.audit()?;
        let contests = py::at(audit, "contests")?;
        let meaning = seen::decoded_meaning(contests, &election.names)?;
        ctx.info(format!(
            "Decoded challenged ballot: {}",
            py::dumps(&meaning)
        ));
        let decode_error = py::at(audit, "decode_error")?;
        if !is_falsy(decode_error) {
            return Err(assertion(format!(
                "The ballot did not decode: {}",
                py::str(decode_error)
            )));
        }
        let mut chosen: Vec<String> = names
            .split(',')
            .map(|name| name.trim().to_string())
            .collect();
        chosen.sort();
        let ranks: Map<String, Json> = chosen.iter().map(|name| (name.clone(), json!(0))).collect();
        let expected = json!([{"selected": chosen, "ranks": ranks, "flags": [], "errors": []}]);
        if !py::eq(&meaning, &expected) {
            return Err(assertion(format!(
                "Decoded meaning {}, expected {}",
                repr(&meaning),
                repr(&expected)
            )));
        }
        let contest = py::single(py::list(contests)?.clone())?;
        if !py::eq(
            py::at(&contest, "contest_id")?,
            &option_json(election.contest.as_ref()),
        ) {
            return Err(assertion("The ballot opened for a different contest"));
        }
        // The portal's DOM carries no candidate id (Candidate.tsx uses React useId),
        // so identity is checked here: the stored ids of the named candidates.
        let wanted: Vec<String> = election
            .names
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
        if wanted.len() != chosen.len() || selected != wanted {
            return Err(assertion(format!(
                "The decoded selection is not the stored ids of {}",
                chosen.join(", ")
            )));
        }
        ctx.info(format!(
            "The decoded selection is the stored candidate id of {}.",
            chosen.join(", ")
        ));
        Ok(())
    })
}

fn kw_check_alert(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let flagged = args.string("flagged")?;
    on(ctx, |me, _| {
        let contest = py::single(py::list(py::at(me.audit()?, "contests")?)?.clone())?;
        let alerted = py::list(py::at(&contest, "invalid_alerts")?)?
            .iter()
            .any(|alert| alert == UNDER_VOTE);
        let actual = if alerted { "yes" } else { "no" };
        if actual != flagged {
            return Err(assertion(format!(
                "Under-vote alert in the ballot: {actual}, expected {flagged}"
            )));
        }
        Ok(())
    })
}

fn kw_check_ballot_id(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on(ctx, |me, ctx| {
        let audit = me.audit()?;
        if is_falsy(py::at(audit, "ballot_id_matches_file")?)
            || is_falsy(py::at(audit, "ballot_id_matches_expected")?)
        {
            return Err(assertion(format!(
                "Recomputed ID {}, file {}, review {}",
                py::str(py::at(audit, "ballot_id")?),
                py::str(py::at(audit, "ballot_id_in_file")?),
                str_option(me.challenged_id.as_ref())
            )));
        }
        let challenged = str_option(me.challenged_id.as_ref());
        let Some(received) = me.received() else {
            ctx.info(format!(
                "The recomputed ballot ID equals the review's {challenged}."
            ));
            return Ok(());
        };
        let named = received.get("ballot_id").cloned().unwrap_or(Json::Null);
        if !py::eq(&named, &option_json(me.challenged_id.as_ref())) {
            return Err(assertion(format!(
                "The ballot box's receipt names {}, the review showed {challenged}",
                py::str(&named)
            )));
        }
        ctx.info(format!(
            "The review's ballot-box ID {challenged} is the receipt's, for the recomputed hash."
        ));
        Ok(())
    })
}

fn kw_check_altered(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with_election(ctx, |me, election, ctx| {
        let request = json!({"auditable_ballot": me.challenged()?, "part": "randomness"});
        let tampered = audit_tool::run(ctx, "tamper", &request, me.directory()?)?;
        let altered = py::at(&tampered, "auditable_ballot")?.clone();
        let verdict = py::at(&me.verify(ctx, election, &altered)?, "ciphertext_verified")?.clone();
        ctx.info(format!(
            "Negative control, altered opening: verified = {}.",
            py::str(&verdict)
        ));
        if verdict != Json::Bool(false) {
            return Err(assertion("The negative control verified"));
        }
        Ok(())
    })
}

fn kw_nothing_stored(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    with_election(ctx, |_, election, ctx| {
        let rows = election.stored_ballots(ctx)?;
        if !rows.is_empty() {
            return Err(assertion(format!(
                "{} ballot(s) stored after the challenge",
                rows.len()
            )));
        }
        ctx.info("The event's cast_vote table holds no ballot.");
        Ok(())
    })
}

fn kw_check_cast_dialog(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let expected = args.string("expected")?;
    on(ctx, |me, _| {
        if me.cast_seen.as_deref() != Some(expected.as_str()) {
            return Err(assertion(format!(
                "At cast the voter met {}, expected {}",
                repr_option(me.cast_seen.as_ref()),
                repr_str(&expected)
            )));
        }
        Ok(())
    })
}

fn kw_no_second_dialog(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on(ctx, |me, _| {
        if me.after_accept.as_deref() != Some("the receipt") {
            return Err(assertion(format!(
                "After accepting, the voter met {}",
                str_option(me.after_accept.as_ref())
            )));
        }
        Ok(())
    })
}

fn get(row: &Json, key: &str) -> Json {
    row.get(key).cloned().unwrap_or(Json::Null)
}

fn kw_one_stored(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    // One valid ballot in the case's election. Its ID is compared with the receipt
    // only when the row carries the ballot box's own ID (`ballot_id_source` "box").
    with_election(ctx, |me, election, ctx| {
        let rows = election.stored_ballots(ctx)?;
        let stored: Vec<Vec<Json>> = rows
            .iter()
            .map(|row| {
                Ok(vec![
                    py::at(row, "status")?.clone(),
                    py::at(row, "election_id")?.clone(),
                ])
            })
            .collect::<Result<_, Failure>>()?;
        if stored != vec![vec![json!("valid"), json!(election.election()?)]] {
            return Err(assertion(format!(
                "Stored ballots {}, expected one valid ballot in the case's election",
                tuples_repr(&stored)
            )));
        }
        let row = &rows[0];
        let source = get(row, "ballot_id_source");
        if source != json!("box") {
            return Err(assertion(format!(
                "The stored ballot carries a {} ID, not the ballot box's; the receipt cannot be checked against it",
                repr(&source)
            )));
        }
        let ballot_id = py::at(row, "ballot_id")?;
        if !py::eq(ballot_id, &option_json(me.receipt_id.as_ref())) {
            return Err(assertion(format!(
                "Stored ballot {}, the receipt shows {}",
                py::str(ballot_id),
                str_option(me.receipt_id.as_ref())
            )));
        }
        if me.receipt_id == me.challenged_id {
            return Err(assertion(
                "The receipt shows the challenged ballot's ID, not a fresh one",
            ));
        }
        ctx.info(
            "One valid ballot is stored with the receipt's ID; the challenged ID is not stored.",
        );
        Ok(())
    })
}

fn kw_one_stored_hidden(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    // Under signed receipts the ballot box withholds the stored ballot's ID, so
    // this checks the voter, the election and the status.
    with_election(ctx, |_, election, ctx| {
        let rows = election.stored_ballots(ctx)?;
        let stored: Vec<Vec<Json>> = rows
            .iter()
            .map(|row| {
                Ok(vec![
                    py::at(row, "status")?.clone(),
                    py::at(row, "election_id")?.clone(),
                    get(row, "voter"),
                ])
            })
            .collect::<Result<_, Failure>>()?;
        let expected = vec![vec![json!("valid"), json!(election.election()?), json!(1)]];
        let same = stored.len() == expected.len()
            && stored
                .iter()
                .zip(&expected)
                .all(|(left, right)| left.iter().zip(right).all(|(l, r)| py::eq(l, r)));
        if !same {
            return Err(assertion(format!(
                "Stored ballots {}, expected {}",
                tuples_repr(&stored),
                tuples_repr(&expected)
            )));
        }
        ctx.info(format!(
            "One valid ballot of voter 1 is stored (ballot ID source: {}).",
            py::str(&get(&rows[0], "ballot_id_source"))
        ));
        Ok(())
    })
}

fn kw_receipt_short(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on(ctx, |me, _| {
        if seen::ballot_id_kind(me.receipt_id.as_deref().unwrap_or_default()) != "ballot box" {
            return Err(assertion(format!(
                "The receipt shows {}, not a ballot-box ID",
                str_option(me.receipt_id.as_ref())
            )));
        }
        if me.receipt_id == me.challenged_id {
            return Err(assertion(
                "The receipt shows the challenged ballot's ID, not a fresh one",
            ));
        }
        Ok(())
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
        KeywordDef::native("the event realm asks voters for a plain password", &[], kw_plain_password),
        KeywordDef::native("the voter reads the portal in ${language}", &[], kw_language),
        KeywordDef::native("no warning should appear before the review", &[], kw_no_next_warning),
        KeywordDef::native(
            "the downloaded ballot should open correctly against the published election key",
            &[],
            kw_check_opens,
        ),
        KeywordDef::native(
            "its plaintext should select only ${names}, ranked first, with no blank, invalid or declined flag",
            &[],
            kw_check_plaintext,
        ),
        KeywordDef::native(
            "the challenged ballot should carry the under-vote alert: ${flagged}",
            &[],
            kw_check_alert,
        ),
        KeywordDef::native(
            "its ballot ID should be the one the review screen displayed",
            &[],
            kw_check_ballot_id,
        ),
        KeywordDef::native("a copy with an altered opening should fail verification", &[], kw_check_altered),
        KeywordDef::native("no ballot should be stored for the voter", &[], kw_nothing_stored),
        KeywordDef::native("the dialog at cast should be ${expected}", &[], kw_check_cast_dialog),
        KeywordDef::native(
            "the ballot should be cast without a second confirmation",
            &[],
            kw_no_second_dialog,
        ),
        KeywordDef::native(
            "exactly one ballot should be stored: the fresh one on the receipt",
            &[],
            kw_one_stored,
        ),
        KeywordDef::native(
            "exactly one valid ballot should be stored in the election",
            &[],
            kw_one_stored_hidden,
        ),
        KeywordDef::native("the receipt should show the ballot box's short ID", &[], kw_receipt_short),
    ];
    keywords.extend(page_keywords());
    LibraryDef {
        name: "PortalVoter".into(),
        scope: Scope::Test,
        create: || Box::new(PortalVoter::default()),
        keywords,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_plain_password_is_authored_on_the_event_realm() {
        let mut election = BatteryElection {
            document: json!({"keycloak_event_realm": {"realm": "r"}}),
            ..BatteryElection::default()
        };
        plain_password(&mut election).expect("authored");
        assert_eq!(
            election.document["keycloak_event_realm"]["attributes"][CREDENTIAL_POLICY],
            json!("standard")
        );
        assert_eq!(
            election.overlay,
            vec![(
                "event realm".to_string(),
                "attributes.credential-input-policy".to_string(),
                Some(json!("standard"))
            )]
        );
    }

    #[test]
    fn the_receipt_only_counts_when_signed() {
        let mut voter = PortalVoter::default();
        assert!(voter.received().is_none());
        voter.challenged = Some(json!({"received_ballot": null}));
        assert!(voter.received().is_none());
        voter.challenged = Some(json!({"received_ballot": {"ballot_id": "7K2M-9PQ4"}}));
        assert!(voter.received().is_some());
        assert_eq!(
            voter.audit().expect_err("no audit").message,
            "TypeError: 'NoneType' object is not subscriptable"
        );
    }

    #[test]
    fn the_private_directory_is_made_and_removed() {
        let mut voter = PortalVoter::default();
        assert!(voter.directory().is_err());
        let directory = voter.open_private().expect("made").to_path_buf();
        assert!(directory.is_dir());
        voter.close_private();
        assert!(!directory.exists());
    }

    #[test]
    fn the_fetch_warning_names_the_first_sentence() {
        let warning = fetch_warning("en").expect("the OVCS translation");
        assert!(warning.starts_with(&format!("{CHOOSER_WARNING}:has-text(\"")));
        assert!(fetch_warning("xx").is_none());
    }
}
