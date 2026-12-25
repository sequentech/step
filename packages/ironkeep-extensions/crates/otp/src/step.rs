// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! `message-otp-authenticator`: sends a code to a contact of the user, and asks for it.
//!
//! A neutral page, which is what a step has unless its settings say otherwise, looks the same whether or not there is such
//! an account and whether or not it has a contact. The message is sent after the answer, so the time does not tell it
//! either. In an enrollment there is no user yet, and the contacts are what the form has noted.

use crate::{
    challenge::{Challenge, Guess, digits},
    credential,
    page::{BACK, CODE, Look, RESEND, code_page, over_page, with_code_id},
    send::{self, Channel, Message, Target},
    settings::{Courier, Disclosure, STEP, Settings},
};
use futures_util::future::BoxFuture;
use ironkeep::{
    ik_core::{
        Result,
        event::{Event, EventKind},
        lockout::Verdict,
    },
    ik_login::{Move, Page, Turn, extend::Step},
    ik_store::{UserFilter, UserRow},
    ik_web::Params,
};

/// Errors of events.
pub(crate) const INVALID: &str = "invalid otp Code";
pub(crate) const EXPIRED: &str = "Code expired";
pub(crate) const TOO_MANY: &str = "Too many code attempts";
const IN_USE: &str = "Contact used by another voter";
const NOT_SENT: &str = "Code not sent";

/// Notes that the form for enrollments writes and reads.
const EMAIL: &str = "email";
const EMAIL_VERIFIED: &str = "Email verified";

pub(crate) struct MessageOtp;

impl Step for MessageOtp {
    fn id(&self) -> &'static str {
        STEP
    }

    fn method(&self) -> Option<&'static str> {
        Some("email")
    }

    fn knows_who_is_ready(&self) -> bool {
        true
    }

    fn is_set_up<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async {
            let settings = Settings::of(turn);
            is_set_up(turn, &settings).await
        })
    }

    fn start<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async {
            let settings = Settings::of(turn);
            if settings.is_link {
                // Nobody may get in because a way to log in is missing here.
                tracing::error!(realm = turn.realm.name, "a step wants to send a link, which this step cannot do");
                return Ok(Move::Skip);
            }
            // An alternative is only one for those who can use it.
            if !turn.is_required() && !is_set_up(turn, &settings).await? || !has_turn(turn, &settings) {
                return Ok(Move::Skip);
            }
            let mut challenge = Challenge::find(turn, STEP).await?;
            if !challenge.is_over(&settings) && challenge.wants_message(turn, &settings) {
                send_code(turn, &settings, &mut challenge, false).await?;
            }
            Ok(show(turn, &settings, &challenge, None).into())
        })
    }

    fn answer<'a>(&'a self, turn: &'a mut Turn, form: &'a Params) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async {
            let settings = Settings::of(turn);
            if settings.is_link || !has_turn(turn, &settings) {
                return Ok(Move::Skip);
            }
            let mut challenge = Challenge::find(turn, STEP).await?;
            if challenge.is_over(&settings) {
                return Ok(show(turn, &settings, &challenge, None).into());
            }
            let is_pressed = |name: &str| form.get(name) == Some("true");
            if is_pressed(BACK) && can_go_back(turn, &settings) {
                return Ok(Move::Back);
            }
            if is_pressed(RESEND) {
                if challenge.wait(turn, &settings) == 0 {
                    send_code(turn, &settings, &mut challenge, true).await?;
                }
                return Ok(show(turn, &settings, &challenge, None).into());
            }
            let typed = form.get(CODE).unwrap_or_default();
            match judge(turn, &settings, &mut challenge, typed).await? {
                Ok(is_test) => {
                    accept(turn, &settings, is_test).await?;
                    Ok(Move::Pass)
                }
                Err(wrong) => Ok(show(turn, &settings, &challenge, Some(wrong)).into()),
            }
        })
    }
}

/// The user, if a code can be sent to them. An account that is switched off gets none, as if it was not there.
fn receiver(turn: &Turn) -> Option<&UserRow> {
    turn.user().filter(|user| user.enabled)
}

/// Whether there is something to ask for. If there is no such account, only a neutral step that everybody has to pass
/// asks all the same.
fn has_turn(turn: &Turn, settings: &Settings) -> bool {
    let is_neutral = settings.disclosure == Disclosure::Neutral;
    settings.is_deferred || receiver(turn).is_some() || is_neutral && turn.is_required()
}

