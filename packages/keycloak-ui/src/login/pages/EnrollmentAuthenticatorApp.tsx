// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {useEffect, useState} from "react"
import Box from "@mui/material/Box"
import Button from "@mui/material/Button"
import {getAuthenticatorAppCopy} from "../authenticatorApp/copy"
import {FieldError} from "../enrollment/ProfileFields"
import type {EnrollmentPageProps} from "../enrollment/pageProps"
import {ArrowIcon, AuthenticatorAppIcon, CopyIcon} from "../icons"

// Keycloak draws the QR code as a base64 PNG; anything else is not drawn.
const QR_IMAGE = /^[A-Za-z0-9+/]+={0,2}$/

enum CopyState {
    Idle = "IDLE",
    Copied = "COPIED",
    Failed = "FAILED",
}

// Re-enables the confirm button if the post never navigates away, so the voter is not stuck.
export const SUBMIT_RETRY_MS = 12_000

const canCopy = () =>
    typeof navigator !== "undefined" && typeof navigator.clipboard?.writeText === "function"

/**
 * The second factor's set-up, after the voter confirmed the email: install an app, add the
 * account by its QR code or its key, and enter the app's first code.
 */
export default function EnrollmentAuthenticatorApp(
    props: EnrollmentPageProps<"enrollment-authenticator-app.ftl">
) {
    const {kcContext, i18n, Template, doUseDefaultCss, classes} = props
    const {url, messagesPerField, message, enrollmentAuthenticatorApp: setup} = kcContext
    const {msgStr, advancedMsgStr} = i18n
    const copy = getAuthenticatorAppCopy(i18n.currentLanguage.languageTag)
    const digits = Number(setup.digits)
    const [code, setCode] = useState("")
    const [copyState, setCopyState] = useState(CopyState.Idle)
    // One code, one post: a second click would be refused as already approved.
    const [submitting, setSubmitting] = useState(false)
    useEffect(() => {
        if (!submitting) return
        const timer = setTimeout(() => setSubmitting(false), SUBMIT_RETRY_MS)
        return () => clearTimeout(timer)
    }, [submitting])
    const codeError = messagesPerField.existsError("totp")
    const pageError = !codeError && message?.type === "error"
    const copyKey = async () => {
        try {
            await navigator.clipboard.writeText(setup.secret.replace(/\s/g, ""))
            setCopyState(CopyState.Copied)
        } catch {
            setCopyState(CopyState.Failed)
        }
    }
    const details: [string, string][] = [
        [copy.accountLabel, setup.account],
        [msgStr("loginTotpType"), msgStr("loginTotp.totp")],
        [msgStr("loginTotpAlgorithm"), setup.algorithm],
        [msgStr("loginTotpDigits"), String(digits)],
        [msgStr("loginTotpInterval"), copy.seconds(Number(setup.period))],
    ]

    return (
        <Template
            kcContext={kcContext}
            i18n={i18n}
            doUseDefaultCss={doUseDefaultCss}
            classes={classes}
            symbol={<AuthenticatorAppIcon />}
            headerNode={copy.setupTitle}
            titleLang={copy.languageTag}
            displayMessage={!codeError}
        >
            <p className="auth-lead" lang={copy.languageTag}>
                {copy.setupLead}
            </p>
            <Box
                component="form"
                id="kc-totp-settings-form"
                className="auth-form"
                action={url.loginAction}
                method="post"
                onSubmit={(event) => {
                    if (submitting) event.preventDefault()
                    else setSubmitting(true)
                }}
            >
                <ol id="authenticator-app-steps" className="auth-app-steps">
                    <li>
                        <span lang={copy.languageTag}>{copy.installStep}</span>
                        <ul className="auth-app-names">
                            {setup.applications.map((application) => (
                                <li key={application}>{advancedMsgStr(application)}</li>
                            ))}
                        </ul>
                    </li>
                    <li>
                        <span lang={copy.languageTag}>{copy.scanStep}</span>
                        {QR_IMAGE.test(setup.qrCode) && (
                            <div className="auth-messenger-qr auth-app-qr">
                                <img
                                    id="authenticator-app-qr"
                                    src={`data:image/png;base64,${setup.qrCode}`}
                                    width={180}
                                    height={180}
                                    alt={copy.qrAlt}
                                    lang={copy.languageTag}
                                />
                            </div>
                        )}
                        <div className="auth-reference auth-app-key">
                            <span lang={copy.languageTag}>{copy.manualIntro}</span>
                            <dl className="auth-summary">
                                <div>
                                    <dt lang={copy.languageTag}>{copy.keyLabel}</dt>
                                    <dd>
                                        <code id="authenticator-app-key">{setup.secret}</code>
                                    </dd>
                                </div>
                                {details.map(([term, value]) => (
                                    <div key={term}>
                                        <dt>{term}</dt>
                                        <dd>{value}</dd>
                                    </div>
                                ))}
                            </dl>
                            {canCopy() && (
                                <div className="auth-reference-actions">
                                    <button
                                        type="button"
                                        id="authenticator-app-copy-key"
                                        onClick={() => void copyKey()}
                                        lang={copy.languageTag}
                                    >
                                        <CopyIcon />
                                        {copy.copyKey}
                                    </button>
                                    <span role="status" lang={copy.languageTag}>
                                        {copyState === CopyState.Copied
                                            ? copy.keyCopied
                                            : copyState === CopyState.Failed
                                              ? copy.copyFailed
                                              : null}
                                    </span>
                                </div>
                            )}
                        </div>
                    </li>
                    <li>
                        <span id="authenticator-app-code-step" lang={copy.languageTag}>
                            {copy.codeStep(digits)}
                        </span>
                        <label htmlFor="totp" className="auth-field-label" lang={copy.languageTag}>
                            {copy.codeLabel}
                        </label>
                        <input
                            type="text"
                            id="totp"
                            name="totp"
                            className="auth-input"
                            autoComplete="one-time-code"
                            inputMode="numeric"
                            pattern={`[0-9]{${digits}}`}
                            maxLength={digits}
                            required
                            value={code}
                            onChange={(event) =>
                                setCode(event.target.value.replace(/\D/g, "").slice(0, digits))
                            }
                            aria-invalid={codeError || pageError || undefined}
                            aria-describedby={[
                                "authenticator-app-code-step",
                                codeError && "input-error-otp-code",
                                pageError && "kc-feedback",
                            ]
                                .filter(Boolean)
                                .join(" ")}
                        />
                        {codeError && (
                            <FieldError
                                id="input-error-otp-code"
                                html={messagesPerField.get("totp")}
                            />
                        )}
                    </li>
                </ol>
                <Box className="auth-actions">
                    <Button
                        id="authenticator-app-submit"
                        type="submit"
                        variant="contained"
                        fullWidth
                        className="auth-submit"
                        endIcon={<ArrowIcon />}
                        disabled={submitting}
                    >
                        {msgStr("doSubmit")}
                    </Button>
                </Box>
            </Box>
        </Template>
    )
}
