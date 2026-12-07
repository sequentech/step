// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import type {ExtendKcContext} from "keycloakify/login"
import type {KcEnvName, ThemeName} from "../kc.gen"
import {
    EAudioInstructionsPolicy,
    EVoterAccessibilitySettingsPolicy,
} from "../../../ui-core/src/types/ElectionEventPresentation"

export {EAudioInstructionsPolicy, EVoterAccessibilitySettingsPolicy}

export enum MessageCourier {
    Sms = "SMS",
    Email = "EMAIL",
    Both = "BOTH",
    None = "NONE",
    Chosen = "CHOSEN",
}

export enum MessageChannel {
    Email = "EMAIL",
    Sms = "SMS",
    WhatsApp = "WHATSAPP",
    Viber = "VIBER",
    Messenger = "MESSENGER",
}

// The ticket's order for every list of channels: WhatsApp, Viber, Messenger, SMS, Email.
export const CHANNEL_ORDER: readonly MessageChannel[] = [
    MessageChannel.WhatsApp,
    MessageChannel.Viber,
    MessageChannel.Messenger,
    MessageChannel.Sms,
    MessageChannel.Email,
]

/** The known channels of a list, once each, in the ticket's order. */
export function inChannelOrder(channels: readonly string[] | undefined): MessageChannel[] {
    const given = new Set(channels ?? [])
    return CHANNEL_ORDER.filter((channel) => given.has(channel))
}

export enum DeliveryState {
    Queued = "QUEUED",
    Accepted = "ACCEPTED",
    Delivered = "DELIVERED",
    Failed = "FAILED",
    Unknown = "UNKNOWN",
}

export enum MessengerLinkState {
    Pending = "PENDING",
    CodeSent = "CODE_SENT",
    Confirmed = "CONFIRMED",
    Expired = "EXPIRED",
    Replaced = "REPLACED",
}

// What the code page may say about where the code went. A password reset is NEUTRAL: it never
// tells whether the account exists, so it names no channel or contact.
export enum CodeDisclosure {
    Named = "NAMED",
    Neutral = "NEUTRAL",
}

export enum LoginValidationPolicy {
    Browser = "BROWSER",
    ServerOnly = "SERVER_ONLY",
}

export enum LoginHintUsernamePolicy {
    Editable = "EDITABLE",
    ReadOnly = "READ_ONLY",
}

export type KcContextExtension = {
    themeName: ThemeName
    properties: Record<KcEnvName, string> & {
        systemVersion?: string
        systemHash?: string
    }
    sequent: {
        loginValidationPolicy: LoginValidationPolicy
        loginHintUsernamePolicy: LoginHintUsernamePolicy
        voterAccessibilitySettingsPolicy: EVoterAccessibilitySettingsPolicy
        audioInstructionsPolicy: EAudioInstructionsPolicy
        // The realm's loginCustomCss localization text, which the FreeMarker login themes inject too.
        loginCustomCss?: string
    }
}

// A Scanovate page to embed: the OCR document scan or Liveness Plus.
export type ScanovateService = {
    // Complete URL of the Scanovate page to embed, with its one-time token and case id.
    url: string
}

// Where the page uploads the photo of the voter holding their document.
export type ScanovateUpload = {
    // Root-relative URL of the upload endpoint.
    url: string
    // One-time token of the page, sent in the X-Capture-Token header.
    token: string
}

export type ScanovateCaptureSettings = {
    documentType: string
    attemptsLeft: number
    maxAttempts: number
    ocr: ScanovateService
    liveness: ScanovateService
    // The camera the document scan starts with on a phone or tablet: the
    // authenticator's document-camera setting. Absent from an authenticator
    // that predates it, which is the rear camera.
    documentCamera?: "rear" | "front"
    // Present when the authenticator's holding-photo policy asks for the photo.
    holding?: ScanovateHolding
}

