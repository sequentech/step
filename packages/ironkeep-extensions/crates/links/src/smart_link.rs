// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! `smart-link`: asks for a name or a mail address, and sends a link that logs the user in. In the browser that waits, the
//! login goes on. Everywhere else the link begins one of its own, in which there are no other steps: those that everybody
//! has to pass go before this one.
//!
//! Nobody learns here who exists: whatever somebody types, the page says that a mail is on its way if there is an account.
//! Only the events tell what was wrong.

use crate::bridge::{self, Claims};
use futures_util::future::BoxFuture;
use ironkeep::{
    ik_core::{
        Error, Result,
        event::EventKind,
        mail::{Content, Letter, Written},
        profile::By,
        user::{NewUser, UPDATE_PASSWORD, set_action},
    },
    ik_login::{Kind, Level, Move, Page, Turn, extend::Step},
    ik_store::UserRow,
    ik_web::Params,
};
use sequent_messaging::{
    channel::{Channel, Reason},
    destination::normalize_mail,
    mail::Mail,
    voter::{Source, VoterChannel, shape},
};

pub struct SmartLink;

const ID: &str = "smart-link";
const CREATE: &str = "smart-create-nonexistent-user";
const WANT_PROFILE: &str = "smart-update-profile-action";
const WANT_PASSWORD: &str = "smart-update-password-action";
const REUSABLE: &str = "smart-allow-token-reuse";
const CONFIRM_EMAIL: &str = "smart-mark-email-verified";

/// Seconds that a link counts.
const LIFESPAN: i64 = 24 * 60 * 60;
/// The note with the id of the user who was sent a link, which is empty for nobody: to load the page again must not send
/// another one.
const SENT: &str = "smart-link.sent";
/// The name of these mails for the limit on what strangers can cause.
const LIMIT: &str = "smart link";
const UPDATE_PROFILE: &str = "UPDATE_PROFILE";

impl Step for SmartLink {
    fn id(&self) -> &'static str {
        ID
    }

    fn method(&self) -> Option<&'static str> {
        Some("email")
    }

    fn start<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async {
            let user = turn.user().cloned();
            if user.is_none() && !turn.is_for_nobody() {
                return Ok(turn.login_page(Kind::Username, None).into());
            }
            if let Some(user) = user.clone().filter(|user| bridge::is_opened(turn, user)) {
                turn.set_proven_user(user);
                return Ok(Move::Pass);
            }
            if turn.note::<String>(SENT).is_none_or(|sent| sent != id_of(user.as_ref())) {
                if let Some(end) = turn.without_mails(EventKind::Login).await {
                    return Ok(end);
                }
                send(turn, user.as_ref(), false).await?;
            }
            Ok(sent(turn).into())
        })
    }

    fn answer<'a>(&'a self, turn: &'a mut Turn, form: &'a Params) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async {
            // Whoever has proven who they are stays that.
            if turn.is_proven() {
                return self.start(turn).await;
            }
            let name: String = form.get("username").unwrap_or_default().trim().chars().take(255).collect();
            if name.is_empty() {
                turn.wrong("user_not_found").await;
                let text = turn.texts.get("missingUsernameMessage", &[]).into_owned();
                return Ok(turn.login_page(Kind::Username, Some(text)).into());
            }
            if let Some(end) = turn.without_mails(EventKind::Login).await {
                return Ok(end);
            }
            turn.set_name(Some(name.clone()));
            turn.read_remember(form);
            turn.remove_note(SENT);
            turn.forget_user();
            let user = match find(turn, &name).await? {
                Ok(user) => {
                    turn.set_user(user.clone());
                    Some(user)
                }
                Err(error) => {
                    turn.wrong(error).await;
                    turn.be_nobody();
                    None
                }
            };
            send(turn, user.as_ref(), is_remembered(turn, form)).await?;
            Ok(sent(turn).into())
        })
    }
}

fn is_remembered(turn: &Turn, form: &Params) -> bool {
    let is_ticked = form.get("rememberMe").is_some_and(|value| value.eq_ignore_ascii_case("on"));
    turn.realm.settings.login.remember_me && is_ticked
}

/// Whether a setting is on. `usual` is what counts without one.
fn is_on(turn: &Turn, name: &str, usual: bool) -> bool {
    turn.setting(name).map_or(usual, |value| value.trim().eq_ignore_ascii_case("true"))
}

