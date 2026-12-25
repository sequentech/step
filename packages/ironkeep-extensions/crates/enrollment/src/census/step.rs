// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! `lookup-and-update-user`: hands the application in, and does what the platform decides.

use super::{
    app,
    application::{NewCredential, Rules, applicant, attributes_for_events, consent, identity_method, names},
    note, notice,
    platform::{Application, Decision, LateRejection, Recorded, Status, Trouble, platform},
    reference::support_reference,
    result::{EMAIL_IN_USE, Outcome, courier, failure},
    typed,
    voter::{Changes, already_set, email_is_taken},
};
use crate::form::entered;
use futures_util::future::BoxFuture;
use ik_core::{
    Error, Result,
    event::{Event, EventKind},
    profile::By,
    user::{NewCredentials, UPDATE_PASSWORD, set_action},
};
use ik_crypto::{PasswordHash, Secret};
use ik_login::{Move, Turn, extend::Step};
use ik_store::UserRow;
use ik_web::Params;
use ironkeep::{ik_core, ik_crypto, ik_login, ik_store, ik_web};
use sequent_messaging::{
    VoterChannel,
    contacts::{is_contact, persist},
};
use serde_json::{Map, Value};

/// The step `lookup-and-update-user`.
#[derive(Debug)]
pub struct Lookup;

/// What events call the application that was refused.
const NO_MATCH: &str = "The data provided for enrollment does not match any existing user in the registry";
const NOT_UNSET: &str = "User Attributes Not Unset";
const NO_APPROVAL: &str = "Error generating approval.";

impl Step for Lookup {
    fn id(&self) -> &'static str {
        "lookup-and-update-user"
    }

    fn start<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<Move>> {
        Box::pin(run(turn))
    }

    /// Only the page for the app has something to answer: whoever loads another one again sees it again.
    fn answer<'a>(&'a self, turn: &'a mut Turn, form: &'a Params) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async {
            if app::is_pending(turn)
                && let Some(page) = app::confirm(turn, form)?
            {
                return Ok(page.into());
            }
            run(turn).await
        })
    }
}

async fn run(turn: &mut Turn) -> Result<Move> {
    if app::is_pending(turn) {
        return Ok(app::page(turn)?.into());
    }
    if courier(turn).is_none() {
        return Err(Error::internal(
            "the setting messageCourierAttribute of lookup-and-update-user has an unknown value",
        ));
    }
    if let Some(late) = turn.note::<LateRejection>(note::LATE_REJECTION) {
        return reject_email_in_use(turn, late).await;
    }
    if let Some(outcome) = Outcome::remembered(turn) {
        return Ok(show(turn, &outcome));
    }
    let password = entered::password(turn)?.unwrap_or_else(|| Secret::new(""));
    let applicant = applicant(turn);
    let decision = match hand_in(turn, &password, &applicant).await {
        Ok(decision) => decision,
        Err(NoDecision::Trouble(trouble)) => return Ok(no_decision(turn, &trouble).await),
        Err(NoDecision::Error(error)) => return Err(error),
    };
    note_decision(turn, &decision);

    let voter = match &decision.user_id {
        Some(id) if decision.status == Status::Accepted => turn.web.store.get().await?.user(&turn.realm.id, id).await?,
        _ => None,
    };
    let mut outcome = Outcome::new(turn, &decision);
    if let Some(voter) = voter {
        return accept(turn, voter, &decision, password, outcome).await;
    }
    if outcome.status == Status::Accepted {
        tracing::error!(realm = turn.realm.name, "an accepted application names nobody who is there");
        outcome.status = Status::Rejected;
    }
    outcome.remember(turn);
    let event = event(turn, None);
    let event = if outcome.status == Status::Rejected { event.error(NO_MATCH) } else { event };
    turn.web.record(&turn.realm, event).await;
    Ok(tell(turn, &outcome).await)
}

enum NoDecision {
    Trouble(Trouble),
    Error(Error),
}

impl From<Error> for NoDecision {
    fn from(error: Error) -> Self {
        Self::Error(error)
    }
}

async fn hand_in(turn: &Turn, password: &Secret, applicant: &Map<String, Value>) -> Result<Decision, NoDecision> {
    let now = turn.web.clock.millis();
    // The platform keeps the hash, and gives it to the voter if people approve the application later.
    let (text, params) = (password.clone(), *turn.realm.settings.password_policy.params());
    let hash = turn.web.cpu.run(&turn.realm.id, move || PasswordHash::hash(text.expose(), &params)).await?;
    let factor = app::credential(turn, now)?.unwrap_or_else(|| NewCredential::message_codes(now));
    let credentials = [NewCredential::password(&hash, now), factor];
    let annotations = Rules::of(turn).annotations(&session(turn), identity_method(turn), &credentials)?;
    let application = Application { applicant, annotations: &annotations };
    platform().verify(&turn.web, &turn.realm, application).await.map_err(NoDecision::Trouble)
}

