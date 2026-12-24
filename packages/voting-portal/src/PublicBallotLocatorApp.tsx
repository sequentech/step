// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useContext, useEffect, useState} from "react"
import {Footer, Header} from "@sequentech/ui-essentials"
import {
    ETranslationScope,
    hidesPlatformBranding,
    overwriteTranslations,
    usePageBranding,
} from "@sequentech/ui-core"
import {
    EventStyles,
    eventLogo,
    eventStylesClassName,
    useEventCss,
} from "./components/EventBranding/EventBranding"
import NeutralLoader from "./components/NeutralLoader/NeutralLoader"
import {MainContent, SkipNavigation, StyledApp} from "./components/PageFrame/PageFrame"
import {SettingsContext} from "./providers/SettingsContextProvider"
import PublicBallotLocator from "./routes/PublicBallotLocator"
import {
    createElectionEventConfigLoader,
    ElectionEventConfigDocument,
    getElectionEventConfigUrl,
} from "./services/ElectionEventConfig"
import {PublicBallotLocatorParams} from "./utils/ballotTrackerUrl"
import {rememberUserLanguage} from "./utils/userLanguage"

/**
 * The public ballot check, for anyone with a Ballot ID. It is an application of
 * its own because many people open it only once, and the voters' application
 * makes them download the encryption module, the login and every other screen
 * first.
 */
const PublicBallotLocatorApp: React.FC<PublicBallotLocatorParams> = (params) => {
    const {tenantId, eventId} = params
    const {globalSettings} = useContext(SettingsContext)
    const [loadEventConfig] = useState(createElectionEventConfigLoader)
    const [loading, setLoading] = useState<boolean>(true)
    const [eventConfig, setEventConfig] = useState<ElectionEventConfigDocument>()
    const presentation = eventConfig?.election_event_presentation
    const customCss = useEventCss(presentation)
    usePageBranding(presentation)

    const eventConfigUrl = getElectionEventConfigUrl(
        globalSettings.PUBLIC_BUCKET_URL,
        tenantId,
        eventId
    )
    useEffect(() => {
        if (!loading) {
            return
        }

        let active = true
        const load = async () => {
            try {
                const config = await loadEventConfig(eventConfigUrl)
                if (!active) {
                    return
                }
                overwriteTranslations(config.election_event_presentation, {
                    scope: ETranslationScope.VOTING_PORTAL,
                    legacyScope: ETranslationScope.VOTING_PORTAL,
                })
                setEventConfig(config)
            } catch (error) {
                if (!active) {
                    return
                }
                console.error("Error loading election event config:", error)
            }
            setLoading(false)
        }
        void load()
        return () => {
            active = false
        }
    }, [loading, eventConfigUrl, loadEventConfig])

    if (loading) {
        return <NeutralLoader />
    }

    return (
        <EventStyles className={eventStylesClassName(presentation)} customCss={customCss}>
            <StyledApp className="voting-portal app-root">
                <SkipNavigation />
                <Header
                    appVersion={{main: globalSettings.APP_VERSION}}
                    appHash={{main: globalSettings.APP_HASH}}
                    languagesList={presentation?.language_conf?.enabled_language_codes ?? ["en"]}
                    logoUrl={eventLogo(presentation)}
                    onChangeLanguage={rememberUserLanguage}
                />
                <MainContent>
                    <PublicBallotLocator
                        {...params}
                        eventConfig={eventConfig}
                        onRetry={() => setLoading(true)}
                    />
                </MainContent>
                {presentation && !hidesPlatformBranding(presentation) ? <Footer /> : null}
            </StyledApp>
        </EventStyles>
    )
}

export default PublicBallotLocatorApp
