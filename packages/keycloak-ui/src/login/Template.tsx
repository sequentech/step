// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {useEffect, useLayoutEffect, useRef, type ReactNode} from "react"
import {kcSanitize} from "keycloakify/lib/kcSanitize"
import type {TemplateProps} from "keycloakify/login/TemplateProps"
import Alert, {type AlertColor} from "@mui/material/Alert"
import Box from "@mui/material/Box"
import Button from "@mui/material/Button"
import CssBaseline from "@mui/material/CssBaseline"
import Paper from "@mui/material/Paper"
import Typography from "@mui/material/Typography"
import {ThemeProvider} from "@mui/material/styles"
import logo from "./assets/sequent-white.svg"
import {BackIcon, GlobeIcon, MessageIcon, ShieldIcon} from "./icons"
import {authTheme} from "./theme"
import {getAuthCopy} from "./authCopy"
import {buildDetail} from "./buildDetail"
import {watchBrandReach} from "./fullscreenBrand"
import {messageLanguage, type I18n} from "./i18n"
import {EVoterAccessibilitySettingsPolicy, type KcContext} from "./KcContext"
import {AccessibilitySettings} from "./accessibility/AccessibilitySettings"
import {AudioInstructions} from "./accessibility/AudioInstructions"
import {getAccessibilityCopy, isInstructionsPage} from "./accessibility/copy"
import {sameMessage, useLoginTimeout} from "./loginTimeout"
import "./auth.css"

const MESSAGE_SEVERITY: Record<string, AlertColor> = {
    success: "success",
    warning: "warning",
    error: "error",
    info: "info",
}

export enum TemplateLayout {
    Card = "CARD",
    // Desktop capture: the page brings its own panel.
    Wide = "WIDE",
    // Camera capture: the camera takes the whole window, under a small mark of whose page it is.
    Fullscreen = "FULLSCREEN",
}

export enum SymbolTone {
    Default = "DEFAULT",
    Warning = "WARNING",
}

export type TemplateLabel = {text: string; lang: string}

// Back to the previous step: a form the page's authenticator answers, or a link.
export type TemplateBack = {label: TemplateLabel} & (
    | {action: string; fields: Record<string, string>}
    | {href: string}
)

export type TemplateExtras = {
    layout?: TemplateLayout
    symbol?: ReactNode
    symbolTone?: SymbolTone
    eyebrow?: TemplateLabel
    titleLang?: string
    progress?: {step: number; total: number; label: TemplateLabel}
    back?: TemplateBack
}

export type SequentTemplateProps = TemplateProps<KcContext, I18n> & TemplateExtras

