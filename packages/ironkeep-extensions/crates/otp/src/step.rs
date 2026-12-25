// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! `message-otp-authenticator`: sends a code to a contact of the user, and asks for it. It can send a link instead, and
//! then it waits until somebody opens that.
//!
//! A neutral page, which is what a step has unless its settings say otherwise, looks the same whether or not there is such
//! an account and whether or not it has a contact. The message is sent after the answer, so the time does not tell it
//! either. In an enrollment there is no user yet, and the contacts are what the form has noted.

use crate::{
    challenge::{Challenge, Guess, digits},
    credential, feedback,
    messenger::{self, Account},
    page::{BACK, CHECK, CODE, Look, RESEND, code_page, instruction, link_page, over_page, with_code_id},
    send::{self, Channel, Message, Proof, Target},
    settings::{Courier, Disclosure, STEP, Settings},
};
use futures_util::future::BoxFuture;
use ironkeep::{
    ik_core::{
        Result,
        event::{Event, EventKind},
        lockout::Verdict,
    },
    ik_crypto::{Secret, random},
    ik_login::{Move, Page, Turn, extend::Step},
    ik_store::UserRow,
    ik_web::Params,
};
use sequent_common::names::note;
use sequent_links::one_time::{self, Standing};
use sequent_messaging::{contacts::holders, destination::normalize_number};

/// Errors of events.
pub(crate) const INVALID: &str = "invalid otp Code";
pub(crate) const EXPIRED: &str = "Code expired";
pub(crate) const TOO_MANY: &str = "Too many code attempts";
const IN_USE: &str = "Contact used by another voter";
const NOT_SENT: &str = "Code not sent";
const NOT_CONFIRMED: &str = "Messenger link not confirmed";

/// A note that the form for enrollments reads.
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
            // An alternative is only one for those who can use it.
            if !turn.is_required() && !asks(turn, &settings).await? || !has_turn(turn, &settings) {
                return Ok(Move::Skip);
            }
            let mut challenge = Challenge::find(turn, &name(turn)).await?;
            if settings.is_link && is_opened(turn, &settings, &mut challenge).await? {
                accept(turn, &settings, &Proven::default()).await?;
                return Ok(Move::Pass);
            }
            let contact = contact(turn, &settings);
            if !challenge.is_over(&settings) && challenge.wants_message(turn, &settings, contact.as_deref()) {
                send_code(turn, &settings, &mut challenge, false).await?;
            }
            Ok(show(turn, &settings, &challenge, None).await?.into())
        })
    }

    fn answer<'a>(&'a self, turn: &'a mut Turn, form: &'a Params) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async {
            let settings = Settings::of(turn);
            if !has_turn(turn, &settings) {
                return Ok(Move::Skip);
            }
            let mut challenge = Challenge::find(turn, &name(turn)).await?;
            if challenge.is_over(&settings) {
                return Ok(show(turn, &settings, &challenge, None).await?.into());
            }
            let is_pressed = |name: &str| form.get(name) == Some("true");
            if is_pressed(BACK) && can_go_back(turn, &settings) {
                one_time::forget(turn);
                return Ok(Move::Back);
            }
            if is_pressed(RESEND) {
                if challenge.wait(turn, &settings) == 0 {
                    send_code(turn, &settings, &mut challenge, true).await?;
                }
                return Ok(show(turn, &settings, &challenge, None).await?.into());
            }
            if is_pressed(CHECK) {
                if let Some(chat) = challenge.sent.as_ref().and_then(|sent| sent.chat.clone()) {
                    let state = messenger::state(turn, &chat).await;
                    challenge.note_chat(turn, messenger::Chat { state, ..chat }).await?;
                }
                return Ok(show(turn, &settings, &challenge, None).await?.into());
            }
            if settings.is_link {
                if is_opened(turn, &settings, &mut challenge).await? {
                    accept(turn, &settings, &Proven::default()).await?;
                    return Ok(Move::Pass);
                }
                // No code was sent, so none can be right.
                let wrong = turn.texts.get("messageOtp.auth.codeWithOtl", &[]).into_owned();
                return Ok(show(turn, &settings, &challenge, Some(wrong)).await?.into());
            }
            let typed = form.get(CODE).unwrap_or_default();
            match judge(turn, &settings, &mut challenge, typed).await? {
                Ok(proven) => {
                    accept(turn, &settings, &proven).await?;
                    Ok(Move::Pass)
                }
                Err(wrong) => Ok(show(turn, &settings, &challenge, Some(wrong)).await?.into()),
            }
        })
    }
}

