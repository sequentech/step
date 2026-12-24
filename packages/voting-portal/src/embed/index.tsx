// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import "../index.css"
import "../services/i18n"
import React, {StrictMode, Suspense, useContext, useEffect, useMemo, useState} from "react"
import {createRoot} from "react-dom/client"
import {Provider} from "react-redux"
import {Alert, AlertTitle, Box, ThemeProvider, Typography} from "@mui/material"
import {Loader, theme} from "@sequentech/ui-essentials"
import {i18n} from "@sequentech/ui-core"
import {
    createMemoryRouter,
    Outlet,
    RouterProvider,
    useLocation,
    useRouteError,
} from "react-router-dom"
import {store, clearVoterSession} from "../store/store"
import {WasmWrapper} from "../providers/WasmWrapper"
import {SettingsContext, type GlobalSettings} from "../providers/SettingsContextProvider"
import {updateBallotStyleAndSelection} from "../routes/PreviewPublicationEvent"
import StartScreen from "../routes/StartScreen"
import VotingScreen, {action as votingAction} from "../routes/VotingScreen"
import ReviewScreen, {action as castBallotAction} from "../routes/ReviewScreen"
import {
    EmbedMessageError,
    EmbedMessageType,
    PreviewScreen,
    SCREEN_CLASS,
    embedMessage,
    isCallMessage,
    readShowMessage,
    replyTarget,
    screenOf,
    tenantOf,
    type EmbedReply,
    type ShowRequest,
} from "./protocol"

/**
 * `embed.html`: the voting portal's own screens for a publication preview document the
 * framing window sends, the Election Test Explorer's view of a test's ballot (see
 * `protocol.ts`). It is `PreviewPublicationEvent` without its fetch: the document goes into
 * the store as that route puts it there, and the election's screens open on it. Nothing is
 * fetched and no ballot is cast: the voter is in a preview (`isDemo`), with no session.
 */
const host = window.parent
let replyTo = "*"
const reply = (message: EmbedReply) => host.postMessage(embedMessage(message), replyTo)

const issuesOf = (error: unknown) =>
    error instanceof EmbedMessageError
        ? error.issues
        : [error instanceof Error ? error.message : String(error)]

/** No service address is reachable from the embed. */
const EMBED_SETTINGS: Partial<GlobalSettings> = {
    DISABLE_AUTH: true,
    KEYCLOAK_URL: "https://keycloak.voter-preview.invalid/",
    HASURA_URL: "https://hasura.voter-preview.invalid/v1/graphql",
    PUBLIC_BUCKET_URL: "https://public.voter-preview.invalid/",
    BALLOT_VERIFIER_URL: "https://verifier.voter-preview.invalid/",
    RESULTS_PORTAL_URL: "https://results.voter-preview.invalid",
    APP_VERSION: "preview",
    APP_HASH: "preview",
}

/** Tells the parent which screen the voter is on, once that screen is drawn. */
const ScreenReporter: React.FC = () => {
    const location = useLocation()
    useEffect(() => {
        const screen = screenOf(location.pathname)
        const started = Date.now()
        const timer = window.setInterval(() => {
            if (screen && document.querySelector(`.${SCREEN_CLASS[screen]}`)) {
                window.clearInterval(timer)
                reply({type: EmbedMessageType.SHOWN, screen, path: location.pathname})
            } else if (Date.now() - started > 20_000) {
                window.clearInterval(timer)
                reply({
                    type: EmbedMessageType.FAILED,
                    issues: [`The voting portal did not draw the screen at ${location.pathname}`],
                })
            }
        }, 200)
        return () => window.clearInterval(timer)
    }, [location.pathname])
    return null
}

const Layout: React.FC = () => (
    <Box className="voter-preview" sx={{minHeight: "100vh", display: "flex"}}>
        <ScreenReporter />
        <Box
            component="main"
            className="voter-preview-main"
            sx={{display: "flex", flex: 1, position: "relative"}}
        >
            <Suspense fallback={<Loader />}>
                <Outlet />
            </Suspense>
        </Box>
    </Box>
)

const Problem: React.FC<{issues: string[]}> = ({issues}) => (
    <Alert severity="error" className="voter-preview-error" sx={{m: 2}}>
        <AlertTitle className="voter-preview-error-title">
            The voting portal could not show this ballot
        </AlertTitle>
        <Box component="ul" className="voter-preview-error-issues" sx={{m: 0, pl: 2}}>
            {issues.map((issue) => (
                <li key={issue} className="voter-preview-error-issue">
                    {issue}
                </li>
            ))}
        </Box>
    </Alert>
)

