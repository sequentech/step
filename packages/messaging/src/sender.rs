// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The interface every provider adapter implements, and the checks made
//! before a message is handed to one.

use crate::destination::Destination;
use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use sequent_core::types::messaging::{
    AccountCheck, AccountLimits, MessageAttemptState, MessageChannel, MessageContent,
    MessagePurpose, OutOfWindowPolicy, ProviderCapabilities, TemplateButton,
};
use strum_macros::{Display, EnumString};

/// One message, ready for a provider.
#[derive(Debug, Clone)]
pub struct OutboundMessage {
    pub channel: MessageChannel,
    pub purpose: MessagePurpose,
    pub destination: Destination,
    pub language: Option<String>,
    pub content: MessageContent,
    /// Provider-approved template for this purpose and language.
    pub provider_template: Option<String>,
    /// The values of that template's buttons, in its button order. `None`:
    /// the provider's default for the purpose
    /// ([`sequent_core::types::messaging::MessagingProvider::default_template_buttons`]);
    /// empty: none.
    pub template_buttons: Option<Vec<TemplateButton>>,
    /// Sent to providers that deduplicate requests.
    pub idempotency_key: String,
    /// Codes only: never sent after this instant.
    pub expires_at: Option<DateTime<Utc>>,
    /// When the recipient last opened the conversation (Messenger's Get
    /// Started or a referral), for conversation windows. Text the recipient
    /// writes doesn't count: it isn't kept.
    pub last_inbound_at: Option<DateTime<Utc>>,
    pub out_of_window: OutOfWindowPolicy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Display, EnumString)]
#[allow(non_camel_case_types)]
pub enum FailureKind {
    /// Retrying will not help: invalid recipient, rejected template...
    PERMANENT,
    /// Throttling or a temporary outage, reported before the provider
    /// processed the request.
    TRANSIENT,
}

/// A provider's refusal, without message content or credentials.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderFailure {
    pub kind: FailureKind,
    pub code: Option<String>,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SendOutcome {
    /// The provider took the message. Not proof of delivery.
    Accepted { provider_message_id: Option<String> },
    /// The provider refused it, so it was not sent.
    Rejected(ProviderFailure),
    /// The request never left this service (name resolution, connection,
    /// proxy, credentials or signing failed first): the provider didn't get
    /// it, so sending it again can't send it twice.
    NotSent { reason: String },
    /// The request may have been processed but its answer was lost.
    Unknown { reason: String },
}

impl SendOutcome {
    pub fn state(&self) -> MessageAttemptState {
        match self {
            SendOutcome::Accepted { .. } => MessageAttemptState::ACCEPTED,
            SendOutcome::Rejected(_) | SendOutcome::NotSent { .. } => MessageAttemptState::FAILED,
            SendOutcome::Unknown { .. } => MessageAttemptState::UNKNOWN,
        }
    }
}

/// A send, and the first try's reason when that try proved the request never
/// left and the message was sent once more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendReport {
    pub outcome: SendOutcome,
    pub resent_after: Option<String>,
}

/// Sends, and sends once more only when the first try never left this
/// service, a code is still valid and `may_resend` agrees (the caller's own
/// checks, such as no newer code for the recipient). Nothing that may have
/// reached the provider is sent again.
pub async fn send_resending_once_if_not_sent<F, Fut>(
    sender: &dyn ChannelSender,
    message: &OutboundMessage,
    may_resend: F,
) -> SendReport
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let outcome = sender.send(message).await;
    if let SendOutcome::NotSent { reason } = &outcome {
        let valid = message
            .expires_at
            .is_none_or(|expires_at| expires_at > Utc::now());
        if valid && may_resend().await {
            return SendReport {
                resent_after: Some(reason.clone()),
                outcome: sender.send(message).await,
            };
        }
    }
    SendReport {
        outcome,
        resent_after: None,
    }
}

#[async_trait]
pub trait ChannelSender: Send + Sync {
    fn capabilities(&self) -> ProviderCapabilities;

    async fn send(&self, message: &OutboundMessage) -> SendOutcome;

    /// Checks credentials and account readiness without sending anything.
    async fn check(&self) -> AccountCheck;

    /// Asks the provider what happened to a message whose outcome is
    /// unknown. `None` when the provider cannot tell.
    async fn reconcile(&self, _provider_message_id: &str) -> Option<MessageAttemptState> {
        None
    }
}