/// The id under which events and the platform know this enrollment.
pub(crate) fn session(turn: &Turn) -> String {
    turn.event(EventKind::Register).details.get("code_id").cloned().unwrap_or_default()
}

/// An event about this enrollment, with what the voter has typed, but without contacts.
fn event(turn: &Turn, voter: Option<&UserRow>) -> Event {
    let mut event = turn.event(EventKind::Register);
    for attribute in &turn.realm.profile.attributes {
        if let Some(value) = typed(turn, &attribute.name).filter(|value| !is_contact(&attribute.name, value)) {
            event.set(&attribute.name, value);
        }
    }
    event.set("authenticator_class_name", "LookupAndUpdateUser");
    event.set("session_id", session(turn));
    match voter {
        Some(voter) => {
            event.set("user_profile_attributes", attributes_for_events(voter));
            event.set("username", &voter.username);
            event.set("register_method", "form");
            event.user(&voter.id)
        }
        None => match typed(turn, note::USER_ID) {
            Some(id) => event.user(id),
            None => event,
        },
    }
}

async fn no_decision(turn: &mut Turn, trouble: &Trouble) -> Move {
    tracing::error!(realm = turn.realm.name, %trouble, "an application gets no decision");
    let mut event = event(turn, None);
    if let Trouble::Refused(status, text) = trouble {
        event.set("status_code", status.to_string());
        event.set("message", text.as_deref().unwrap_or_default());
    }
    turn.web.record(&turn.realm, event.error(NO_APPROVAL)).await;
    failure(turn, "approvalGenerationError", &session(turn)).into()
}

fn note_decision(turn: &mut Turn, decision: &Decision) {
    match decision.application_id.as_deref().and_then(support_reference) {
        Some(reference) => turn.set_note(note::SUPPORT_REFERENCE, reference),
        None => turn.remove_note(note::SUPPORT_REFERENCE),
    }
    turn.set_note(note::FIELDS_MATCH, &decision.fields_match);
    let kind = decision.kind.as_deref().unwrap_or("null");
    turn.detail("verification_status", format!("{kind} {}", decision.status.as_str()));
    let json = |value: &Option<_>| value.as_ref().and_then(|value| serde_json::to_string(value).ok());
    let details = [
        ("mismatches", decision.mismatches.as_ref().map(Value::to_string)),
        ("fieldsMatched", json(&decision.fields_match)),
        ("attributesUnset", json(&decision.attributes_unset)),
    ];
    for (name, value) in details {
        if let Some(value) = value {
            turn.detail(name, value);
        }
    }
}

fn show(turn: &mut Turn, outcome: &Outcome) -> Move {
    outcome.page(turn).into()
}

/// The page for somebody who is not enrolled, or not yet. The same goes to where the voter reads messages.
async fn tell(turn: &mut Turn, outcome: &Outcome) -> Move {
    let page = outcome.page(turn);
    let is_sent = notice::undecided(turn, outcome).await;
    if is_sent { page.into() } else { failure(turn, "messageNotSent", &session(turn)).into() }
}

async fn accept(
    turn: &mut Turn,
    voter: UserRow,
    decision: &Decision,
    password: Secret,
    outcome: Outcome,
) -> Result<Move> {
    let rules = Rules::of(turn);
    let unset = names(Some(&rules.unset));
    if let Some(name) = already_set(&voter, &unset) {
        outcome.remember(turn);
        return Ok(has_values(turn, &voter, not_unset(name)).await);
    }
    let changes = Changes::of(turn, &names(Some(&rules.update)), decision.fields_match.as_ref());
    let late = LateRejection { application: decision.application_id.clone(), user: voter.id.clone() };
    let conn = turn.web.store.get().await?;
    let is_taken = email_is_taken(&conn, &turn.realm, &voter.id, changes.email()).await?;
    drop(conn);
    if is_taken {
        return reject_email_in_use(turn, late).await;
    }
    let voter = match change(turn, &voter, &changes, &unset, password).await {
        // Somebody was faster than the looks above.
        Err(Error::Taken("email")) => return reject_email_in_use(turn, late).await,
        Err(Error::Conflict(found)) if found.starts_with(NOT_UNSET) => return Ok(has_values(turn, &voter, found).await),
        changed => changed?,
    };
    outcome.remember(turn);
    let is_logged_in = has_setting(turn, "auto-login");
    if is_logged_in {
        turn.detail("auto_login", "true");
    }
    let event = event(turn, Some(&voter));
    turn.web.record(&turn.realm, event).await;
    if is_logged_in {
        turn.set_proven_user(voter);
        return Ok(Move::Pass);
    }
    // Nobody is logged in: the voter comes back with the password.
    let is_sent = notice::accepted(turn, &voter, decision.fields_match.as_ref()).await;
    Ok(if is_sent { show(turn, &outcome) } else { failure(turn, "messageNotSent", &session(turn)).into() })
}