/// Tells the steps of a login that ask for codes from each other, even if they are set to the same. Each has messages and
/// wrong codes of its own: the second one sends at once, and whoever goes back to the first finds there what was sent and
/// tried before.
fn name(turn: &Turn) -> String {
    turn.step_id().map_or_else(|| STEP.to_owned(), |id| format!("{STEP} {id}"))
}

/// The user, if a code can be sent to them. An account that is switched off gets none, as if it was not there.
fn receiver(turn: &Turn) -> Option<&UserRow> {
    turn.user().filter(|user| user.enabled)
}

/// Whether somebody gave a name that no account has, or none that is switched on.
fn is_missing(turn: &Turn) -> bool {
    turn.is_for_nobody() || turn.user().is_some_and(|user| !user.enabled)
}

/// Whether there is something to ask for. If there is no such account, a neutral step asks all the same.
fn has_turn(turn: &Turn, settings: &Settings) -> bool {
    let is_neutral = settings.disclosure == Disclosure::Neutral;
    settings.is_deferred || receiver(turn).is_some() || is_neutral && (turn.is_required() || is_missing(turn))
}

/// Whether the user can get a code: there is a contact, and the user has got one before, or that does not matter here. A
/// neutral step takes whoever is not there for somebody who can: otherwise the way of the flow would tell it.
async fn is_set_up(turn: &mut Turn, settings: &Settings) -> Result<bool> {
    if !settings.is_deferred && is_missing(turn) {
        return Ok(settings.disclosure == Disclosure::Neutral);
    }
    if targets(turn, settings).is_empty() {
        return Ok(false);
    }
    Ok(settings.is_deferred || settings.auto_create || credential::has_one(turn).await?)
}

/// Whether an optional step can send a code: to whoever is set up, and to whoever has proven who they are and has a contact.
/// They are set up as soon as the code was right. If they have something that another alternative asks for, the flow begins
/// with that one.
async fn can_use(turn: &mut Turn, settings: &Settings) -> Result<bool> {
    Ok(is_set_up(turn, settings).await? || turn.is_proven() && !targets(turn, settings).is_empty())
}

/// Whether an optional step asks. As long as nothing is proven, a neutral one asks everybody: going on to the next step
/// would tell whose name it is.
async fn asks(turn: &mut Turn, settings: &Settings) -> Result<bool> {
    let hides = settings.disclosure == Disclosure::Neutral && !settings.is_deferred && !turn.is_proven();
    Ok(hides || can_use(turn, settings).await?)
}

fn targets(turn: &Turn, settings: &Settings) -> Vec<Target> {
    if settings.is_deferred {
        return send::targets_of_form(turn, settings);
    }
    receiver(turn).map(|user| send::targets(turn, settings, user)).unwrap_or_default()
}

/// Going back is only for whoever has just typed something wrong, and a neutral page does not say what that could be.
fn can_go_back(turn: &Turn, settings: &Settings) -> bool {
    settings.disclosure == Disclosure::Named && turn.has_step_before()
}

