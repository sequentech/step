// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useEffect, useContext, useMemo, useCallback, useState} from "react"
import {Outlet, ScrollRestoration, useLocation, useParams} from "react-router-dom"
import {ELanguageDetectionPolicy} from "@sequentech/ui-core"
import {useNavigate} from "react-router-dom"
import {AuthContext} from "./providers/AuthContextProvider"
import {SettingsContext} from "./providers/SettingsContextProvider"
import {TenantEventType} from "."
import {ApolloWrapper} from "./providers/ApolloContextProvider"
import {VotingPortalError, VotingPortalErrorType} from "./services/VotingPortalError"
import {useAppDispatch, useAppSelector} from "./store/hooks"
import {
    seedElectionEvent,
    selectElectionEventById,
} from "./store/electionEvents/electionEventsSlice"
import {PortalChrome} from "./components/PortalChrome"
import {
    InvalidLoginHintsError,
    parseLoginHints,
    removeLoginHintsFromSearch,
    routeAcceptsLoginHints,
} from "./utils/loginHints"
import {PREVIEW_FILE_KEY} from "./routes/PreviewFromFile"
import {createElectionEventConfigLoader} from "./services/ElectionEventConfig"

const App = () => {
    const navigate = useNavigate()
    const {globalSettings} = useContext(SettingsContext)
    const location = useLocation()
    const {tenantId, eventId} = useParams<TenantEventType>()
    const {isAuthenticated, setTenantEvent} = useContext(AuthContext)
    const dispatch = useAppDispatch()
    const [loadElectionEventConfig] = useState(createElectionEventConfigLoader)
    const [loginHintRequest] = useState(() => {
        const acceptsLoginHints = routeAcceptsLoginHints(location.pathname)

        try {
            const parsed = acceptsLoginHints
                ? parseLoginHints(location.search)
                : {hints: {}, remainingSearch: location.search}
            return {...parsed, pathname: location.pathname, hash: location.hash}
        } catch (error) {
            if (error instanceof InvalidLoginHintsError) {
                const remainingSearch = removeLoginHintsFromSearch(location.search)
                window.history.replaceState(
                    window.history.state,
                    "",
                    `${location.pathname}${remainingSearch}${location.hash}`
                )
                throw new VotingPortalError(VotingPortalErrorType.INVALID_LOGIN_HINT_PARAMETERS)
            }
            throw error
        }
    })
    const loginHintsForCurrentRoute = useMemo(
        () => (loginHintRequest.pathname === location.pathname ? loginHintRequest.hints : {}),
        [location.pathname, loginHintRequest]
    )

    useEffect(() => {
        if (Object.keys(loginHintRequest.hints).length === 0) {
            return
        }

        // Keep validated hints in memory while removing PII from browser history and redirect URIs.
        navigate(
            {
                pathname: loginHintRequest.pathname,
                search: loginHintRequest.remainingSearch,
                hash: loginHintRequest.hash,
            },
            {replace: true}
        )
    }, [loginHintRequest, navigate])

    useEffect(() => {
        if (location.pathname === "/") {
            throw new VotingPortalError(VotingPortalErrorType.NO_ELECTION_EVENT)
        }
    }, [
        globalSettings.DEFAULT_TENANT_ID,
        globalSettings.DEFAULT_EVENT_ID,
        globalSettings.DISABLE_AUTH,
        navigate,
        location.pathname,
    ])

    const electionEventConfigUrl = `${globalSettings.PUBLIC_BUCKET_URL}tenant-${tenantId}/event-${eventId}/election_event_config.json`

    // Set up tenant and event in AuthContext on initial load.
    // It is needed to fetch the election event config file from S3
    // and apply the language policy before loading any other data.
    const setupTenantEvent = useCallback(
        async (isCurrent: () => boolean) => {
            if (!tenantId || !eventId) {
                return
            }

            const isRegisterFlow = location.pathname.includes("/enroll")
            const mode = isRegisterFlow ? "register" : "login"

            try {
                const config = await loadElectionEventConfig(electionEventConfigUrl)
                if (!isCurrent()) {
                    return
                }
                const presentation = config.election_event_presentation
                const languageConf = presentation?.language_conf

                // Seed early routes from the public config, but never downgrade a
                // full query result or frozen preview publication already stored.
                dispatch(
                    seedElectionEvent({
                        id: config.election_event_id,
                        tenant_id: config.tenant_id,
                        presentation,
                    })
                )

                const defaultLocale =
                    languageConf?.language_detection_policy ===
                    ELanguageDetectionPolicy.FORCE_DEFAULT
                        ? languageConf.default_language_code
                        : undefined

                setTenantEvent(tenantId, eventId, mode, defaultLocale, loginHintsForCurrentRoute)
            } catch (error) {
                if (!isCurrent()) {
                    return
                }
                console.error("Error loading election event config:", error)
                setTenantEvent(tenantId, eventId, mode, undefined, loginHintsForCurrentRoute)
            }
        },
        [
            tenantId,
            eventId,
            electionEventConfigUrl,
            loadElectionEventConfig,
            location.pathname,
            loginHintsForCurrentRoute,
            setTenantEvent,
            dispatch,
        ]
    )

    useEffect(() => {
        if (isAuthenticated) {
            // A voter's session is never a preview: drop what an earlier
            // preview left in this tab, so nothing shows it as a demo.
            if (!globalSettings.DISABLE_AUTH) {
                for (const key of [
                    "isDemo",
                    "areaId",
                    "documentId",
                    "publicationId",
                    PREVIEW_FILE_KEY,
                ]) {
                    sessionStorage.removeItem(key)
                }
            }
            return
        }

        const isDemo = sessionStorage.getItem("isDemo")

        if (!globalSettings.DISABLE_AUTH && isDemo) {
            // A preview opened from a file has no bucket coordinates to go back
            // to, so it goes back to the page that holds it. Without this branch
            // it would be sent to `/preview/undefined/undefined/…` and land on a
            // blank screen.
            if (sessionStorage.getItem(PREVIEW_FILE_KEY)) {
                navigate("/preview/file")
                window.location.reload()
                return
            }

            const areaId = sessionStorage.getItem("areaId")
            const documentId = sessionStorage.getItem("documentId")
            const publicationId = sessionStorage.getItem("publicationId")

            navigate(`/preview/${tenantId}/${documentId}/${areaId}/${publicationId}`)
            window.location.reload()
            return
        }

        let active = true
        void setupTenantEvent(() => active)
        return () => {
            active = false
        }
    }, [isAuthenticated, globalSettings.DISABLE_AUTH, navigate, tenantId, setupTenantEvent])

    // ApolloWrapper empties the store when a voter's session starts, and with it
    // the public event config seeded before the login. Seed it again: a voter
    // without published ballots gets the event's languages from nowhere else.
    const hasEventPresentation = Boolean(
        useAppSelector(selectElectionEventById(eventId))?.presentation
    )
    useEffect(() => {
        if (!isAuthenticated || !tenantId || !eventId || hasEventPresentation) {
            return
        }

        let active = true
        const seedPublicConfig = async () => {
            try {
                const config = await loadElectionEventConfig(electionEventConfigUrl)
                if (active) {
                    dispatch(
                        seedElectionEvent({
                            id: config.election_event_id,
                            tenant_id: config.tenant_id,
                            presentation: config.election_event_presentation,
                        })
                    )
                }
            } catch (error) {
                console.error("Error loading election event config:", error)
            }
        }
        void seedPublicConfig()
        return () => {
            active = false
        }
    }, [
        isAuthenticated,
        tenantId,
        eventId,
        hasEventPresentation,
        electionEventConfigUrl,
        loadElectionEventConfig,
        dispatch,
    ])

    return (
        <PortalChrome Wrapper={ApolloWrapper} before={<ScrollRestoration />}>
            <Outlet />
        </PortalChrome>
    )
}

export default App