/// The user who gets a link, perhaps a new one. The error is for the event.
async fn find(turn: &Turn, name: &str) -> Result<Result<UserRow, &'static str>> {
    let found = turn.web.seek_user(&turn.realm, name).await?.filter(|user| user.service_client.is_none());
    let user = match found {
        Some(user) => user,
        None if is_on(turn, CREATE, false) => match create(turn, name).await? {
            Some(user) => return Ok(Ok(user)),
            None => return Ok(Err("invalid_email")),
        },
        None => return Ok(Err("invalid_email")),
    };
    if !user.enabled {
        return Ok(Err("user_disabled"));
    }
    if user.email.as_deref().and_then(normalize_mail).is_none() {
        return Ok(Err("invalid_email"));
    }
    let conn = turn.web.store.get().await?;
    if turn.web.failures(&conn, &turn.realm, &user.id).await?.locked_until > turn.web.clock.now() {
        return Ok(Err("user_temporarily_disabled"));
    }
    Ok(Ok(user))
}

/// Creates somebody whose name is their mail address. None if it is no address, or if the realm refuses such a user.
async fn create(turn: &Turn, name: &str) -> Result<Option<UserRow>> {
    let Some(address) = normalize_mail(name) else { return Ok(None) };
    let mut new = NewUser::new(&address, turn.web.clock.millis());
    new.row.email = Some(address);
    for (setting, action) in [(WANT_PASSWORD, UPDATE_PASSWORD), (WANT_PROFILE, UPDATE_PROFILE)] {
        if is_on(turn, setting, false) {
            set_action(&mut new.row, action, true);
        }
    }
    let user = match turn.web.create_user(&turn.realm, By::Mapper, None, new).await {
        Ok(user) => user,
        Err(error @ (Error::Taken(_) | Error::Profile(_))) => {
            tracing::warn!(realm = turn.realm.name, "a user for a smart link was not created: {error}");
            return Ok(None);
        }
        Err(error) => return Err(error),
    };
    let event = turn.event(EventKind::Register).user(&user.id).detail("register_method", ID);
    turn.web.record(&turn.realm, event.detail("username", &user.username)).await;
    Ok(Some(user))
}

/// Why a user cannot have a link, if so. It goes only by mail, so nobody gets one who has chosen another channel: a message
/// for one channel never goes to another one.
fn refusal(user: &UserRow) -> Option<Reason> {
    if shape(&user.attributes.0) != Source::Legacy {
        match VoterChannel::of(user) {
            None => return Some(Reason::NoContactChannel),
            Some(channel) if channel.channel != Channel::Email => return Some(Reason::LinkOnlyByMail),
            Some(_) => {}
        }
    }
    user.email.as_deref().is_none_or(str::is_empty).then_some(Reason::NoContactChannel)
}

/// For the note about who was sent a link.
fn id_of(user: Option<&UserRow>) -> &str {
    user.map(|user| user.id.as_str()).unwrap_or_default()
}

/// Sends the link, soon. The page says the same whatever comes of that. The login waits for a link even if nobody gets it:
/// the addresses of the page tell whether it does.
async fn send(turn: &mut Turn, user: Option<&UserRow>, remember_me: bool) -> Result<()> {
    turn.set_note(SENT, id_of(user));
    let claims = Claims {
        redirect_uri: turn.wish().redirect_uri.clone(),
        scopes: turn.wish().scope.clone(),
        remember_me,
        mark_email_verified: is_on(turn, CONFIRM_EMAIL, true),
        mailed_to: user.and_then(|user| user.email.clone()),
        waits: Some(turn.id().to_owned()),
    };
    let kind = if is_on(turn, REUSABLE, true) { bridge::REUSABLE } else { bridge::ONCE };
    let link = turn.make_link(kind, claims.into_map()?, LIFESPAN).await?;
    let Some(user) = user else { return Ok(()) };
    if let Some(reason) = refusal(user) {
        tracing::warn!(realm = turn.realm.name, user = user.id, %reason, "a smart link was not sent");
        return Ok(());
    }
    let mail = Mail::link(&turn.texts, turn.realm.display_name(), &link, &(LIFESPAN / 60).to_string());
    let written = Written {
        plain: Some(mail.plain),
        expires_at: Some(turn.web.clock.now().saturating_add(LIFESPAN)),
        limit: Some(LIMIT),
        ..Written::new(mail.subject, mail.body)
    };
    let mut letter = Letter::new(&turn.realm, user, Content::from(written));
    letter.locale = Some(turn.texts.locale().to_owned());
    turn.web.queue_mail(letter);
    Ok(())
}

/// The page that waits for the link.
fn sent(turn: &Turn) -> Page {
    let page = Page::new(Kind::Info, turn.texts.get("messageOtp.otl.title", &[]));
    page.message(Level::Success, turn.texts.get("emailSentMessage", &[]))
}