/// The name is enough: the value may be a contact.
fn not_unset(name: &str) -> String {
    format!("{NOT_UNSET}: {name}")
}

/// The page for somebody whose voter has values that nobody who enrolls may have.
async fn has_values(turn: &mut Turn, voter: &UserRow, found: String) -> Move {
    let event = event(turn, Some(voter)).error(found);
    turn.web.record(&turn.realm, event).await;
    failure(turn, "userShouldHaveUnsetAttributes", &session(turn)).into()
}

/// Gives the voter what the application says, all at once. Nobody has compared the census with the profile of the realm, so
/// what is wrong there already does not matter. None of the attributes in `unset` may have a value by now.
async fn change(
    turn: &Turn,
    voter: &UserRow,
    changes: &Changes,
    unset: &[String],
    password: Secret,
) -> Result<UserRow> {
    let now = turn.web.clock.now();
    let millis = turn.web.clock.millis();
    let factor = app::credential(turn, millis)?;
    let factor = factor.or_else(|| has_setting(turn, "auto-2fa").then(|| NewCredential::message_codes(millis)));
    let stored = factor.map(|factor| factor.to_row(&voter.id)).transpose()?;
    let new = |password: Option<Secret>| NewCredentials {
        password,
        stored: stored.iter().cloned().collect(),
        ..NewCredentials::default()
    };
    let apply = |user: &mut UserRow| {
        changes.apply(user, now);
        persist(user, turn, consent(turn));
    };
    let update = |old: &UserRow, user: &mut UserRow| {
        if let Some(name) = already_set(old, unset) {
            return Err(Error::Conflict(not_unset(name)));
        }
        apply(user);
        Ok(())
    };
    let update_and_ask = |old: &UserRow, user: &mut UserRow| {
        update(old, user)?;
        set_action(user, UPDATE_PASSWORD, true);
        Ok(())
    };
    let (web, realm, id) = (&turn.web, &turn.realm, &voter.id);
    let changed = async {
        if !password.is_empty() {
            match web.update_user_by(realm, By::Mapper, id, new(Some(password)), update).await {
                Err(Error::Password(_)) => {}
                changed => return changed,
            }
        }
        // The enrollment counts all the same, and the voter chooses a password at the next login.
        web.update_user_by(realm, By::Mapper, id, new(None), update_and_ask).await
    };
    let (old, voter) = changed.await?;
    // The profile leaves out what breaks its rules. Nobody is told that they can vote if no message would reach them.
    let contacts = |user: &UserRow| {
        let channel = VoterChannel::of(user).map(|to| (to.channel, to.destination, to.page));
        (user.email.clone(), channel)
    };
    let mut wanted = old;
    apply(&mut wanted);
    if contacts(&voter) != contacts(&wanted) {
        return Err(Error::internal("the profile of the realm refuses the contact of a voter"));
    }
    Ok(voter)
}

fn has_setting(turn: &Turn, name: &str) -> bool {
    turn.setting(name).is_some_and(|value| value.eq_ignore_ascii_case("true"))
}

/// Takes an acceptance back, because another voter has the address. The platform writes that down first: as long as it has
/// not, the page can be loaded again to ask once more, and never says that the enrollment is done.
async fn reject_email_in_use(turn: &mut Turn, late: LateRejection) -> Result<Move> {
    turn.set_note(note::LATE_REJECTION, &late);
    let session = session(turn);
    let recorded = platform().reject_email_in_use(&turn.web, &turn.realm, &session, &late).await;
    let event = event(turn, None).user(&late.user);
    if recorded != Recorded::Yes {
        let event = event.detail("email_in_use_rejection", recorded.as_str()).error(EMAIL_IN_USE);
        turn.web.record(&turn.realm, event).await;
        let text = match recorded {
            Recorded::Refused => "emailInUseRejectionNotRecorded",
            _ => "approvalGenerationError",
        };
        return Ok(failure(turn, text, &session).into());
    }
    turn.remove_note(note::LATE_REJECTION);
    let outcome = Outcome::late_rejection();
    outcome.remember(turn);
    turn.web.record(&turn.realm, event.error(EMAIL_IN_USE)).await;
    Ok(tell(turn, &outcome).await)
}