/// Whether the user can get a code: there is a contact, and the user has got one before, or that does not matter here.
async fn is_set_up(turn: &mut Turn, settings: &Settings) -> Result<bool> {
    if targets(turn, settings).is_empty() {
        return Ok(false);
    }
    Ok(settings.is_deferred || settings.auto_create || credential::has_one(turn).await?)
}

fn targets(turn: &Turn, settings: &Settings) -> Vec<Target> {
    if settings.is_deferred {
        let (phone, email) = (turn.note::<String>(&settings.phone), turn.note::<String>(EMAIL));
        return send::contacts(settings.courier, phone.as_deref(), email.as_deref());
    }
    receiver(turn).map(|user| send::targets(turn, settings, user)).unwrap_or_default()
}

/// Going back is only for whoever has just typed something wrong, and a neutral page does not say what that could be.
fn can_go_back(turn: &Turn, settings: &Settings) -> bool {
    settings.disclosure == Disclosure::Named && turn.has_step_before()
}

/// Sends a new code, if there is a contact. If nobody could, the page says so, unless it is a neutral one.
async fn send_code(turn: &Turn, settings: &Settings, challenge: &mut Challenge, is_again: bool) -> Result<()> {
    let (targets, code) = (targets(turn, settings), digits(settings.length));
    let is_neutral = settings.disclosure == Disclosure::Neutral;
    let known = (!targets.is_empty()).then_some(code.as_str());
    // The code belongs to these contacts, whatever a later form says.
    let contact = settings.is_deferred.then(|| fingerprint(&targets));
    if !challenge.renew(turn, settings, contact, known).await? {
        return Ok(());
    }
    let messages = send::messages(turn, settings, targets, &code);
    let event = turn.event(EventKind::Login).detail("is_resend", is_again.to_string());
    if is_neutral {
        let (web, realm) = (turn.web.clone(), turn.realm.clone());
        turn.web.go_on(async move {
            deliver(&web, &realm, &messages, event).await;
        });
        return Ok(());
    }
    if !deliver(&turn.web, &turn.realm, &messages, event).await {
        challenge.close(turn, true).await?;
    }
    Ok(())
}

/// False if nobody could send any of the messages. Then the event says it.
pub(crate) async fn deliver(
    web: &ironkeep::ik_web::Web,
    realm: &std::sync::Arc<ironkeep::ik_core::Realm>,
    messages: &[Message],
    event: Event,
) -> bool {
    let Err(why) = send::send(web, realm, messages).await else { return true };
    tracing::warn!(realm = realm.name, why = why.0, "a code was not sent");
    web.record(realm, event.error(NOT_SENT).detail("reason", "Code send failed")).await;
    false
}

/// The contacts that a code went to, as one text.
fn fingerprint(targets: &[Target]) -> String {
    targets.iter().map(|target| target.to.as_str()).collect::<Vec<_>>().join("\n")
}

/// Whether what somebody typed is the code, and if so, whether it is only the one of the test mode. Otherwise the text for
/// the page.
async fn judge(
    turn: &Turn,
    settings: &Settings,
    challenge: &mut Challenge,
    typed: &str,
) -> Result<std::result::Result<bool, String>> {
    if !challenge.count(turn, settings).await? {
        turn.wrong(TOO_MANY).await;
        return Ok(Err(String::new()));
    }
    let mut guess = challenge.check(turn, typed, settings.test_code.as_deref());
    // The enrollment may have gone back to its form, and other contacts may be there now.
    let went_to = challenge.sent.as_ref().and_then(|sent| sent.contact.clone());
    if settings.is_deferred && went_to != Some(fingerprint(&targets(turn, settings))) {
        guess = Guess::Missing;
    }
    let is_code = matches!(guess, Guess::Right { .. } | Guess::Expired);
    let mut error = INVALID;
    if let Some(user) = turn.user() {
        let check = async { Ok(is_code) };
        let verdict = turn.web.attempt(&turn.realm, user, turn.factor(), turn.call.ip, check).await?;
        if verdict != Verdict::Right {
            guess = if is_code { Guess::Wrong } else { guess };
            error = verdict.event_error(INVALID).unwrap_or(INVALID);
        }
    }
    let is_neutral = settings.disclosure == Disclosure::Neutral;
    let key = match guess {
        // It works once, whoever comes at the same time.
        Guess::Right { .. } | Guess::Expired if !challenge.close(turn, false).await? => "messageOtp.auth.codeInvalid",
        Guess::Right { is_test } => {
            if is_test || !settings.is_deferred || !is_in_use(turn, settings).await? {
                return Ok(Ok(is_test));
            }
            error = IN_USE;
            "resetAppOtp.auth.error.maxReceiverReuse"
        }
        Guess::Expired => {
            error = EXPIRED;
            "messageOtp.auth.codeExpired"
        }
        Guess::Missing if !is_neutral && challenge.sent.as_ref().is_none_or(|sent| !sent.has_failed) => {
            "messageOtp.auth.noCode"
        }
        Guess::Missing | Guess::Wrong => "messageOtp.auth.codeInvalid",
    };
    if challenge.is_over(settings) {
        error = TOO_MANY;
    }
    turn.wrong(error).await;
    Ok(Err(with_code_id(turn, key)))
}