// The photo of the voter holding their document: where it goes, and how long
// the voter holds still before the page takes it.
export type ScanovateHolding = ScanovateUpload & {
    seconds: number
    // Where the page asks whether the face check passed, with the Liveness Plus
    // token of its page, before the photo. Absent from an older authenticator.
    livenessResult?: ScanovateUpload
}

export type ScanovateStoredAttribute = {
    key: string
    value: string
    type: string
}

// How the deferred registration form is used. Keycloak's own registration
// form sends none.
export enum RegistrationFormMode {
    Registration = "REGISTRATION",
    Login = "LOGIN",
}

// The realm's credential-field-position attribute.
export enum CredentialFieldPosition {
    First = "FIRST",
    Last = "LAST",
}

export type SequentRegistration = {
    formMode?: RegistrationFormMode
    credentialFieldPosition: CredentialFieldPosition
    // Profile attributes the authenticator leaves out of the form.
    hiddenAttributes: string[]
    // Attributes prefilled from a read-only login hint: sent, but not editable.
    lockedAttributes: string[]
}

export type EnrollmentMismatch = {
    name: string
    // The voter left it empty.
    value: string | null
}

// Why an enrollment wasn't approved automatically.
export type EnrollmentOutcome = {
    reason?: string
    mismatchedFields: EnrollmentMismatch[]
}

type EnrollmentFinish = {
    enrollmentOutcome?: EnrollmentOutcome
    // Where the result of the enrollment goes: the verified channel and its masked contact.
    noticeChannel?: MessageChannel
    noticeAddress?: string
    // The application's reference for support: 8 capital letters and digits, "XXXX-XXXX".
    supportReference?: string
}

// What the messaging consent covers, as whoever approved its placement declares it.
export enum MessagingConsentScope {
    Transactional = "TRANSACTIONAL",
}

/**
 * An explicit opt-in to show the Email channel's messaging consent, with its separate notice,
 * just before the submit button instead of under the channel choice. deferred-registration-user-
 * creation sends it (context.ftl bridges its messagingConsentPlacementJson) only when its
 * messaging-consent-placement is BEFORE_SUBMIT, the form has no terms of service, and the realm's
 * sequent.message-consent-placement holds approved text for the current consent version. Without
 * it (or with any part missing or wrong) the consent stays in place.
 */
export type MessagingConsentPlacement = {
    // Only the literal true moves the consent.
    beforeSubmit: true
    scope: MessagingConsentScope.Transactional
    // The consent version the notice was approved for; it must be messagingConsentVersion.
    consentVersion: string
    // The approved notice, by language tag, exactly as shown. A language without one keeps the
    // consent in place.
    notice: Record<string, string>
    // Approved, enrollment-only transactional checkbox wording by language tag.
    consentLabel: Record<string, string>
}

// How a voter proves who they are at each sign-in, as voter-enrollment reads the choice.
export enum SecondFactor {
    // A code sent to the chosen channel.
    MessageCode = "MESSAGE_CODE",
    // A code from an authenticator app; the code that confirms the address goes to Email.
    AuthenticatorApp = "AUTHENTICATOR_APP",
}

// The channel choice of the enrollment form, when the flow asks for one.
export type MessagingChoice = {
    // The channels of the submitted Post (every restricted election's common channels before one
    // is chosen).
    messagingChannels?: MessageChannel[]
    // Each Post's channels, by the option value of the Post attribute, so the list follows the
    // Post the voter picks.
    messagingChannelsByPost?: Record<string, MessageChannel[]>
    // The profile attribute that names the voter's Post.
    messagingPostAttribute?: string
    messagingOrganization?: string
    messagingConsentVersion?: string
    // The Facebook Page's name, when the Post offers Messenger.
    messagingPage?: string
    // What the voter submitted in these fields, when the form comes back with errors
    // (context.ftl's bridge of register.formData).
    messagingFormData?: Record<string, string | undefined>
    messagingConsentPlacement?: MessagingConsentPlacement
    // The second factors the flow offers, sent with the channels.
    messagingSecondFactors?: SecondFactor[]
}