const RouteProblem: React.FC = () => {
    const error = useRouteError()
    const issues = issuesOf(error)
    useEffect(() => reply({type: EmbedMessageType.FAILED, issues}), [error])
    return <Problem issues={issues} />
}

interface Shown {
    request: ShowRequest
    sequence: number
}

const Preview: React.FC<{shown: Shown}> = ({shown}) => {
    const {request} = shown
    const tenantId = tenantOf(request.document)
    const eventId = String(request.document.election_event.id)
    const router = useMemo(
        () =>
            createMemoryRouter(
                [
                    {
                        path: "/tenant/:tenantId/event/:eventId/election/:electionId",
                        element: <Layout />,
                        errorElement: <RouteProblem />,
                        children: [
                            {path: PreviewScreen.START, element: <StartScreen />},
                            {
                                path: PreviewScreen.VOTE,
                                element: <VotingScreen />,
                                action: votingAction,
                            },
                            {
                                path: PreviewScreen.REVIEW,
                                element: <ReviewScreen />,
                                action: castBallotAction,
                            },
                        ],
                    },
                ],
                {
                    initialEntries: [
                        `/tenant/${tenantId}/event/${eventId}/election/${request.electionId}/${request.screen}`,
                    ],
                }
            ),
        [request, tenantId, eventId]
    )
    return <RouterProvider router={router} />
}

/** Puts the document in the store as `PreviewPublicationEvent` does after its fetch. */
function load(request: ShowRequest) {
    store.dispatch(clearVoterSession())
    sessionStorage.setItem("isDemo", "true")
    sessionStorage.setItem("areaId", request.areaId)
    updateBallotStyleAndSelection(
        request.document as never,
        tenantOf(request.document),
        request.areaId,
        store.dispatch
    )
    const presentation = request.document.election_event.presentation as
        | {language_conf?: {default_language_code?: string}}
        | undefined
    const language = request.language ?? presentation?.language_conf?.default_language_code
    if (language && i18n.language !== language) void i18n.changeLanguage(language)
}

const Embed: React.FC = () => {
    const [shown, setShown] = useState<Shown>()
    const [issues, setIssues] = useState<string[]>()

    useEffect(() => {
        let sequence = 0
        const onMessage = (event: MessageEvent) => {
            if (event.source !== host) return
            try {
                if (isCallMessage(event.data)) {
                    replyTo = replyTarget(event.origin)
                    throw new EmbedMessageError([
                        "call: this release's voter preview places no telephone call",
                    ])
                }
                const request = readShowMessage(event.data)
                if (!request) return
                replyTo = replyTarget(event.origin)
                load(request)
                sequence += 1
                setIssues(undefined)
                setShown({request, sequence})
            } catch (error) {
                replyTo = replyTarget(event.origin)
                const reasons = issuesOf(error)
                setIssues(reasons)
                reply({type: EmbedMessageType.FAILED, issues: reasons})
            }
        }
        window.addEventListener("message", onMessage)
        reply({type: EmbedMessageType.READY})
        return () => window.removeEventListener("message", onMessage)
    }, [])

    if (issues) return <Problem issues={issues} />
    if (!shown)
        return (
            <Typography
                role="status"
                className="voter-preview-waiting"
                sx={{m: 2}}
                color="text.secondary"
            >
                Waiting for a ballot to show
            </Typography>
        )
    return <Preview key={shown.sequence} shown={shown} />
}

/** The portal's default settings, with no service to reach and no voter to authenticate. */
const EmbedSettings: React.FC<React.PropsWithChildren> = ({children}) => {
    const defaults = useContext(SettingsContext)
    const value = useMemo(
        () => ({
            ...defaults,
            loaded: true,
            globalSettings: {...defaults.globalSettings, ...EMBED_SETTINGS},
        }),
        [defaults]
    )
    return <SettingsContext.Provider value={value}>{children}</SettingsContext.Provider>
}

createRoot(document.getElementById("root") as HTMLElement).render(
    <StrictMode>
        <WasmWrapper>
            <EmbedSettings>
                <Provider store={store}>
                    <ThemeProvider theme={theme}>
                        <Embed />
                    </ThemeProvider>
                </Provider>
            </EmbedSettings>
        </WasmWrapper>
    </StrictMode>
)