/// Whether the link of the last message was opened. The database knows which message that is and whom it went to: whoever
/// has gone back and typed another name or address since needs another link.
async fn is_opened(turn: &mut Turn, settings: &Settings, challenge: &mut Challenge) -> Result<bool> {
    if one_time::standing(turn) != Standing::Opened || challenge.is_over(settings) {
        return Ok(false);
    }
    let message = turn.note::<String>(note::CODE_ID).unwrap_or_default();
    // Links say themselves how long they count, and this one was opened in time.
    let is_current = matches!(challenge.check(turn, &message, None), Guess::Right { .. } | Guess::Expired);
    if !is_current || !is_for_the_same(turn, settings, challenge) || !challenge.close(turn, false).await? {
        one_time::forget(turn);
        return Ok(false);
    }
    if let Some(user) = turn.user() {
        let check = async { Ok(true) };
        let verdict = turn.web.attempt(&turn.realm, user, turn.factor(), turn.call.ip, check).await?;
        if verdict != Verdict::Right {
            turn.wrong(verdict.event_error(INVALID).unwrap_or(INVALID)).await;
            return Ok(false);
        }
    }
    if settings.is_deferred && is_in_use(turn, settings, None).await? {
        turn.wrong(IN_USE).await;
        return Ok(false);
    }
    Ok(true)
}

/// What a code proves here: the contacts of the enrollment. The contacts of an account are known without it.
fn contact(turn: &Turn, settings: &Settings) -> Option<String> {
    settings.is_deferred.then(|| fingerprint(&targets(turn, settings)))
}

/// Whether the last message was for who is here now: somebody may have gone back and typed another name or contact.
fn is_for_the_same(turn: &Turn, settings: &Settings, challenge: &Challenge) -> bool {
    challenge.is_for(turn, contact(turn, settings).as_deref())
}

/// Sends a new code or link, if there is a contact. If nobody could, the page says so, unless it is a neutral one. An
/// optional step sends nothing to whom it only asks to hide that there is nothing to ask for.
async fn send_code(turn: &mut Turn, settings: &Settings, challenge: &mut Challenge, is_again: bool) -> Result<()> {
    let may_send = turn.is_required() || can_use(turn, settings).await?;
    let targets = if may_send { targets(turn, settings) } else { Vec::new() };
    // Of a link this is the name of its message, which nobody is asked for.
    let code = if settings.is_link { random::token(24) } else { digits(settings.length) };
    let is_neutral = settings.disclosure == Disclosure::Neutral;
    let known = (!targets.is_empty()).then_some(code.as_str());
    // The code belongs to these contacts, whatever a later form says.
    let contact = contact(turn, settings);
    if !challenge.renew(turn, settings, contact, known).await? {
        return Ok(());
    }
    let messages = if settings.is_link {
        let claims = one_time::expect(turn, &code);
        let seconds = i64::try_from(settings.ttl.as_secs()).unwrap_or(i64::MAX);
        let link = turn.make_link(one_time::KIND, claims, seconds).await?;
        send::messages(turn, settings, targets, &Proof { id: code, secret: Secret::new(link), is_link: true })
    } else {
        let proof = Proof::code(&code);
        let id = challenge.message().unwrap_or_else(|| proof.id.clone());
        send::messages(turn, settings, targets, &Proof { id, ..proof })
    };
    let event = turn.event(EventKind::Login).detail("is_resend", is_again.to_string());
    if let [message] = messages.as_slice()
        && !is_neutral
        && messenger::is_for(std::slice::from_ref(&message.target))
    {
        // The sender writes down itself when somebody gets the code.
        let Some(chat) = messenger::open(turn, message).await else {
            turn.web.record(&turn.realm, not_sent(event)).await;
            return challenge.close(turn, true).await.map(drop);
        };
        return challenge.note_chat(turn, chat).await;
    }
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
    let why = match send::send(web, realm, messages).await {
        Ok(sent) => {
            // The logs of the platform look for one event for each message.
            for one in sent {
                let event = event.clone().detail("type", "communications").detail("msgBody", one.to_json());
                web.record(realm, event).await;
            }
            return true;
        }
        Err(why) => why,
    };
    tracing::warn!(realm = realm.name, why = why.0, "a code was not sent");
    web.record(realm, not_sent(event)).await;
    false
}