/// Why a message was not handed to the provider.
#[derive(Debug, Clone, PartialEq, Eq, Display)]
#[allow(non_camel_case_types)]
pub enum PreflightError {
    WRONG_RECIPIENT_KIND,
    UNSUPPORTED_PURPOSE,
    MISSING_APPROVED_TEMPLATE,
    OUTSIDE_CONVERSATION_WINDOW,
    DESTINATION_NOT_ALLOWED,
    CODE_EXPIRED,
    MISSING_CODE,
}

/// Checks capabilities, destination restrictions, conversation windows and
/// code expiry. Nothing that fails here reaches the provider.
pub fn preflight(
    capabilities: &ProviderCapabilities,
    limits: &AccountLimits,
    message: &OutboundMessage,
    now: DateTime<Utc>,
) -> Result<(), PreflightError> {
    if message.destination.kind != capabilities.recipient {
        return Err(PreflightError::WRONG_RECIPIENT_KIND);
    }
    if !capabilities.purposes.contains(&message.purpose) {
        return Err(PreflightError::UNSUPPORTED_PURPOSE);
    }
    if capabilities
        .template_required_for
        .contains(&message.purpose)
        && message.provider_template.is_none()
    {
        return Err(PreflightError::MISSING_APPROVED_TEMPLATE);
    }
    // Free-form messages need the conversation window. An approved template
    // may be sent outside it where the channel always uses templates, or
    // where the event allows out-of-window templates (Messenger utility
    // messages).
    if let Some(hours) = capabilities.conversation_window_hours {
        let in_window = message
            .last_inbound_at
            .map(|at| now - at < Duration::hours(i64::from(hours)))
            .unwrap_or(false);
        let template_allowed = message.provider_template.is_some()
            && (capabilities
                .template_required_for
                .contains(&message.purpose)
                || message.out_of_window == OutOfWindowPolicy::UTILITY_MESSAGES);
        if !in_window && !template_allowed {
            return Err(PreflightError::OUTSIDE_CONVERSATION_WINDOW);
        }
    }
    if !limits.allowed_calling_codes.is_empty() {
        if let Some(code) = message.destination.calling_code() {
            if !limits.allowed_calling_codes.iter().any(|c| c == code) {
                return Err(PreflightError::DESTINATION_NOT_ALLOWED);
            }
        }
    }
    if message.purpose == MessagePurpose::OTP {
        match message.expires_at {
            Some(expires_at) if expires_at <= now => {
                return Err(PreflightError::CODE_EXPIRED);
            }
            None => return Err(PreflightError::CODE_EXPIRED),
            _ => {}
        }
        if message
            .content
            .code
            .as_deref()
            .unwrap_or_default()
            .is_empty()
        {
            return Err(PreflightError::MISSING_CODE);
        }
    }
    Ok(())
}

