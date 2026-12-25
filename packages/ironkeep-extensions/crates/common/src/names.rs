// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The names that realms, users and logins of the platform use. They are written into realms and users that exist, so none
//! of them can change.

/// Attributes of a user.
pub mod user {
    /// Where the account gets its messages, by the name of the channel.
    pub const MESSAGE_CHANNEL: &str = "sequent.read-only.message-channel";
    /// The number of that channel, if it has one.
    pub const MESSAGE_NUMBER: &str = "sequent.read-only.message-number";
    /// Of the first release, as is [`VIBER_NUMBER`] and [`VERIFIED_CHANNELS`].
    pub const WHATSAPP_NUMBER: &str = "sequent.read-only.whatsapp-number";
    pub const VIBER_NUMBER: &str = "sequent.read-only.viber-number";
    pub const VERIFIED_CHANNELS: &str = "sequent.read-only.verified-channels";
    /// The id of the user at one page of Messenger, and that page.
    pub const MESSENGER_ID: &str = "sequent.read-only.messenger-id";
    pub const MESSENGER_PAGE: &str = "sequent.read-only.messenger-page";
    /// JSON: when, to which version, for whom and for which channel the user agreed.
    pub const MESSAGE_CONSENT: &str = "sequent.read-only.message-consent";
    /// The number for SMS, unless a setting names another attribute.
    pub const MOBILE_NUMBER: &str = "sequent.read-only.mobile-number";
    pub const ID_CARD_NUMBER: &str = "sequent.read-only.id-card-number";
    /// The elections that the user votes in.
    pub const AUTHORIZED_ELECTIONS: &str = "authorized-election-ids";

    /// Those that say how to reach somebody.
    pub const CONTACTS: [&str; 8] = [
        MESSAGE_CHANNEL,
        MESSAGE_NUMBER,
        WHATSAPP_NUMBER,
        VIBER_NUMBER,
        MESSENGER_ID,
        MESSENGER_PAGE,
        VERIFIED_CHANNELS,
        MESSAGE_CONSENT,
    ];
}

/// Fields of forms.
pub mod field {
    pub const OTP_CHANNEL: &str = "sequent.otp-channel";
    pub const WHATSAPP_NUMBER: &str = "sequent.whatsapp-number";
    pub const VIBER_NUMBER: &str = "sequent.viber-number";
    pub const MESSAGE_CONSENT: &str = "sequent.message-consent";
}

/// What a login remembers from one page to the next.
pub mod note {
    /// The channels that the form offered, by name, with commas between.
    pub const OFFERED_CHANNELS: &str = "sequent.offered-otp-channels";
    pub const VERIFIED_CHANNEL: &str = "sequent.verified-channel";
    pub const VERIFIED_MESSENGER_ID: &str = "sequent.verified-messenger-id";
    pub const VERIFIED_MESSENGER_PAGE: &str = "sequent.verified-messenger-page";
    pub const VERIFIED_DESTINATION: &str = "sequent.verified-destination";
    pub const VERIFIED_CONSENT: &str = "sequent.verified-consent";
    pub const CODE_CHANNEL: &str = "sequent.otp-code-channel";
    pub const CODE_DESTINATION: &str = "sequent.otp-code-destination";
    pub const CODE_ID: &str = "sequent.otp-code-id";
    pub const DELIVERY_STATE: &str = "sequent.otp-delivery-state";
    pub const MESSENGER_REFERENCE: &str = "sequent.messenger-reference";
    pub const MESSENGER_LINK: &str = "sequent.messenger-link";
    pub const MESSENGER_WORD: &str = "sequent.messenger-word";
    pub const MESSENGER_STATE: &str = "sequent.messenger-state";
    pub const MESSENGER_RECONNECT: &str = "sequent.messenger-reconnect";
    pub const RESET_CHANNEL: &str = "sequent.reset-channel";
    pub const CONTACT_CHANGE_STARTED: &str = "sequent.contact-change-started";
    pub const RESET_NUMBER_NOTE: &str = "sequent.reset-number-note";

    /// Those that no form may ever set: a field with such a name is left out.
    pub const OURS: [&str; 18] = [
        OFFERED_CHANNELS,
        VERIFIED_CHANNEL,
        VERIFIED_MESSENGER_ID,
        VERIFIED_MESSENGER_PAGE,
        VERIFIED_DESTINATION,
        VERIFIED_CONSENT,
        CODE_CHANNEL,
        CODE_DESTINATION,
        CODE_ID,
        DELIVERY_STATE,
        MESSENGER_REFERENCE,
        MESSENGER_LINK,
        MESSENGER_WORD,
        MESSENGER_STATE,
        MESSENGER_RECONNECT,
        RESET_CHANNEL,
        CONTACT_CHANGE_STARTED,
        RESET_NUMBER_NOTE,
    ];

    /// The code, and the millisecond since 1970 until which it counts.
    pub const CODE: &str = "code";
    pub const TTL: &str = "ttl";
    /// The user whom an enrollment found.
    pub const USER_ID: &str = "userId";
    pub const EMAIL: &str = "email";
    /// What a provider of SMS calls the code that it sent.
    pub const SMS_REFERENCE: &str = "SID_TWILIO";
}

/// Attributes of a realm.
pub mod realm {
    /// JSON: the channels of the election event, as the platform publishes them.
    pub const MESSAGING: &str = "sequent.messaging";
    pub const CONSENT_VERSION: &str = "sequent.message-consent-version";
    pub const SENDER_POLICY: &str = "sequent.message-sender-policy";
}

/// Settings of steps and actions that send something.
pub mod setting {
    pub const CODE_LENGTH: &str = "length";
    pub const CODE_TTL: &str = "ttl";
    pub const SENDER_ID: &str = "senderId";
    pub const TEL_USER_ATTRIBUTE: &str = "telUserAttribute";
    pub const MESSAGE_COURIER: &str = "messageCourierAttribute";
    pub const DEFERRED_USER: &str = "deferredUserAttribute";
    pub const ONE_TIME_LINK: &str = "one-time-link";
    pub const RESTORED_NOTES: &str = "otlRestoredAuthNotesAttribute";
    pub const RESEND_TIMER: &str = "resendCoudActivationTimer";
    pub const MAX_CODE_ATTEMPTS: &str = "max-code-attempts";
    pub const TEST_MODE: &str = "test-mode";
    pub const TEST_MODE_CODE: &str = "test-mode-code";
    pub const MAX_RECEIVER_REUSE: &str = "max-receiver-reuse";
    pub const VALID_COUNTRY_CODES: &str = "valid-country-codes";
}
