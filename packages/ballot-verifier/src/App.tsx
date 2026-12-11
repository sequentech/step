// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React, {useContext, useEffect, useMemo, useState} from "react"
import {Routes, Route, Navigate, useMatch} from "react-router-dom"
import {styled} from "@mui/material/styles"
import {Footer, Header, NotFoundScreen, PageBanner} from "@sequentech/ui-essentials"
import {
    applyConfigurationLanguagePolicy,
    ETranslationScope,
    IElectionEventPresentation,
    overwriteTranslations,
    setCookie,
    USER_LANGUAGE_COOKIE_NAME,
    getValueFromCookie,
} from "@sequentech/ui-core"
import {HomeScreen} from "./screens/HomeScreen"
import {ConfirmationScreen} from "./screens/ConfirmationScreen"
import {ReceiptScreen} from "./screens/ReceiptScreen"
import {AuditedScreen, AuditScanScreen} from "./screens/AuditedScreen"
import {AUDIT_ROUTE, AUDITED_ROUTE} from "./services/vitrine/auditedBallot"
import {APP_LANGUAGES} from "./services/i18n"
import Stack from "@mui/material/Stack"
import {IConfirmationBallot, provideBallotService} from "./services/BallotService"
import {AuthContext} from "./providers/AuthContextProvider"
import {RouteParameterProvider} from "./providers/RouteParameterProvider"
import {ApolloContextProvider, ApolloWrapper} from "./providers/ApolloContextProvider"
import {LoginScreen} from "./screens/LoginScreen"
import {SettingsContext} from "./providers/SettingsContextProvider"
import {useAppSelector} from "./store/hooks"
import {selectBallotStyleByElectionEventId} from "./store/ballotStyles/ballotStylesSlice"
import SequentLogo from "@sequentech/ui-essentials/public/Sequent_logo.svg"
import BlankLogoImg from "@sequentech/ui-essentials/public/blank_logo.svg"

const StyledAppWrapper = styled(Stack)<{customCss: string}>`
    ${({customCss}) => customCss}
`

const StyledApp = styled(Stack)`
    min-height: 100vh;
`

/** The receipt screen, which needs no login and belongs to no event. */
const RECEIPT_ROUTE = "/receipt/*"

const onChangeLanguage = (lang: string) => {
    if (getValueFromCookie(USER_LANGUAGE_COOKIE_NAME) !== lang) {
        setCookie(USER_LANGUAGE_COOKIE_NAME, lang)
    }
}

/** The receipt screen's header: every language, and no profile, as no one
 * logs in there. */
const ReceiptHeader: React.FC = () => {
    const {globalSettings} = useContext(SettingsContext)
    return (
        <Header
            appVersion={{main: globalSettings.APP_VERSION}}
            appHash={{main: globalSettings.APP_HASH}}
            languagesList={APP_LANGUAGES}
            logoUrl={BlankLogoImg}
            onChangeLanguage={onChangeLanguage}
        />
    )
}

const HeaderWithContext: React.FC = () => {
    const authContext = useContext(AuthContext)
    const {globalSettings} = useContext(SettingsContext)
    const routeMatch = useMatch("/tenant/:tenantId/event/:eventId/*")
    const ballotStyle = useAppSelector(
        selectBallotStyleByElectionEventId(routeMatch?.params.eventId)
    )

    let presentation: IElectionEventPresentation | undefined =
        ballotStyle?.ballot_eml.election_event_presentation

    let languagesList = presentation?.language_conf?.enabled_language_codes ?? ["en"]
    let showUserProfile = presentation?.show_user_profile ?? true

    const logoImg =
        presentation?.logo_url === undefined
            ? BlankLogoImg
            : presentation?.logo_url === null
              ? SequentLogo
              : presentation?.logo_url

    return (
        <Header
            appVersion={{main: globalSettings.APP_VERSION}}
            appHash={{main: globalSettings.APP_HASH}}
            userProfile={{
                firstName: authContext.firstName,
                username: authContext.username,
                email: authContext.email,
                openLink: showUserProfile ? authContext.openProfileLink : undefined,
            }}
            logoutFn={authContext.isAuthenticated ? authContext.logout : undefined}
            languagesList={languagesList}
            logoUrl={logoImg}
            onChangeLanguage={onChangeLanguage}
        />
    )
}

