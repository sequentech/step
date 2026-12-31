// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Sends messages of one realm in one language, through the sender of the platform or from this server.

use crate::{
    channel::{Channel, Courier, Purpose, Reason, State},
    codes::page_change,
    config::Messaging,
    destination::mask,
    mail::Mail,
    sender::{Content, LinkRef, LinkWish, Message, Receipt, Sender},
    sms::{CODE_KEY, SmsError},
    voter::VoterChannel,
};
use ironkeep::{
    ik_core::{
        App, Realm,
        event::EventKind,
        mail::{Letter, MailError, Written},
        text::Texts,
    },
    ik_crypto::{digest::sha256, encoding::hex},
    ik_login::Turn,
    ik_store::UserRow,
};
use sequent_common::{
    moment::instant,
    realm_name::{EventRealm, tenant_of},
};
use serde_json::json;
use url::Url;

/// Everything that sending needs.
#[derive(Clone, Copy)]
pub struct Post<'a> {
    pub app: &'a App,
    pub realm: &'a Realm,
    /// In the language of whoever gets the message.
    pub texts: &'a Texts,
    pub messaging: &'a Messaging,
}

/// Why nothing was sent.
#[derive(Debug, thiserror::Error)]
pub enum NotSent {
    #[error(transparent)]
    Sms(#[from] SmsError),
    #[error(transparent)]
    Mail(#[from] MailError),
    #[error("{0}")]
    Refused(Reason),
    /// The channel has no address, number or id.
    #[error("the voter has no contact for the channel")]
    NoDestination,
}

/// A code on its way to somebody.
#[derive(Clone, Copy)]
pub struct Code<'a> {
    /// Of this code only. Whoever gets the same code twice gets one message.
    pub id: &'a str,
    /// The code itself, or a link that stands for it.
    pub secret: &'a str,
    pub is_link: bool,
    /// Seconds that it counts.
    pub seconds: i64,
    /// Millisecond since 1970 at which it ends.
    pub until: i64,
}

/// Where a code goes.
#[derive(Clone, Copy, Debug)]
pub enum CodeTo<'a> {
    /// To the channel of the account, see [`crate::codes`].
    Channel {
        channel: &'a VoterChannel,
        /// Stands for the login, see [`session_digest`]. Links of Messenger belong to one login.
        session: &'a str,
        /// Whether an account may connect to the new page of the election event by this code.
        may_reconnect: bool,
    },
    /// To the address and the number that there are, by mail, SMS or both.
    Courier { courier: Courier, email: Option<&'a str>, number: Option<&'a str> },
}

/// What became of a code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeOutcome {
    /// [`State::Failed`] means that nobody can have the code, and the step must forget it.
    pub state: State,
    /// Why it is not accepted yet. For the event, with the state: `send_state` and `send_reason`.
    pub reason: Option<String>,
    /// For Messenger: what to show on the page.
    pub link: Option<CodeLink>,
    /// What the provider of SMS calls the code. It wants to hear later whether it was right.
    pub sms_reference: Option<String>,
    /// What this server sent by itself, for [`record`].
    pub sent: Vec<Sent>,
}

/// A link that opens a chat of Messenger. It is as good as the code.
#[derive(Clone, PartialEq, Eq)]
pub struct CodeLink {
    pub reference: String,
    pub address: String,
    /// The new page that the account connects to.
    pub reconnects: Option<String>,
}

impl std::fmt::Debug for CodeLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CodeLink(***)")
    }
}

/// What the events know about a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sent {
    pub channel: Option<Channel>,
    /// Masked.
    pub to: String,
    pub message_id: Option<String>,
    pub state: State,
    pub reason: Option<String>,
}

impl Sent {
    /// Something that this server sent itself.
    pub fn ours(channel: Channel, destination: &str) -> Self {
        let to = mask(channel, destination);
        Self { channel: Some(channel), to, message_id: None, state: State::Accepted, reason: None }
    }

    /// The detail `msgBody` of an event.
    pub fn to_json(&self) -> String {
        let mut body = json!({"channel": self.channel, "to": self.to, "state": self.state});
        if let Some(body) = body.as_object_mut() {
            body.extend(self.message_id.iter().map(|id| ("message_id".to_owned(), json!(id))));
            body.extend(self.reason.iter().map(|reason| ("reason".to_owned(), json!(reason))));
        }
        body.to_string()
    }
}

