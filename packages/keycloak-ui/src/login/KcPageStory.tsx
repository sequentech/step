// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import type {DeepPartial} from "keycloakify/tools/DeepPartial"
import {createGetKcContextMock} from "keycloakify/login/KcContext"
import {kcEnvDefaults, themeNames} from "../kc.gen"
import {KEYCLOAK_MESSAGE_OTP} from "@sequentech/ui-test-kit/fixtures/keycloak"
import {
    CredentialFieldPosition,
    EAudioInstructionsPolicy,
    EVoterAccessibilitySettingsPolicy,
    LoginHintUsernamePolicy,
    LoginValidationPolicy,
    MessageCourier,
    RegistrationFormMode,
    type KcContext,
    type KcContextExtension,
    type KcContextExtensionPerPage,
} from "./KcContext"
import KcPage from "./KcPage"

// Synthetic values only: no real addresses, codes or credentials.
const kcContextExtension: KcContextExtension = {
    themeName: themeNames[0],
    properties: {...kcEnvDefaults, systemVersion: "0.0.0-preview", systemHash: "synthetic"},
    sequent: {
        loginValidationPolicy: LoginValidationPolicy.Browser,
        loginHintUsernamePolicy: LoginHintUsernamePolicy.Editable,
        voterAccessibilitySettingsPolicy: EVoterAccessibilitySettingsPolicy.DISABLED,
        audioInstructionsPolicy: EAudioInstructionsPolicy.DISABLED,
    },
}
const kcContextExtensionPerPage: KcContextExtensionPerPage = {
    "message-otp.login.ftl": {
        ...KEYCLOAK_MESSAGE_OTP,
        courier: MessageCourier.Email,
    },
    "scanovate-capture.ftl": {
        scanovate: {
            documentType: "driversLicense",
            attemptsLeft: 3,
            maxAttempts: 3,
            // Keycloak sends Scanovate's pages under /biometric/ with one-time
            // tokens; previews embed a blank page unless a story brings a fake.
            ocr: {url: "about:blank"},
            liveness: {url: "about:blank"},
        },
    },
    "scanovate-error.ftl": {
        error: "scanovateDocumentAuthenticationError",
        canRetry: true,
        code_id: "Q5KWeXSFuWKwRTRuA3R1FkF7",
        attemptsLeft: 2,
    },
    "scanovate-confirmation.ftl": {
        documentType: "driversLicense",
        storedAttributes: [
            {key: "firstName", value: "JUAN", type: "text"},
            {key: "middleName", value: "SANTOS", type: "text"},
            {key: "lastName", value: "DELA CRUZ", type: "text"},
            {key: "dateOfBirth", value: "1990-01-01", type: "date"},
            {key: "sequent.read-only.id-card-number", value: "N01-23-456789", type: "text"},
        ],
    },
    "register.ftl": {
        sequentRegistration: {
            formMode: RegistrationFormMode.Registration,
            credentialFieldPosition: CredentialFieldPosition.Last,
            hiddenAttributes: [],
            lockedAttributes: [],
        },
    },
    "enrollment-authenticator-app.ftl": {
        enrollmentAuthenticatorApp: {
            // A synthetic key, and an image that looks like a QR code but encodes nothing.
            secret: "JBSW Y3DP EHPK 3PXP JBSW Y3DP EHPK 3PXP",
            qrCode: "iVBORw0KGgoAAAANSUhEUgAAAB0AAAAdAQAAAAB+6FqiAAAAjElEQVR42mP4DwQMYOJA/QR5hvv+1+8zXPQxiWe4GPYFSPhfiWe47xp+n+FA9QV5hv/H5f8zvBDltWf4lPBanuHJvO//GZ4vTfvP8KPeUp7hjrFyPMPVT/fnM3zJ327PcPYlH1DHvzp7hgMhb/cz3K8xr2e4WJpvDzRZD2hHogHQ5NpuoKxfSD0D3BkA/qlJEjrFK10AAAAASUVORK5CYII=",
            account: "voter@example.org",
            issuer: "Synthetic Commission",
            digits: 6,
            period: 30,
            algorithm: "SHA1",
            applications: ["totpAppGoogleName", "totpAppMicrosoftAuthenticatorName"],
        },
    },
    "registration-finish.ftl": {},
    "registration-manual-finish.ftl": {
        enrollmentOutcome: {
            reason: "INSUFFICIENT_INFORMATION",
            mismatchedFields: [
                {name: "Middle name", value: "SANTOS"},
                {name: "Date of birth", value: null},
            ],
        },
    },
    "registration-rejected-finish.ftl": {
        enrollmentOutcome: {reason: "ALREADY_APPROVED", mismatchedFields: []},
    },
    "message-finish.ftl": {},
}

export const {getKcContextMock} = createGetKcContextMock({
    kcContextExtension,
    kcContextExtensionPerPage,
    overrides: {},
    overridesPerPage: {},
})

export function createKcPageStory<PageId extends KcContext["pageId"]>(params: {pageId: PageId}) {
    const {pageId} = params

    function KcPageStory(props: {
        locale?: "en" | "es"
        kcContext?: DeepPartial<Extract<KcContext, {pageId: PageId}>>
    }) {
        const kcContextMock = getKcContextMock({pageId, overrides: props.kcContext})
        if (props.locale && kcContextMock.locale) {
            kcContextMock.locale.currentLanguageTag = props.locale
        }
        return <KcPage kcContext={kcContextMock} />
    }

    return {KcPageStory}
}
