// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {useMemo, useState} from "react"
import Box from "@mui/material/Box"
import Button from "@mui/material/Button"
import {ArrowIcon, UserIcon} from "../icons"
import {
    CredentialFieldPosition,
    MessageChannel,
    RegistrationFormMode,
    type SequentRegistration,
} from "../KcContext"
import ChannelChoice, {asksForChannel, useChannelChoice} from "../enrollment/ChannelChoice"
import {approvedConsentNotice, consentNoticeFor} from "../enrollment/consentPlacement"
import CredentialFields from "../enrollment/CredentialFields"
import {releaseHiddenRequired} from "../enrollment/requiredVisibility"
import type {EnrollmentPageProps} from "../enrollment/pageProps"
import ProfileFields, {useProfileForm, withRequired} from "../enrollment/ProfileFields"
import {credentialPlacement, visibleAttributes} from "../enrollment/profile"
import {EnrollmentStep, enrollmentFrame} from "../scanovate/text"

const KEYCLOAK_REGISTRATION: SequentRegistration = {
    credentialFieldPosition: CredentialFieldPosition.Last,
    hiddenAttributes: [],
    lockedAttributes: [],
}

// The form voters enroll with: the realm's User Profile and, when the flow
// asks for one, a password. The form that signs voters in (LOGIN mode), CAPTCHA
// and terms acceptance keep sequent-theme's register.ftl.
export default function Register(props: EnrollmentPageProps<"register.ftl">) {
    const {kcContext, i18n, Template, doUseDefaultCss, classes} = props
    const {url, realm, profile, passwordRequired, messagesPerField} = kcContext
    const registration = kcContext.sequentRegistration ?? KEYCLOAK_REGISTRATION
    const [submitting, setSubmitting] = useState(false)
    const attributes = useMemo(
        () =>
            visibleAttributes(
                Object.values(profile.attributesByName),
                registration.hiddenAttributes
            ),
        [profile.attributesByName, registration.hiddenAttributes]
    )
    const profileForm = useProfileForm({
        kcContext,
        i18n,
        attributes,
        locked: registration.lockedAttributes,
    })
    const choice = useChannelChoice(profileForm)
    // Codes by Email, or for the app, which confirms the address by Email, need the email.
    const form =
        choice.current?.channel === MessageChannel.Email
            ? withRequired(profileForm, "email")
            : profileForm
    const placement = credentialPlacement({
        attributes,
        emailAsUsername: realm.registrationEmailAsUsername,
        passwordRequired,
        position: registration.credentialFieldPosition,
    })
    // The channel choice follows the Post and the email fields, as "How we contact you" does in
    // the ticket's form; without either, it ends the form.
    const channelAnchor = !asksForChannel(kcContext)
        ? undefined
        : ([...attributes]
              .reverse()
              .find((attribute) =>
                  ["email", kcContext.messagingPostAttribute].includes(attribute.name)
              )?.name ?? null)
    // With an approved opt-in, Email's consent and its notice move to the end of the form, before
    // the submit button. The slot stays mounted for the page's life, whatever the channel, so the
    // consent only moves in and out of it and posts with this form either way.
    const emailConsentLabel = i18n.msgStr(
        "messaging.consent",
        kcContext.messagingOrganization ?? realm.displayName ?? "",
        i18n.msgStr("messageChannel.EMAIL")
    )
    const privacyNotice =
        channelAnchor === undefined
            ? undefined
            : approvedConsentNotice(kcContext, i18n.currentLanguage.languageTag)
    const consentNotice =
        channelAnchor === undefined
            ? undefined
            : consentNoticeFor(
                  kcContext,
                  i18n.currentLanguage.languageTag,
                  MessageChannel.Email,
                  emailConsentLabel
              )
    const [consentSlot, setConsentSlot] = useState<HTMLDivElement | null>(null)
    const channelChoice = channelAnchor !== undefined && (
        <ChannelChoice
            form={form}
            choice={choice}
            consentSlot={consentNotice === undefined ? null : consentSlot}
            freshConsentAfterChannelChange={consentNotice !== undefined}
        />
    )
    // Keycloak's own registration form asks for the password once and is no step of an enrollment.
    const enrolling = registration.formMode === RegistrationFormMode.Registration
    const credentials = passwordRequired && (
        <CredentialFields
            kcContext={kcContext}
            i18n={i18n}
            source={placement.source}
            creating={enrolling}
            autoFocus={placement.first}
        />
    )

    return (
        <Template
            kcContext={kcContext}
            i18n={i18n}
            doUseDefaultCss={doUseDefaultCss}
            classes={classes}
            {...(enrolling && kcContext.themeName === "sequent-ui-voting"
                ? enrollmentFrame(kcContext, i18n, EnrollmentStep.Details)
                : {})}
            symbol={<UserIcon />}
            headerNode={i18n.msgStr("registerTitle")}
            titleLang={i18n.currentLanguage.languageTag}
            displayMessage={messagesPerField.exists("global")}
            displayInfo={enrolling}
            infoNode={<a href={url.loginUrl}>{i18n.msg("backToLogin")}</a>}
        >
            <Box
                component="form"
                id="kc-register-form"
                className="auth-form"
                action={url.registrationAction}
                method="post"
                onSubmit={() => setSubmitting(true)}
            >
                <p className="auth-required-note">
                    <span aria-hidden="true">* </span>
                    {i18n.msgStr("requiredFields")}
                </p>
                {placement.first && credentials}
                <ProfileFields
                    form={form}
                    afterField={(attribute) => (
                        <>
                            {attribute.name === channelAnchor && channelChoice}
                            {!placement.first && attribute.name === placement.anchor && credentials}
                        </>
                    )}
                />
                {channelAnchor === null && channelChoice}
                {privacyNotice !== undefined && (
                    <div>
                        <p
                            id="message-consent-notice"
                            className="auth-helper"
                            lang={privacyNotice.lang}
                        >
                            {privacyNotice.text}
                        </p>
                        {consentNotice !== undefined && (
                            <div id="messaging-consent-before-submit" ref={setConsentSlot} />
                        )}
                    </div>
                )}
                <div id="kc-form-buttons" className="auth-actions">
                    <Button
                        type="submit"
                        variant="contained"
                        fullWidth
                        className="auth-submit"
                        endIcon={<ArrowIcon />}
                        disabled={submitting}
                        // Before the browser validates: it must never refuse the form over a
                        // required field the voter can't see.
                        onClick={(event) => releaseHiddenRequired(event.currentTarget.form)}
                    >
                        {i18n.msgStr("doRegister")}
                    </Button>
                </div>
            </Box>
        </Template>
    )
}