/// Whether so many accounts have the contact that this login would enroll with as there may be. Asked only when the code
/// was right: nobody else learns that a contact is known here.
async fn is_in_use(turn: &Turn, settings: &Settings) -> Result<bool> {
    let Some(most) = settings.reuse else { return Ok(false) };
    for target in targets(turn, settings) {
        if count_users(turn, settings, &target, None).await? >= most {
            return Ok(true);
        }
    }
    Ok(false)
}

/// How many other accounts have this contact.
pub(crate) async fn count_users(
    turn: &Turn,
    settings: &Settings,
    target: &Target,
    besides: Option<&UserRow>,
) -> Result<i64> {
    let conn = turn.web.store.get().await?;
    if target.channel == Channel::Email {
        let users = conn.users_by_emails(&turn.realm.id, &[&target.to.to_lowercase()]).await?;
        let others = users.iter().filter(|user| besides.is_none_or(|own| own.id != user.id)).count();
        return Ok(i64::try_from(others).unwrap_or(i64::MAX));
    }
    let attributes = vec![(settings.phone.clone(), target.to.clone())];
    let count = conn.count_users(&turn.realm.id, &UserFilter { attributes, ..UserFilter::default() }).await?;
    let has_it = |user: &UserRow| user.attributes.0.get(&settings.phone).is_some_and(|own| own.contains(&target.to));
    Ok(count.saturating_sub(i64::from(besides.is_some_and(has_it))))
}

/// The code was right.
async fn accept(turn: &mut Turn, settings: &Settings, is_test: bool) -> Result<()> {
    if settings.is_deferred {
        let targets = targets(turn, settings);
        // A code that went to a telephone too does not prove who reads the mails.
        if !targets.is_empty() && targets.iter().all(|target| target.channel == Channel::Email) {
            turn.set_note(EMAIL_VERIFIED, "true");
        }
    } else {
        credential::ensure(turn).await?;
    }
    if is_test {
        tracing::warn!(realm = turn.realm.name, login = turn.id(), "somebody got in with the code of the test mode");
    }
    if turn.user().is_some() {
        turn.proven_by("otp");
        turn.used(credential::TYPE);
        turn.detail("credential_type", credential::TYPE);
    }
    Ok(())
}

fn show(turn: &Turn, settings: &Settings, challenge: &Challenge, wrong: Option<String>) -> Page {
    let texts = &turn.texts;
    let title = texts.get("messageOtp.auth.title", &[]).into_owned();
    if challenge.is_over(settings) {
        return over_page(turn, title);
    }
    let has_failed = challenge.sent.as_ref().is_some_and(|sent| sent.has_failed);
    let text = match settings.disclosure {
        Disclosure::Neutral => texts.get("messageOtp.auth.neutralSent", &[]).into_owned(),
        Disclosure::Named if settings.courier == Courier::None => {
            texts.get("messageOtp.auth.noChannel", &[]).into_owned()
        }
        Disclosure::Named if has_failed => texts.get("messageOtp.delivery.failedCode", &[]).into_owned(),
        Disclosure::Named => {
            let contacts: Vec<_> = targets(turn, settings).iter().map(send::mask).collect();
            texts.get("messageOtp.auth.address", &[&contacts.join(", ")]).into_owned()
        }
    };
    let back = can_go_back(turn, settings).then(|| (BACK, texts.get("doBack", &[]).into_owned()));
    code_page(turn, settings, challenge, Look { title, text, back, wrong })
}
