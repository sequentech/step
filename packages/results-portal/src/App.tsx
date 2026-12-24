// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useContext, useEffect, useMemo} from "react"
import {Outlet, ScrollRestoration} from "react-router-dom"
import {Box, Stack} from "@mui/material"
import {styled} from "@mui/material/styles"
import {Footer, Header, PageBanner} from "@sequentech/ui-essentials"
import {
    getValueFromCookie,
    hidesPlatformBranding,
    PLATFORM_BRANDING_HIDDEN_CLASS,
    setCookie,
    usePageBranding,
    USER_LANGUAGE_COOKIE_NAME,
} from "@sequentech/ui-core"
import {useTranslation} from "react-i18next"
import {SettingsContext} from "@/providers/SettingsContextProvider"
import {useCustomCss} from "@/providers/CustomCssContextProvider"
import {useResultsManifest} from "@/providers/ResultsManifestContextProvider"
import {useResultsAuth} from "@/providers/ResultsAuthContextProvider"
import {CustomCssStylesheet} from "@/components/CustomCssStylesheet"
import BlankLogoImg from "@sequentech/ui-essentials/public/blank_logo.svg"

const PLATFORM_LOGO = "/Sequent_logo_small.png"

const StyledApp = styled(Stack)`
    min-height: 100vh;

    &.${PLATFORM_BRANDING_HIDDEN_CLASS} .app-version {
        display: none;
    }
`

const StyledMain = styled(PageBanner)`
    flex: 1;
    align-items: stretch;
    background: #f7f8fa;
`

const AppHeader: React.FC = () => {
    const {globalSettings} = useContext(SettingsContext)
    const {i18n} = useTranslation()
    const {availableLanguages, defaultLocale, eventPresentation} = useResultsManifest()
    const {isAuthenticated, userProfile, logout} = useResultsAuth()
    const languagesList = useMemo(
        () => (availableLanguages.length > 0 ? availableLanguages : ["en"]),
        [availableLanguages]
    )
    const languagesKey = languagesList.join("|")
    // As in the other portals, no logo is shown until the event is known.
    const defaultLogo =
        eventPresentation && !hidesPlatformBranding(eventPresentation)
            ? PLATFORM_LOGO
            : BlankLogoImg
    const logoUrl = eventPresentation?.logo_url || defaultLogo

    useEffect(() => {
        const currentLanguage = i18n.resolvedLanguage ?? i18n.language
        if (languagesList.includes(currentLanguage)) {
            return
        }

        const fallbackLanguage = languagesList.includes(defaultLocale)
            ? defaultLocale
            : (languagesList[0] ?? "en")
        void i18n.changeLanguage(fallbackLanguage)
        if (getValueFromCookie(USER_LANGUAGE_COOKIE_NAME) !== fallbackLanguage) {
            setCookie(USER_LANGUAGE_COOKIE_NAME, fallbackLanguage)
        }
    }, [defaultLocale, i18n, languagesKey, languagesList])

    const onChangeLanguage = (lang: string) => {
        if (getValueFromCookie(USER_LANGUAGE_COOKIE_NAME) !== lang) {
            setCookie(USER_LANGUAGE_COOKIE_NAME, lang)
        }
    }

    return (
        <Box className="seq-results-portal-header">
            <Header
                appVersion={{main: globalSettings.APP_VERSION}}
                appHash={{main: globalSettings.APP_HASH}}
                userProfile={isAuthenticated ? userProfile : undefined}
                logoutFn={isAuthenticated ? logout : undefined}
                logoUrl={logoUrl}
                logoLink={logoUrl === PLATFORM_LOGO ? "https://sequentech.io" : undefined}
                languagesList={languagesList}
                onChangeLanguage={onChangeLanguage}
            />
        </Box>
    )
}

export const App: React.FC = () => {
    const {customCss} = useCustomCss()
    const {eventPresentation} = useResultsManifest()
    const isPlatformHidden = hidesPlatformBranding(eventPresentation)
    usePageBranding(eventPresentation)

    return (
        <>
            <CustomCssStylesheet css={customCss} />
            <StyledApp
                className={`seq-results-portal-app app-root ${isPlatformHidden ? PLATFORM_BRANDING_HIDDEN_CLASS : ""}`}
            >
                <ScrollRestoration />
                <AppHeader />
                <StyledMain className="seq-results-portal-main" id="main-content" role="main">
                    <Box className="seq-results-portal-main__content" sx={{width: "100%"}}>
                        <Outlet />
                    </Box>
                </StyledMain>
                {eventPresentation && !isPlatformHidden && (
                    <Box className="seq-results-portal-footer">
                        <Footer />
                    </Box>
                )}
            </StyledApp>
        </>
    )
}