export default function Template(props: SequentTemplateProps) {
    const {
        layout = TemplateLayout.Card,
        symbol,
        symbolTone = SymbolTone.Default,
        eyebrow,
        titleLang,
        progress,
        back,
        displayInfo = false,
        displayMessage = true,
        headerNode,
        infoNode = null,
        documentTitle,
        kcContext,
        i18n,
        children,
    } = props
    const {msgStr, currentLanguage, enabledLanguages} = i18n
    const {realm, message, isAppInitiatedAction, properties, url} = kcContext
    const restartedByTimeout = useLoginTimeout(url.ssoLoginInOtherTabsUrl, url.loginAction)
    const systemVersion = buildDetail(properties.systemVersion)
    const systemHash = buildDetail(properties.systemHash)
    const voting = kcContext.themeName === "sequent-ui-voting"
    // A product name, the same in every language.
    const architect = kcContext.themeName === "sequent-ui-architect"
    // Keycloakify derives direction from the language when older contexts do
    // not include locale.rtl; preserve that resolved value.
    const direction =
        (kcContext.locale?.rtl ?? document.documentElement.dir === "rtl") ? "rtl" : "ltr"
    const copy = getAuthCopy(currentLanguage.languageTag)
    const accessibilityCopy = getAccessibilityCopy(currentLanguage.languageTag)
    // Rendered after the theme's stylesheet, so the realm's rules win at equal specificity.
    const customCss = kcContext.sequent.loginCustomCss && (
        <style id="login-custom-css">{kcContext.sequent.loginCustomCss}</style>
    )

    useEffect(() => {
        document.title = documentTitle ?? msgStr("loginTitle", realm.displayName || realm.name)
    }, [documentTitle, msgStr, realm.displayName, realm.name])

    // The fullscreen layout lays the camera's controls out clear of the mark, as it is drawn.
    const fullscreenRef = useRef<HTMLDivElement | null>(null)
    const brandRef = useRef<HTMLDivElement | null>(null)
    useLayoutEffect(() => {
        if (fullscreenRef.current === null || brandRef.current === null) return
        return watchBrandReach(brandRef.current, fullscreenRef.current)
    }, [layout])

    useEffect(() => {
        const previousLang = document.documentElement.lang
        const previousDir = document.documentElement.dir
        document.documentElement.lang = currentLanguage.languageTag
        document.documentElement.dir = direction
        return () => {
            document.documentElement.lang = previousLang
            document.documentElement.dir = previousDir
        }
    }, [currentLanguage.languageTag, direction])

    const showMessage =
        displayMessage &&
        message !== undefined &&
        (message.type !== "warning" || !isAppInitiatedAction) &&
        !(restartedByTimeout && sameMessage(message.summary, msgStr("loginTimeout")))

    const feedback = showMessage && (
        <Alert
            id="kc-feedback"
            className="auth-feedback"
            severity={MESSAGE_SEVERITY[message.type]}
            role={message.type === "error" ? "alert" : "status"}
        >
            <span
                dangerouslySetInnerHTML={{
                    __html: kcSanitize(message.summary),
                }}
            />
        </Alert>
    )

    if (layout === TemplateLayout.Fullscreen) {
        return (
            <ThemeProvider theme={authTheme}>
                <CssBaseline />
                <Box
                    ref={fullscreenRef}
                    className="sequent-auth"
                    lang={currentLanguage.languageTag}
                    dir={direction}
                >
                    {customCss}
                    <Box
                        component="main"
                        className="auth-fullscreen"
                        aria-labelledby="kc-page-title"
                    >
                        {children}
                        {/* Whose page this is, over the camera: realms restyle it as the header. */}
                        <Box ref={brandRef} className="auth-fullscreen-brand">
                            <img src={logo} alt="Sequent" width={106} height={20} />
                            <span className="auth-fullscreen-brand-context" lang={copy.languageTag}>
                                {/* In a box of its own, so that a realm that hides the text and
                                    lays the mark out as a grid gets no empty row for it. */}
                                <span>{voting ? copy.votingPortal : copy.adminPortal}</span>
                            </span>
                        </Box>
                    </Box>
                </Box>
            </ThemeProvider>
        )
    }

    return (
        <ThemeProvider theme={authTheme}>
            <CssBaseline />
            <Box className="sequent-auth" lang={currentLanguage.languageTag} dir={direction}>
                {customCss}
                <Box
                    className={
                        layout === TemplateLayout.Wide ? "auth-layout auth-wide" : "auth-layout"
                    }
                >
                    <Box component="header" className="auth-header">
                        <Box className="auth-brand">
                            <img src={logo} alt="Sequent" width={170} height={32} />
                            {architect ? (
                                <span className="auth-brand-context" lang="en">
                                    Election Architect
                                </span>
                            ) : (
                                <span className="auth-brand-context" lang={copy.languageTag}>
                                    {voting ? copy.votingPortal : copy.adminPortal}
                                </span>
                            )}
                        </Box>
                        <Box className="auth-header-tools">
                            {(systemVersion || systemHash) && (
                                <dl className="auth-build">
                                    {systemVersion && (
                                        <div>
                                            <dt
                                                lang={messageLanguage(
                                                    kcContext,
                                                    i18n,
                                                    "system.version"
                                                )}
                                            >
                                                {msgStr("system.version")}
                                            </dt>
                                            <dd dir="ltr">{systemVersion}</dd>
                                        </div>
                                    )}
                                    {systemHash && (
                                        <div>
                                            <dt
                                                lang={messageLanguage(
                                                    kcContext,
                                                    i18n,
                                                    "system.hash"
                                                )}
                                            >
                                                {msgStr("system.hash")}
                                            </dt>
                                            <dd dir="ltr">{systemHash}</dd>
                                        </div>
                                    )}
                                </dl>
                            )}
                            {kcContext.sequent.voterAccessibilitySettingsPolicy ===
                                EVoterAccessibilitySettingsPolicy.ENABLED && (
                                <AccessibilitySettings copy={accessibilityCopy} />
                            )}
                            {enabledLanguages.length > 1 && (
                                <LanguageSelect
                                    label={msgStr("languages")}
                                    current={currentLanguage.languageTag}
                                    languages={enabledLanguages}
                                />
                            )}
                        </Box>
                    </Box>
                    <Box component="main" aria-labelledby="kc-page-title">
                        {layout === TemplateLayout.Card ? (
                            <Paper className="auth-card" elevation={0}>
                                {back && <BackControl back={back} />}
                                {progress && (
                                    <Box
                                        className="auth-progress"
                                        role="progressbar"
                                        aria-label={progress.label.text}
                                        lang={progress.label.lang}
                                        aria-valuemin={1}
                                        aria-valuemax={progress.total}
                                        aria-valuenow={Math.min(progress.step, progress.total)}
                                        aria-valuetext={eyebrow?.text}
                                    >
                                        {Array.from({length: progress.total}, (_, index) => (
                                            <span
                                                key={index}
                                                className={
                                                    index + 1 < progress.step
                                                        ? "done"
                                                        : index + 1 === progress.step
                                                          ? "current"
                                                          : undefined
                                                }
                                            />
                                        ))}
                                    </Box>
                                )}
                                <Box
                                    className={
                                        symbolTone === SymbolTone.Warning
                                            ? "auth-symbol warning"
                                            : "auth-symbol"
                                    }
                                    aria-hidden="true"
                                >
                                    {symbol ??
                                        (kcContext.pageId === "message-otp.login.ftl" ? (
                                            <MessageIcon />
                                        ) : (
                                            <ShieldIcon />
                                        ))}
                                </Box>
                                <Typography
                                    className="auth-eyebrow"
                                    lang={eyebrow?.lang ?? copy.languageTag}
                                >
                                    {eyebrow?.text ??
                                        (voting ? copy.votingEyebrow : copy.adminEyebrow)}
                                </Typography>
                                <Typography
                                    id="kc-page-title"
                                    className="auth-title"
                                    component="h1"
                                    lang={
                                        titleLang ??
                                        messageLanguage(
                                            kcContext,
                                            i18n,
                                            kcContext.pageId === "message-otp.login.ftl"
                                                ? `messageOtp.${kcContext.isOtl ? "otl" : "auth"}.title`
                                                : "loginAccountTitle"
                                        )
                                    }
                                >
                                    {headerNode}
                                </Typography>
                                {feedback}
                                {isInstructionsPage(kcContext.pageId) && (
                                    <AudioInstructions
                                        policy={kcContext.sequent.audioInstructionsPolicy}
                                        text={accessibilityCopy.instructions[kcContext.pageId]}
                                        copy={accessibilityCopy}
                                    />
                                )}
                                {children}
                                {displayInfo && <Box className="auth-info">{infoNode}</Box>}
                            </Paper>
                        ) : (
                            <>
                                {back && <BackControl back={back} />}
                                {feedback}
                                {children}
                            </>
                        )}
                    </Box>
                    <Box component="footer" className="auth-footer">
                        <span lang={copy.languageTag}>{copy.poweredBy}</span>
                    </Box>
                </Box>
            </Box>
        </ThemeProvider>
    )
}

