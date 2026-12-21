// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {useState} from "react"
import Box from "@mui/material/Box"
import Button from "@mui/material/Button"
import {getAuthenticatorAppCopy} from "../authenticatorApp/copy"
import {FieldError} from "../enrollment/ProfileFields"
import type {EnrollmentPageProps} from "../enrollment/pageProps"
import {ArrowIcon, AuthenticatorAppIcon} from "../icons"

// Signing in with the code from the authenticator app; with several apps, the voter picks one.
export default function LoginOtp(props: EnrollmentPageProps<"login-otp.ftl">) {
    const {kcContext, i18n, Template, doUseDefaultCss, classes} = props
    const {url, messagesPerField, message, otpLogin} = kcContext
    const copy = getAuthenticatorAppCopy(i18n.currentLanguage.languageTag)
    const credentials = otpLogin.userOtpCredentials
    const [credential, setCredential] = useState(
        () => otpLogin.selectedCredentialId ?? credentials[0]?.id
    )
    const [code, setCode] = useState("")
    const codeError = messagesPerField.existsError("totp")
    const pageError = !codeError && message?.type === "error"

    return (
        <Template
            kcContext={kcContext}
            i18n={i18n}
            doUseDefaultCss={doUseDefaultCss}
            classes={classes}
            symbol={<AuthenticatorAppIcon />}
            headerNode={copy.signInTitle}
            titleLang={copy.languageTag}
            displayMessage={!codeError}
            displayInfo={kcContext.auth?.showTryAnotherWayLink === true}
            infoNode={
                <form id="kc-select-try-another-way-form" action={url.loginAction} method="post">
                    <input type="hidden" name="tryAnotherWay" value="on" />
                    <Button
                        type="submit"
                        id="try-another-way"
                        variant="text"
                        lang={copy.languageTag}
                    >
                        {copy.tryAnotherWay}
                    </Button>
                </form>
            }
        >
            <Box
                component="form"
                id="kc-otp-login-form"
                className="auth-form"
                action={url.loginAction}
                method="post"
            >
                {credentials.length > 1 && (
                    <fieldset className="auth-credential-choice">
                        <legend className="auth-field-label" lang={copy.languageTag}>
                            {copy.credentialChoice}
                        </legend>
                        {credentials.map((option, index) => (
                            <label key={option.id} className="auth-channel-option">
                                <input
                                    type="radio"
                                    id={`kc-otp-credential-${index}`}
                                    name="selectedCredentialId"
                                    value={option.id}
                                    checked={credential === option.id}
                                    onChange={() => setCredential(option.id)}
                                />
                                <span>{option.userLabel}</span>
                            </label>
                        ))}
                    </fieldset>
                )}
                <p id="otp-instructions" className="auth-instructions" lang={copy.languageTag}>
                    {copy.signInInstruction}
                </p>
                <div>
                    <label htmlFor="otp" className="auth-field-label" lang={copy.languageTag}>
                        {copy.codeLabel}
                    </label>
                    <input
                        type="text"
                        id="otp"
                        name="otp"
                        className="auth-input"
                        autoComplete="one-time-code"
                        inputMode="numeric"
                        autoFocus
                        required
                        value={code}
                        onChange={(event) => setCode(event.target.value.replace(/\D/g, ""))}
                        aria-invalid={codeError || pageError || undefined}
                        aria-describedby={[
                            "otp-instructions",
                            codeError && "input-error-otp-code",
                            pageError && "kc-feedback",
                        ]
                            .filter(Boolean)
                            .join(" ")}
                    />
                    {codeError && (
                        <FieldError id="input-error-otp-code" html={messagesPerField.get("totp")} />
                    )}
                </div>
                <Box className="auth-actions">
                    <Button
                        id="kc-login"
                        name="login"
                        type="submit"
                        variant="contained"
                        fullWidth
                        className="auth-submit"
                        endIcon={<ArrowIcon />}
                    >
                        {i18n.msgStr("doSubmit")}
                    </Button>
                </Box>
            </Box>
        </Template>
    )
}