fn not_sent(event: Event) -> Event {
    event.error(NOT_SENT).detail("reason", "Code send failed")
}

/// The contacts that a code went to, as one text.
fn fingerprint(targets: &[Target]) -> String {
    targets.iter().map(|target| target.to.as_str()).collect::<Vec<_>>().join("\n")
}

/// What the right code has shown.
#[derive(Default)]
struct Proven {
    /// It was only the one of the test mode.
    is_test: bool,
    /// Who got it, if that is Messenger.
    account: Option<Account>,
}

/// Whether what somebody typed is the code. Otherwise the text for the page.
async fn judge(
    turn: &mut Turn,
    settings: &Settings,
    challenge: &mut Challenge,
    typed: &str,
) -> Result<std::result::Result<Proven, String>> {
    if !challenge.count(turn, settings).await? {
        turn.wrong(TOO_MANY).await;
        return Ok(Err(String::new()));
    }
    let mut guess = challenge.check(turn, typed, settings.test_code.as_deref());
    // The enrollment may have gone back to its form, and other contacts may be there now.
    if !is_for_the_same(turn, settings, challenge) {
        guess = Guess::Missing;
    }
    let is_code = matches!(guess, Guess::Right { .. } | Guess::Expired);
    if guess == Guess::Wrong {
        feedback::tell(turn, challenge, false);
    }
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
            let account = if messenger::is_for(&targets(turn, settings)) {
                let chat = challenge.sent.as_ref().and_then(|sent| sent.chat.as_ref());
                match messenger::confirm(turn, settings, chat).await? {
                    Ok(account) => Some(account),
                    Err(key) => {
                        turn.wrong(NOT_CONFIRMED).await;
                        return Ok(Err(with_code_id(turn, key)));
                    }
                }
            } else {
                None
            };
            if is_test || !settings.is_deferred || !is_in_use(turn, settings, account.as_ref()).await? {
                feedback::tell(turn, challenge, true);
                return Ok(Ok(Proven { is_test, account }));
            }
            error = IN_USE;
            "resetAppOtp.auth.error.maxReceiverReuse"
        }
        Guess::Expired => {
            feedback::tell(turn, challenge, false);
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
/// was right: nobody else learns that a contact is known here. `account` is who got it by Messenger.
async fn is_in_use(turn: &Turn, settings: &Settings, account: Option<&Account>) -> Result<bool> {
    let Some(most) = settings.reuse else { return Ok(false) };
    // A code that goes two ways proves neither contact.
    if settings.courier == Courier::Both {
        return Ok(false);
    }
    for target in account.map_or_else(|| targets(turn, settings), |account| vec![account.target()]) {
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
    let mut holders = holders(&turn.web, &turn.realm, target.name(), &target.to, &settings.phone).await?;
    if let Some(own) = besides {
        holders.remove(&own.id);
    }
    Ok(i64::try_from(holders.len()).unwrap_or(i64::MAX))
}

/// The code was right.
async fn accept(turn: &mut Turn, settings: &Settings, proven: &Proven) -> Result<()> {
    let is_test = proven.is_test;
    if settings.is_deferred {
        let targets = targets(turn, settings);
        // A code that went to a telephone too does not prove who reads the mails.
        if !targets.is_empty() && targets.iter().all(Target::is_mail) {
            turn.set_note(EMAIL_VERIFIED, "true");
        }
        // The account gets the number as others will be compared with it.
        if let Some(number) = turn.note::<String>(&settings.phone) {
            turn.set_note(&settings.phone, normalize_number(&number));
        }
        // The account that comes out of the enrollment gets this channel. The code of the test mode proves nothing.
        if let [Target { channel: Channel::Chosen(channel), to }] = targets.as_slice()
            && !is_test
        {
            turn.set_note(note::VERIFIED_CHANNEL, channel.channel.name());
            match &proven.account {
                Some(account) => account.note(turn),
                None => turn.set_note(note::VERIFIED_DESTINATION, to),
            }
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

/// Which of the codes of this login the step asks for, and how many there are, if there are more. A neutral page does not say
/// it: the way of the flow can depend on the account.
async fn place(turn: &mut Turn, settings: &Settings) -> Result<Option<(usize, usize)>> {
    if !settings.has_progress || settings.disclosure == Disclosure::Neutral {
        return Ok(None);
    }
    Ok(turn.place_among_alike().await?.filter(|(_, all)| *all > 1))
}

async fn show(turn: &mut Turn, settings: &Settings, challenge: &Challenge, wrong: Option<String>) -> Result<Page> {
    let place = place(turn, settings).await?;
    Ok(page(turn, settings, challenge, wrong, place))
}

fn page(
    turn: &Turn,
    settings: &Settings,
    challenge: &Challenge,
    wrong: Option<String>,
    place: Option<(usize, usize)>,
) -> Page {
    let texts = &turn.texts;
    let kind = if settings.is_link { "otl" } else { "auth" };
    let title = texts.get(&format!("messageOtp.{kind}.title"), &[]).into_owned();
    if challenge.is_over(settings) {
        return over_page(turn, title);
    }
    let has_failed = challenge.sent.as_ref().is_some_and(|sent| sent.has_failed);
    let is_named = settings.disclosure == Disclosure::Named;
    let is_current = is_for_the_same(turn, settings, challenge);
    let chat = challenge.sent.as_ref().and_then(|sent| sent.chat.as_ref());
    let chat = chat.filter(|_| is_named && is_current && !has_failed);
    let title = if chat.is_some() { texts.get("messageOtp.messenger.title", &[]).into_owned() } else { title };
    let with_instruction = |text: Option<String>| {
        let parts = text.into_iter().chain(instruction(turn, settings.courier, kind));
        parts.collect::<Vec<_>>().join(" ")
    };
    let text = match settings.disclosure {
        // It speaks of a code.
        Disclosure::Neutral if settings.is_link => with_instruction(None),
        Disclosure::Neutral => with_instruction(Some(texts.get("messageOtp.auth.neutralSent", &[]).into_owned())),
        Disclosure::Named if settings.courier == Courier::None => {
            texts.get("messageOtp.auth.noChannel", &[]).into_owned()
        }
        Disclosure::Named if messenger::is_for(&targets(turn, settings)) && messenger::needs_password(turn) => {
            texts.get("messageOtp.messenger.reconnectNeedsPassword", &[]).into_owned()
        }
        // The time until another message has not passed yet. Then there is one for whoever comes back to this page.
        Disclosure::Named if !is_current => texts.get("messageOtp.auth.noCode", &[]).into_owned(),
        Disclosure::Named if has_failed => {
            let part = |key: &str| texts.get(key, &[]).into_owned();
            format!("{} {}", part("messageOtp.delivery.failedCode"), part("messageOtp.delivery.retry"))
        }
        Disclosure::Named if let Some(chat) = chat => messenger::words(turn, chat),
        Disclosure::Named => {
            let targets = targets(turn, settings);
            let contacts = targets.iter().map(send::mask).collect::<Vec<_>>().join(", ");
            let address = match targets.first() {
                Some(target @ Target { channel: Channel::Chosen(_), .. }) if !settings.is_link => {
                    let channel = texts.get(target.name().label_key(), &[]);
                    texts.get("messageOtp.auth.sentTo", &[&channel, &contacts]).into_owned()
                }
                _ => texts.get(&format!("messageOtp.{kind}.address"), &[&contacts]).into_owned(),
            };
            with_instruction(Some(address))
        }
    };
    let back = can_go_back(turn, settings).then(|| (BACK, texts.get("doBack", &[]).into_owned()));
    let look = Look { title, text, back, wrong, place, chat };
    if settings.is_link {
        return link_page(turn, settings, challenge, look);
    }
    code_page(turn, settings, challenge, look)
}
