// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {Suspense, lazy} from "react"
import type {ClassKey} from "keycloakify/login"
import DefaultPage from "keycloakify/login/DefaultPage"
import DefaultTemplate from "keycloakify/login/Template"
import type {KcContext} from "./KcContext"
import {useI18n} from "./i18n"
import {useStableMessages} from "./stableMessages"
import Template from "./Template"

const Login = lazy(() => import("./pages/Login"))
const LoginUsername = lazy(() => import("./pages/LoginUsername"))
const MessageOtpLogin = lazy(() => import("./pages/MessageOtpLogin"))
const ScanovateCapture = lazy(() => import("./pages/ScanovateCapture"))
const ScanovateError = lazy(() => import("./pages/ScanovateError"))
const ScanovateConfirmation = lazy(() => import("./pages/ScanovateConfirmation"))
const Register = lazy(() => import("./pages/Register"))
const EnrollmentFinish = lazy(() => import("./pages/EnrollmentFinish"))
const EnrollmentAuthenticatorApp = lazy(() => import("./pages/EnrollmentAuthenticatorApp"))
const LoginOtp = lazy(() => import("./pages/LoginOtp"))
const UserProfileFormFields = lazy(() => import("keycloakify/login/UserProfileFormFields"))

const classes = {} satisfies {[key in ClassKey]?: string}

export default function KcPage(props: {kcContext: KcContext}) {
    const {kcContext} = props
    const i18n = useStableMessages(useI18n({kcContext}).i18n)

    return (
        <Suspense>
            {(() => {
                switch (kcContext.pageId) {
                    case "login.ftl":
                        return (
                            <Login
                                kcContext={kcContext}
                                i18n={i18n}
                                Template={Template}
                                doUseDefaultCss={false}
                                classes={classes}
                            />
                        )
                    case "login-username.ftl":
                        return (
                            <LoginUsername
                                kcContext={kcContext}
                                i18n={i18n}
                                Template={Template}
                                doUseDefaultCss={false}
                                classes={classes}
                            />
                        )
                    case "message-otp.login.ftl":
                        return (
                            <MessageOtpLogin
                                kcContext={kcContext}
                                i18n={i18n}
                                Template={Template}
                                doUseDefaultCss={false}
                                classes={classes}
                            />
                        )
                    case "scanovate-capture.ftl":
                        return (
                            <ScanovateCapture
                                kcContext={kcContext}
                                i18n={i18n}
                                Template={Template}
                                doUseDefaultCss={false}
                                classes={classes}
                            />
                        )
                    case "scanovate-error.ftl":
                        return (
                            <ScanovateError
                                kcContext={kcContext}
                                i18n={i18n}
                                Template={Template}
                                doUseDefaultCss={false}
                                classes={classes}
                            />
                        )
                    case "scanovate-confirmation.ftl":
                        return (
                            <ScanovateConfirmation
                                kcContext={kcContext}
                                i18n={i18n}
                                Template={Template}
                                doUseDefaultCss={false}
                                classes={classes}
                            />
                        )
                    case "register.ftl":
                        return (
                            <Register
                                kcContext={kcContext}
                                i18n={i18n}
                                Template={Template}
                                doUseDefaultCss={false}
                                classes={classes}
                            />
                        )
                    case "enrollment-authenticator-app.ftl":
                        return (
                            <EnrollmentAuthenticatorApp
                                kcContext={kcContext}
                                i18n={i18n}
                                Template={Template}
                                doUseDefaultCss={false}
                                classes={classes}
                            />
                        )
                    case "login-otp.ftl":
                        return (
                            <LoginOtp
                                kcContext={kcContext}
                                i18n={i18n}
                                Template={Template}
                                doUseDefaultCss={false}
                                classes={classes}
                            />
                        )
                    case "registration-finish.ftl":
                    case "registration-manual-finish.ftl":
                    case "registration-rejected-finish.ftl":
                    case "message-finish.ftl":
                        return (
                            <EnrollmentFinish
                                kcContext={kcContext}
                                i18n={i18n}
                                Template={Template}
                                doUseDefaultCss={false}
                                classes={classes}
                            />
                        )
                    // Synthetic fallback; mounted themes inherit unported FreeMarker pages.
                    // Intended for the contact change (message-otp.enter-app-contact.ftl and
                    // message-otp.enter-otp.ftl): the voter sees the FreeMarker pages, and their
                    // resetAppOtp.* texts come from the server bundles through context.ftl.
                    default:
                        return (
                            <DefaultPage
                                kcContext={kcContext}
                                i18n={i18n}
                                classes={classes}
                                Template={DefaultTemplate}
                                doUseDefaultCss={true}
                                UserProfileFormFields={UserProfileFormFields}
                                doMakeUserConfirmPassword={true}
                            />
                        )
                }
            })()}
        </Suspense>
    )
}