const App = () => {
    const {globalSettings} = useContext(SettingsContext)
    const [confirmationBallot, setConfirmationBallot] = useState<IConfirmationBallot | null>(null)
    const [ballotId, setBallotId] = useState<string>("")
    const [fileName, setFileName] = useState("")
    const ballotService = provideBallotService()

    const routeMatch = useMatch("/tenant/:tenantId/event/:eventId/*")
    const receiptMatch = useMatch(RECEIPT_ROUTE)
    const auditedMatch = useMatch(AUDITED_ROUTE)
    const auditMatch = useMatch(AUDIT_ROUTE)
    const currentEventId = routeMatch?.params.eventId
    const ballotStyle = useAppSelector(selectBallotStyleByElectionEventId(currentEventId))

    // Offline verification can still use public presentation metadata. It must
    // never need an authenticated ballot-style query or block local import.
    const tenantId = routeMatch?.params.tenantId
    const publicConfigUrl =
        globalSettings.DISABLE_AUTH && tenantId && currentEventId
            ? `${globalSettings.PUBLIC_BUCKET_URL}tenant-${tenantId}/event-${currentEventId}/election_event_config.json`
            : undefined
    const [publicConfig, setPublicConfig] = useState<{
        url: string
        presentation: IElectionEventPresentation | undefined
    }>()
    useEffect(() => {
        if (!publicConfigUrl) return
        const controller = new AbortController()
        let active = true
        void (async () => {
            try {
                const response = await fetch(publicConfigUrl, {signal: controller.signal})
                if (!response.ok) return
                const config = await response.json()
                if (
                    active &&
                    config.tenant_id === tenantId &&
                    config.election_event_id === currentEventId
                ) {
                    setPublicConfig({
                        url: publicConfigUrl,
                        presentation: config.election_event_presentation,
                    })
                }
            } catch {
                // Public metadata is optional when verifying a local ballot offline.
            }
        })()
        return () => {
            active = false
            controller.abort()
        }
    }, [publicConfigUrl, tenantId, currentEventId])
    const presentation =
        ballotStyle?.ballot_eml?.election_event_presentation ??
        (publicConfig?.url === publicConfigUrl ? publicConfig?.presentation : undefined)

    useEffect(() => {
        setConfirmationBallot(null)
        setBallotId("")
        setFileName("")
    }, [currentEventId])

    useEffect(() => {
        overwriteTranslations(presentation, {
            scope: ETranslationScope.BALLOT_VERIFIER,
            changeDefaultLanguage: false,
        })
        applyConfigurationLanguagePolicy(presentation)

        return () => {
            overwriteTranslations(undefined, {
                scope: ETranslationScope.BALLOT_VERIFIER,
                changeDefaultLanguage: false,
            })
        }
    }, [presentation])

    const customCss = useMemo(
        () =>
            confirmationBallot?.election_config?.election_event_presentation?.css ??
            ballotStyle?.ballot_eml?.election_event_presentation?.css ??
            "",
        [confirmationBallot, ballotStyle]
    )

    // An audited ballot is checked on the hub's own page: its header, not the
    // election's, and none of the election's styles. It needs no login.
    if (auditedMatch || auditMatch) {
        return (
            <StyledApp className="ballot-verifier app-root audited-app">
                <Routes>
                    <Route path={AUDIT_ROUTE} element={<AuditScanScreen />} />
                    <Route path={AUDITED_ROUTE} element={<AuditedScreen />} />
                </Routes>
            </StyledApp>
        )
    }

    return (
        <StyledAppWrapper customCss={customCss}>
            <StyledApp className="ballot-verifier app-root">
                {receiptMatch ? (
                    <ReceiptHeader />
                ) : globalSettings.DISABLE_AUTH ? (
                    <Header />
                ) : (
                    <HeaderWithContext />
                )}
                <PageBanner marginBottom="auto" component="main" id="main-content" tabIndex={-1}>
                    <Routes>
                        <Route path="*" element={<NotFoundScreen />} />
                        <Route path={RECEIPT_ROUTE} element={<ReceiptScreen />} />
                        <Route
                            path="/"
                            element={
                                <Navigate
                                    replace
                                    to={`/tenant/${globalSettings.DEFAULT_TENANT_ID}/event/${globalSettings.DEFAULT_EVENT_ID}/${globalSettings.DISABLE_AUTH ? "start" : "login"}`}
                                />
                            }
                        />
                        <Route
                            path="/tenant/:tenantId/event/:eventId/login"
                            element={
                                <RouteParameterProvider>
                                    <ApolloContextProvider>
                                        <ApolloWrapper>
                                            <LoginScreen />
                                        </ApolloWrapper>
                                    </ApolloContextProvider>
                                </RouteParameterProvider>
                            }
                        />
                        <Route
                            path="/tenant/:tenantId/event/:eventId/start"
                            element={
                                <RouteParameterProvider>
                                    <ApolloContextProvider>
                                        <ApolloWrapper>
                                            <HomeScreen
                                                confirmationBallot={confirmationBallot}
                                                setConfirmationBallot={setConfirmationBallot}
                                                ballotId={ballotId}
                                                setBallotId={setBallotId}
                                                fileName={fileName}
                                                setFileName={setFileName}
                                                ballotService={ballotService}
                                            />
                                        </ApolloWrapper>
                                    </ApolloContextProvider>
                                </RouteParameterProvider>
                            }
                        />
                        <Route
                            path="/tenant/:tenantId/event/:eventId/confirmation"
                            element={
                                <RouteParameterProvider>
                                    <ApolloContextProvider>
                                        <ApolloWrapper>
                                            <ConfirmationScreen
                                                confirmationBallot={confirmationBallot}
                                                ballotId={ballotId}
                                            />
                                        </ApolloWrapper>
                                    </ApolloContextProvider>
                                </RouteParameterProvider>
                            }
                        />
                    </Routes>
                </PageBanner>
                <Footer />
            </StyledApp>
        </StyledAppWrapper>
    )
}

export default App