function BackControl({back}: {back: TemplateBack}): ReactNode {
    const button = (
        <Button
            className="auth-back"
            variant="text"
            startIcon={<BackIcon />}
            lang={back.label.lang}
            {...("href" in back ? {href: back.href} : {type: "submit" as const})}
        >
            {back.label.text}
        </Button>
    )
    if ("href" in back) {
        return button
    }
    return (
        <form className="auth-back-form" method="post" action={back.action}>
            {Object.entries(back.fields).map(([name, value]) => (
                <input key={name} type="hidden" name={name} value={value} />
            ))}
            {button}
        </form>
    )
}

function LanguageSelect(props: {
    label: string
    current: string
    languages: {languageTag: string; label: string; href: string}[]
}): ReactNode {
    const {label, current, languages} = props
    return (
        <Box className="auth-language">
            <GlobeIcon />
            <select
                value={current}
                aria-label={label}
                onChange={(event) => {
                    const target = languages.find(
                        ({languageTag}) => languageTag === event.target.value
                    )
                    if (target !== undefined) {
                        window.location.href = target.href
                    }
                }}
            >
                {languages.map(({languageTag, label: name}) => (
                    <option key={languageTag} value={languageTag} lang={languageTag}>
                        {name}
                    </option>
                ))}
            </select>
        </Box>
    )
}