// What an authenticator app needs to add the voter's account: time-based codes from a shared key.
export type AuthenticatorAppSetup = {
    // The key in Base32, in groups for reading: "ABCD EFGH ...".
    secret: string
    // The QR code as a base64 PNG, without the data: prefix.
    qrCode: string
    // The account name the app shows: the voter's email.
    account: string
    issuer: string
    digits: number
    // Seconds each code lasts.
    period: number
    algorithm: string
    // Message keys of the apps to suggest, such as totpAppGoogleName.
    applications: string[]
}

// context.ftl serializes the authenticator's Java enum as its wire value.
export type KcContextExtensionPerPage = {
    "message-otp.login.ftl": {
        // Absent on a NEUTRAL page.
        address?: string
        courier?: MessageCourier
        // Absent means NAMED.
        codeDisclosure?: CodeDisclosure
        isOtl: boolean
        codeJustSent?: boolean
        // A send was attempted now, delivered or not: the resend countdown starts.
        resendTimerStarted?: boolean
        // Seconds until a resend is allowed, when the page is shown without a send.
        resendSecondsLeft?: number
        resendTimer?: string
        ttl?: string
        codeLength?: string
        // Only with the CHOSEN courier: the voter's one channel. There is no other way: the
        // voter changes the channel through the contact-change required action.
        channel?: MessageChannel
        deliveryState?: DeliveryState
        senderLabel?: string
        // The realm's limit of wrong codes was reached: the authentication session is finished,
        // only starting again helps, and a resend never resets the count.
        attemptsExhausted?: boolean
        // A NEUTRAL page whose event offers Messenger for codes: how to connect it, shown for any
        // account (its link binds to nothing for one that doesn't use Messenger).
        messengerConnect?: boolean
        // Who sends the codes, for the Messenger explanation.
        messagingOrganization?: string
        messengerPage?: string
        // The m.me link with the one-time reference, and the same link as a QR image (a data URI)
        // drawn by Keycloak.
        messengerLink?: string
        messengerQr?: string
        messengerState?: MessengerLinkState
        // The event's Messenger Page changed since the voter connected: this sign-in connects
        // Messenger again, and the page says why.
        messengerReconnect?: boolean
        // With the code progress policy, which of the flow's codes this is, from 1.
        codeRequest?: number
        codeRequests?: number
        // The flow has a previous step to go back to.
        stepBack?: boolean
    }
    "scanovate-capture.ftl": {
        scanovate: ScanovateCaptureSettings
        stepBack?: boolean
        // The client's base URL, for the public enrollment link of the iPad notice.
        clientBaseUrl?: string
    }
    "scanovate-error.ftl": {
        error: string
        canRetry: boolean
        code_id: string
        attemptsLeft?: number
        stepBack?: boolean
        clientBaseUrl?: string
    }
    "scanovate-confirmation.ftl": {
        storedAttributes: ScanovateStoredAttribute[]
        documentType?: string
        // Keys of attributes read with less certainty: the voter must check them (viz-ocr tier B).
        reviewAttributes?: string[]
        // Keys of attributes the document shows it doesn't have, such as no middle name.
        noneAttributes?: string[]
    }
    "register.ftl": {
        // Absent on pages rendered without context.ftl's bridge.
        sequentRegistration?: SequentRegistration
    } & MessagingChoice
    "enrollment-authenticator-app.ftl": {
        enrollmentAuthenticatorApp: AuthenticatorAppSetup
    }
    "registration-finish.ftl": EnrollmentFinish
    "registration-manual-finish.ftl": EnrollmentFinish
    "registration-rejected-finish.ftl": EnrollmentFinish
    "message-finish.ftl": EnrollmentFinish
}

export type KcContext = ExtendKcContext<KcContextExtension, KcContextExtensionPerPage>