/// Maps an HTTP exchange with a provider to an outcome. Connection failures
/// happen before the provider sees the request; timeouts and server errors
/// after it may have processed it, so they are unknown.
pub(crate) fn outcome_from_http(
    result: Result<(u16, String), reqwest::Error>,
    accepted_id: impl Fn(&str) -> Option<String>,
    failure_code: impl Fn(&str) -> Option<String>,
) -> SendOutcome {
    match result {
        Err(error) if error.is_connect() => SendOutcome::NotSent {
            reason: "provider unreachable".to_string(),
        },
        Err(error) if error.is_builder() => SendOutcome::Rejected(ProviderFailure {
            kind: FailureKind::TRANSIENT,
            code: None,
            reason: "provider unreachable".to_string(),
        }),
        Err(_) => SendOutcome::Unknown {
            reason: "no answer from the provider".to_string(),
        },
        Ok((status, body)) if (200..300).contains(&status) => SendOutcome::Accepted {
            provider_message_id: accepted_id(&body),
        },
        Ok((429, body)) => SendOutcome::Rejected(ProviderFailure {
            kind: FailureKind::TRANSIENT,
            code: failure_code(&body),
            reason: "rate limited by the provider".to_string(),
        }),
        Ok((status, body)) if (400..500).contains(&status) => {
            SendOutcome::Rejected(ProviderFailure {
                kind: FailureKind::PERMANENT,
                code: failure_code(&body),
                reason: format!("rejected by the provider with status {status}"),
            })
        }
        Ok((status, _)) => SendOutcome::Unknown {
            reason: format!("provider answered with status {status}"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sequent_core::types::messaging::MessagingProvider;
    use std::collections::VecDeque;
    use std::sync::Mutex;

    /// Answers with its queued outcomes, counting the sends.
    struct Scripted(Mutex<VecDeque<SendOutcome>>, Mutex<usize>);

    impl Scripted {
        fn new(outcomes: Vec<SendOutcome>) -> Self {
            Scripted(Mutex::new(outcomes.into()), Mutex::new(0))
        }

        fn sends(&self) -> usize {
            *self.1.lock().unwrap()
        }
    }

    #[async_trait]
    impl ChannelSender for Scripted {
        fn capabilities(&self) -> ProviderCapabilities {
            MessagingProvider::AWS_SNS
                .capabilities(MessageChannel::SMS)
                .unwrap()
        }

        async fn send(&self, _message: &OutboundMessage) -> SendOutcome {
            *self.1.lock().unwrap() += 1;
            self.0
                .lock()
                .unwrap()
                .pop_front()
                .expect("a scripted outcome")
        }

        async fn check(&self) -> AccountCheck {
            AccountCheck::default()
        }
    }

    fn not_sent(reason: &str) -> SendOutcome {
        SendOutcome::NotSent {
            reason: reason.to_string(),
        }
    }

    fn accepted() -> SendOutcome {
        SendOutcome::Accepted {
            provider_message_id: Some("id-1".to_string()),
        }
    }

    #[tokio::test]
    async fn only_a_send_that_never_left_is_sent_once_more() {
        let code = message(MessageChannel::SMS, MessagePurpose::OTP, "+639171234567");
        let sender = Scripted::new(vec![not_sent("refused"), accepted()]);
        let report = send_resending_once_if_not_sent(&sender, &code, || async { true }).await;
        assert_eq!(report.outcome, accepted());
        assert_eq!(report.resent_after.as_deref(), Some("refused"));
        assert_eq!(sender.sends(), 2);

        let sender = Scripted::new(vec![not_sent("refused"), not_sent("refused again")]);
        let report = send_resending_once_if_not_sent(&sender, &code, || async { true }).await;
        assert_eq!(report.outcome, not_sent("refused again"));
        assert_eq!(sender.sends(), 2);

        let unclear = SendOutcome::Unknown {
            reason: "no answer".to_string(),
        };
        let refused = SendOutcome::Rejected(ProviderFailure {
            kind: FailureKind::TRANSIENT,
            code: None,
            reason: "throttled".to_string(),
        });
        for outcome in [unclear, refused] {
            let sender = Scripted::new(vec![outcome.clone()]);
            let report = send_resending_once_if_not_sent(&sender, &code, || async { true }).await;
            assert_eq!(
                report,
                SendReport {
                    outcome,
                    resent_after: None
                }
            );
            assert_eq!(sender.sends(), 1);
        }
    }

    #[tokio::test]
    async fn a_replaced_or_expired_code_is_not_sent_again() {
        let code = message(MessageChannel::SMS, MessagePurpose::OTP, "+639171234567");
        let sender = Scripted::new(vec![not_sent("refused")]);
        let report = send_resending_once_if_not_sent(&sender, &code, || async { false }).await;
        assert_eq!(report.outcome, not_sent("refused"));
        assert_eq!(sender.sends(), 1);

        let mut expired = code.clone();
        expired.expires_at = Some(Utc::now() - Duration::seconds(1));
        let sender = Scripted::new(vec![not_sent("refused")]);
        let report = send_resending_once_if_not_sent(&sender, &expired, || async { true }).await;
        assert_eq!(report.resent_after, None);
        assert_eq!(sender.sends(), 1);
    }

    fn message(channel: MessageChannel, purpose: MessagePurpose, to: &str) -> OutboundMessage {
        OutboundMessage {
            channel,
            purpose,
            destination: Destination::parse(channel, to).expect("destination"),
            language: Some("en".to_string()),
            content: MessageContent {
                subject: None,
                text: "Your code is 123456".to_string(),
                html: None,
                template_parameters: vec![],
                code: Some("123456".to_string()),
            },
            provider_template: None,
            template_buttons: None,
            idempotency_key: "key".to_string(),
            expires_at: Some(Utc::now() + Duration::minutes(5)),
            last_inbound_at: None,
            out_of_window: OutOfWindowPolicy::DISABLED,
        }
    }

    fn capabilities(provider: MessagingProvider, channel: MessageChannel) -> ProviderCapabilities {
        provider.capabilities(channel).expect("capabilities")
    }

    #[test]
    fn whatsapp_requires_an_approved_template() {
        let caps = capabilities(
            MessagingProvider::WHATSAPP_CLOUD_API,
            MessageChannel::WHATSAPP,
        );
        let mut whatsapp = message(
            MessageChannel::WHATSAPP,
            MessagePurpose::OTP,
            "+639171234567",
        );
        assert_eq!(
            preflight(&caps, &AccountLimits::default(), &whatsapp, Utc::now()),
            Err(PreflightError::MISSING_APPROVED_TEMPLATE)
        );
        whatsapp.provider_template = Some("otp_en".to_string());
        assert_eq!(
            preflight(&caps, &AccountLimits::default(), &whatsapp, Utc::now()),
            Ok(())
        );
    }

    #[test]
    fn expired_or_missing_codes_are_never_sent() {
        let caps = capabilities(MessagingProvider::AWS_SNS, MessageChannel::SMS);
        let mut sms = message(MessageChannel::SMS, MessagePurpose::OTP, "+639171234567");
        sms.expires_at = Some(Utc::now() - Duration::seconds(1));
        assert_eq!(
            preflight(&caps, &AccountLimits::default(), &sms, Utc::now()),
            Err(PreflightError::CODE_EXPIRED)
        );
        sms.expires_at = None;
        assert_eq!(
            preflight(&caps, &AccountLimits::default(), &sms, Utc::now()),
            Err(PreflightError::CODE_EXPIRED)
        );
        sms.expires_at = Some(Utc::now() + Duration::minutes(1));
        sms.content.code = None;
        assert_eq!(
            preflight(&caps, &AccountLimits::default(), &sms, Utc::now()),
            Err(PreflightError::MISSING_CODE)
        );
    }

    #[test]
    fn messenger_needs_a_recent_interaction() {
        let caps = capabilities(
            MessagingProvider::MESSENGER_SEND_API,
            MessageChannel::MESSENGER,
        );
        let now = Utc::now();
        let mut notice = message(
            MessageChannel::MESSENGER,
            MessagePurpose::NOTICE,
            "123456789",
        );
        notice.last_inbound_at = Some(now - Duration::hours(25));
        assert_eq!(
            preflight(&caps, &AccountLimits::default(), &notice, now),
            Err(PreflightError::OUTSIDE_CONVERSATION_WINDOW)
        );
        notice.last_inbound_at = Some(now - Duration::hours(2));
        assert_eq!(
            preflight(&caps, &AccountLimits::default(), &notice, now),
            Ok(())
        );

        // Outside the window only an approved template passes, and only
        // when the event allows utility messages.
        notice.last_inbound_at = None;
        notice.out_of_window = OutOfWindowPolicy::UTILITY_MESSAGES;
        assert_eq!(
            preflight(&caps, &AccountLimits::default(), &notice, now),
            Err(PreflightError::OUTSIDE_CONVERSATION_WINDOW)
        );
        notice.provider_template = Some("enrollment_approved".to_string());
        assert_eq!(
            preflight(&caps, &AccountLimits::default(), &notice, now),
            Ok(())
        );
        notice.out_of_window = OutOfWindowPolicy::DISABLED;
        assert_eq!(
            preflight(&caps, &AccountLimits::default(), &notice, now),
            Err(PreflightError::OUTSIDE_CONVERSATION_WINDOW)
        );
    }

    #[test]
    fn destinations_outside_the_allowed_calling_codes_are_refused() {
        let caps = capabilities(MessagingProvider::AWS_SNS, MessageChannel::SMS);
        let limits = AccountLimits {
            allowed_calling_codes: vec!["63".to_string()],
            ..Default::default()
        };
        let sms = message(MessageChannel::SMS, MessagePurpose::NOTICE, "+447700900123");
        assert_eq!(
            preflight(&caps, &limits, &sms, Utc::now()),
            Err(PreflightError::DESTINATION_NOT_ALLOWED)
        );
        let sms = message(MessageChannel::SMS, MessagePurpose::NOTICE, "+639171234567");
        assert_eq!(preflight(&caps, &limits, &sms, Utc::now()), Ok(()));
    }

    #[test]
    fn http_answers_map_to_outcomes() {
        let id = |body: &str| Some(body.to_string());
        let code = |_: &str| Some("E1".to_string());
        assert_eq!(
            outcome_from_http(Ok((200, "wamid.1".to_string())), id, code),
            SendOutcome::Accepted {
                provider_message_id: Some("wamid.1".to_string())
            }
        );
        assert_eq!(
            outcome_from_http(Ok((400, String::new())), id, code).state(),
            MessageAttemptState::FAILED
        );
        assert_eq!(
            outcome_from_http(Ok((429, String::new())), id, code),
            SendOutcome::Rejected(ProviderFailure {
                kind: FailureKind::TRANSIENT,
                code: Some("E1".to_string()),
                reason: "rate limited by the provider".to_string(),
            })
        );
        assert_eq!(
            outcome_from_http(Ok((502, String::new())), id, code).state(),
            MessageAttemptState::UNKNOWN
        );
    }
}