/// Writes down that messages were sent, in the way that the logs of the platform look for: one event each, of the kind of
/// what the user is doing.
pub async fn record(turn: &Turn, kind: EventKind, sent: &[Sent]) {
    for one in sent {
        let event = turn.event(kind).detail("type", "communications").detail("msgBody", one.to_json());
        turn.web.record(&turn.realm, event).await;
    }
}

impl<'a> Post<'a> {
    /// With the senders of this server.
    pub fn new(app: &'a App, realm: &'a Realm, texts: &'a Texts) -> Self {
        Self { app, realm, texts, messaging: Messaging::of(app) }
    }

    /// For a step or an action.
    pub fn of(turn: &'a Turn) -> Self {
        Self::new(&turn.web, &turn.realm, &turn.texts)
    }

    /// The id of the tenant that the realm belongs to.
    pub fn tenant(&self) -> Option<&'a str> {
        let name = &self.realm.name;
        EventRealm::parse(name).map(|realm| realm.tenant).or_else(|| tenant_of(name))
    }

    pub fn election_event(&self) -> Option<&'a str> {
        Some(EventRealm::parse(&self.realm.name)?.event)
    }

    pub fn sender(&self) -> Sender<'a> {
        self.messaging.sender(self.realm)
    }

    /// Sends one of our texts by SMS, from this server.
    pub async fn sms(&self, number: &str, key: &str, args: &[&str]) -> Result<Option<String>, SmsError> {
        self.messaging.sms.send(self.app, self.texts, number, key, args).await
    }

    /// Sends a mail from this server, through the carrier of the option or the mail server of the realm.
    pub async fn mail(&self, to: &str, mail: &Mail) -> Result<(), MailError> {
        let mut written = Written::new(mail.subject.as_str(), mail.body.clone());
        written.plain = Some(mail.plain.clone());
        self.app.send_mail(&Letter::to(self.realm, to, self.texts.locale(), written)).await
    }

    /// Sends a code. `user` is none for somebody who enrolls; `voter` is the account that the enrollment found.
    pub async fn send_code(
        &self,
        user: Option<&UserRow>,
        voter: Option<&str>,
        to: CodeTo<'_>,
        code: Code<'_>,
    ) -> Result<CodeOutcome, NotSent> {
        match to {
            CodeTo::Courier { courier, email, number } => self.code_from_here(courier, email, number, code).await,
            CodeTo::Channel { channel, session, may_reconnect } => {
                let destination = Some(channel.destination.as_str());
                match channel.channel {
                    Channel::Email if !self.sender().delivers(Channel::Email) => {
                        self.code_from_here(Courier::Email, destination, None, code).await
                    }
                    Channel::Sms if !self.sender().delivers(Channel::Sms) => {
                        self.code_from_here(Courier::Sms, None, destination, code).await
                    }
                    Channel::Messenger => {
                        self.code_by_messenger(user.is_some(), channel, session, may_reconnect, code).await
                    }
                    _ => self.code_by_sender(user.map(|user| user.id.as_str()).or(voter), channel, code).await,
                }
            }
        }
    }

    async fn code_from_here(
        &self,
        courier: Courier,
        email: Option<&str>,
        number: Option<&str>,
        code: Code<'_>,
    ) -> Result<CodeOutcome, NotSent> {
        if code.is_link && courier.has_sms() && self.messaging.sms.sends_only_codes() {
            tracing::warn!("{}", Reason::OnlyCodes);
            return Err(NotSent::Refused(Reason::OnlyCodes));
        }
        let mut outcome = CodeOutcome::new(State::Accepted, None);
        let (name, minutes) = (self.realm.display_name(), code.minutes());
        if let Some(number) = filled(number).filter(|_| courier.has_sms()) {
            let key = if code.is_link { "messageOtp.sendLink.sms.text" } else { CODE_KEY };
            outcome.sms_reference = self.sms(number, key, &[name, code.secret, &minutes]).await?;
            outcome.sent.push(Sent::ours(Channel::Sms, number));
        }
        if let Some(address) = filled(email).filter(|_| courier.has_mail()) {
            self.mail(address, &self.code_mail(code)).await?;
            outcome.sent.push(Sent::ours(Channel::Email, address));
        }
        Ok(outcome)
    }

    fn code_mail(&self, code: Code<'_>) -> Mail {
        let write = if code.is_link { Mail::link } else { Mail::code };
        write(self.texts, self.realm.display_name(), code.secret, &code.minutes())
    }

    fn code_content(&self, channel: Channel, code: Code<'_>) -> Content {
        let minutes = code.minutes();
        let key = if code.is_link { "messageOtp.sendLink.sms.text" } else { "messageOtp.sendCode.message.text" };
        let text = self.texts.get(key, &[self.realm.display_name(), code.secret, &minutes]).into_owned();
        let content = Content {
            text,
            template_parameters: vec![code.secret.to_owned(), minutes],
            code: (!code.is_link).then(|| code.secret.to_owned()),
            ..Content::default()
        };
        if channel == Channel::Email { content.with_mail(&self.code_mail(code)) } else { content }
    }

    async fn code_by_sender(
        &self,
        voter: Option<&str>,
        channel: &VoterChannel,
        code: Code<'_>,
    ) -> Result<CodeOutcome, NotSent> {
        let destination = filled(Some(&channel.destination)).ok_or(NotSent::NoDestination)?;
        let receipt = self
            .hand_over(Message {
                voter_id: voter,
                channel: Some(channel.channel),
                destination: Some(destination),
                content: &self.code_content(channel.channel, code),
                logical_key: &format!("otp:{}", code.id),
                expires_at: Some(&instant(code.until)),
                template_key: if code.is_link { "otl" } else { "otp" },
                ..self.message(Purpose::Otp)
            })
            .await;
        let reason = receipt.reason.filter(|reason| receipt.state != State::Accepted && !reason.trim().is_empty());
        Ok(CodeOutcome::new(receipt.state, reason))
    }

    /// A message of this realm without anything in it.
    pub(crate) fn message(&self, purpose: Purpose) -> Message<'_> {
        static NOTHING: Content =
            Content { subject: None, text: String::new(), html: None, template_parameters: Vec::new(), code: None };
        Message {
            tenant_id: self.tenant(),
            election_event_id: self.election_event(),
            voter_id: None,
            channel: None,
            purpose,
            destination: None,
            language: self.texts.locale(),
            content: &NOTHING,
            logical_key: "",
            expires_at: None,
            template_key: "",
            election_ids: None,
            recipient: None,
        }
    }

    pub(crate) async fn hand_over(&self, message: Message<'_>) -> Receipt {
        self.sender().send(self.app, &message).await
    }

    /// The code goes into a chat that the user opens with a link. An account that is connected gets a link that only this
    /// account can open.
    async fn code_by_messenger(
        &self,
        is_user: bool,
        channel: &VoterChannel,
        session: &str,
        may_reconnect: bool,
        code: Code<'_>,
    ) -> Result<CodeOutcome, NotSent> {
        let connected = filled(Some(&channel.destination)).filter(|_| is_user);
        let reconnects = connected.filter(|_| may_reconnect).and_then(|_| page_change(self.realm, channel));
        let expected = connected.filter(|_| reconnects.is_none());
        let wish = LinkWish {
            tenant_id: self.tenant(),
            election_event_id: self.election_event(),
            auth_session: session,
            challenge: &challenge_digest(session, code.id),
            code: code.secret,
            language: self.texts.locale(),
            content: &self.code_content(Channel::Messenger, code),
            expires_at: &instant(code.until),
            expected_recipient: expected,
            expected_page: expected.and(channel.page.as_deref()),
        };
        let link = match self.sender().create_link(self.app, &wish).await {
            Ok(link) if is_safe_link(&link.link) => link,
            Ok(_) => {
                tracing::warn!("A link for Messenger is not a secure one, so it is not shown");
                return Ok(CodeOutcome::new(State::Failed, None));
            }
            Err(error) => {
                tracing::warn!(%error, "There is no link for Messenger");
                return Ok(CodeOutcome::new(State::Failed, None));
            }
        };
        let link = CodeLink { reference: link.reference, address: link.link, reconnects };
        Ok(CodeOutcome { link: Some(link), ..CodeOutcome::new(State::Queued, None) })
    }

    /// What to ask the sender about a link that [`Self::send_code`] gave. `challenge` is that of [`challenge_digest`].
    pub fn link<'b>(&self, reference: &'b str, session: &'b str, challenge: &'b str) -> LinkRef<'b>
    where
        'a: 'b,
    {
        LinkRef { tenant_id: self.tenant(), reference, auth_session: session, challenge }
    }
}

impl CodeOutcome {
    fn new(state: State, reason: Option<String>) -> Self {
        Self { state, reason, link: None, sms_reference: None, sent: Vec::new() }
    }
}

impl Code<'_> {
    /// As texts say it.
    fn minutes(&self) -> String {
        self.seconds.div_euclid(60).to_string()
    }
}

impl Content {
    /// The words of a mail in place of the text.
    pub(crate) fn with_mail(self, mail: &Mail) -> Self {
        Self { subject: Some(mail.subject.clone()), text: mail.plain.clone(), html: Some(mail.html()), ..self }
    }
}

/// What the platform knows of a login: nothing that anybody could use. `login` is any text that belongs to one login only.
pub fn session_digest(login: &str) -> String {
    hex(sha256(format!("auth-session:{login}")))
}

/// Stands for one code of a login.
pub fn challenge_digest(session: &str, code_id: &str) -> String {
    hex(sha256(format!("challenge:{session}:{code_id}")))
}

/// Whether a link can be shown to people.
pub fn is_safe_link(link: &str) -> bool {
    Url::parse(link.trim()).is_ok_and(|url| url.scheme() == "https" && url.has_host())
}

fn filled(text: Option<&str>) -> Option<&str> {
    text.map(str::trim).filter(|text| !text.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        sender::Policy,
        sms::{Outbox, Sms},
    };
    use ik_testkit::{MailOptions, TestApp, TestMail};

    #[test]
    fn events_get_no_contact() {
        let sent = Sent::ours(Channel::Email, "voter@example.org");
        let expected = json!({"channel": "EMAIL", "to": "vo••••••••@example.org", "state": "ACCEPTED"});
        assert_eq!(serde_json::from_str::<serde_json::Value>(&sent.to_json()).unwrap(), expected);
        let failed = Sent {
            channel: None,
            to: String::new(),
            message_id: Some("7".to_owned()),
            state: State::Failed,
            reason: Some("No contact channel".to_owned()),
        };
        let expected =
            json!({"channel": null, "to": "", "message_id": "7", "state": "FAILED", "reason": "No contact channel"});
        assert_eq!(serde_json::from_str::<serde_json::Value>(&failed.to_json()).unwrap(), expected);
    }

    #[test]
    fn only_secure_links_are_shown() {
        for (link, expected) in [
            ("https://m.me/page?ref=1", true),
            (" HTTPS://m.me/page ", true),
            ("http://m.me/page", false),
            ("javascript:alert(1)", false),
            ("https:///x", true),
            ("", false),
        ] {
            assert_eq!(is_safe_link(link), expected, "{link}");
        }
    }

    #[tokio::test]
    async fn a_code_goes_out_in_a_mail_with_the_words_of_the_realm() {
        let mut mails = TestMail::with(MailOptions::default()).await;
        let app = TestApp::trusting(mails.authority()).await;
        let texts = json!({"en": {
            "messageOtp.sendCode.email.subject": "Code of {0}",
            "messageOtp.sendCode.email.htmlBody": "<p>Yours is <b>{1}</b> for {2} minutes</p>",
            "messageOtp.sendCode.email.textBody": "Yours is {1} for {2} minutes",
        }});
        let realm = json!({
            "realm": "tenant-acme-event-1", "displayName": "Acme <b>", "enabled": true,
            "smtpServer": mails.settings(), "localizationTexts": texts,
        });
        app.create(realm).await;
        let realm = app.load("tenant-acme-event-1").await;
        let texts = realm.texts_for("en");
        let messaging = Messaging { harvest: None, policy: Policy::KeycloakOnly, sms: Sms::Kept(Outbox::default()) };
        let post = Post { app: &app, realm: &realm, texts: &texts, messaging: &messaging };
        assert_eq!((post.tenant(), post.election_event()), (Some("acme"), Some("1")));

        let code = Code { id: "1", secret: "123456", is_link: false, seconds: 300, until: 0 };
        let courier = |courier, number| CodeTo::Courier { courier, email: Some("voter@example.org"), number };
        let sent = post.send_code(None, None, courier(Courier::Both, Some("+34600111222")), code).await.unwrap();
        let channels: Vec<_> = sent.sent.iter().map(|sent| sent.channel).collect();
        assert_eq!((sent.state, channels), (State::Accepted, vec![Some(Channel::Sms), Some(Channel::Email)]));
        let mail = mails.next().await;
        assert_eq!((&*mail.to, &*mail.subject), ("voter@example.org", "Code of Acme <b>"));
        assert_eq!(mail.text, "Yours is 123456 for 5 minutes\n");
        assert!(mail.html.contains("<strong>123456</strong>"), "{}", mail.html);

        // Nobody may believe that a code is on its way if it is not.
        mails.refuse("550 no");
        let refused = post.send_code(None, None, courier(Courier::Email, None), code).await;
        assert!(matches!(refused, Err(NotSent::Mail(_))), "{refused:?}");
    }
}
