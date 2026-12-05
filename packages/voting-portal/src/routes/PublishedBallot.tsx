// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useContext, useEffect, useState} from "react"
import {Outlet, useParams, useNavigate, useLocation} from "react-router-dom"
import {Alert, Box, Button, CircularProgress} from "@mui/material"
import {useTranslation} from "react-i18next"
import {useVoterContext} from "../hooks/useVoterContext"
import {SettingsContext} from "../providers/SettingsContextProvider"
import {store} from "../store/store"
import {selectBallotStyleByElectionId} from "../store/ballotStyles/ballotStylesSlice"
import {useAppDispatch} from "../store/hooks"
import {setElection} from "../store/elections/electionsSlice"
import {setElectionEvent} from "../store/electionEvents/electionEventsSlice"
import {updateBallotStyleAndSelection} from "../services/BallotStyles"

export default function PublishedBallot() {
    const {tenantId, eventId, electionId} = useParams()
    const {globalSettings} = useContext(SettingsContext)
    const context = useVoterContext(electionId)
    const {t} = useTranslation()
    const dispatch = useAppDispatch()
    const navigate = useNavigate()
    const {search} = useLocation()
    const [ready, setReady] = useState<{
        tenantId: string
        eventId: string
        electionId: string
        styleId: string
    }>()
    useEffect(() => {
        if (!context.data) return
        for (const election of context.data.sequent_backend_election) {
            dispatch(
                setElection({
                    ...election,
                    image_document_id: "",
                    contests: [],
                    description: election.description ?? undefined,
                })
            )
        }
        for (const event of context.data.sequent_backend_election_event)
            dispatch(setElectionEvent(event))
        const incoming = context.data.sequent_backend_ballot_style[0]
        const existing = incoming
            ? selectBallotStyleByElectionId(incoming.election_id)(store.getState())
            : undefined
        // Reauthentication may reload the same immutable style during review.
        // Retain its object and choices instead of resetting a vote in progress.
        if (incoming && existing?.id !== incoming.id) {
            updateBallotStyleAndSelection(context.data, dispatch)
            if (existing)
                navigate(
                    `/tenant/${incoming.tenant_id}/event/${incoming.election_event_id}/election/${incoming.election_id}/start${search}`
                )
        }
        if (incoming)
            setReady({
                tenantId: incoming.tenant_id,
                eventId: incoming.election_event_id,
                electionId: incoming.election_id,
                styleId: incoming.id,
            })
    }, [context.data, dispatch, navigate, tenantId, eventId, electionId, search])
    if (context.error) {
        // Publication downloads time out instead of hanging; let the voter
        // retry in place rather than reloading the page.
        return (
            <Alert
                className="published-ballot-load-error"
                severity="error"
                role="alert"
                action={
                    <Button
                        className="published-ballot-retry"
                        disabled={context.loading}
                        onClick={() => void context.retry()}
                    >
                        {t("startup.retry")}
                    </Button>
                }
            >
                {t("reviewScreen.error.UNABLE_TO_FETCH_DATA")}
            </Alert>
        )
    }
    const incomingStyleId = context.data?.sequent_backend_ballot_style[0]?.id
    // ApolloWrapper remounts children when the voter's authorization scope
    // changes. Within that scope, retain the current screen while refreshing
    // the same immutable ballot, including its pagination and receipt state.
    const hasReadyBallot =
        ready &&
        ready.tenantId === tenantId &&
        ready.eventId === eventId &&
        ready.electionId === electionId &&
        (!incomingStyleId || incomingStyleId === ready.styleId)
    if (!globalSettings.DISABLE_AUTH && !hasReadyBallot)
        return (
            // Visible feedback right after "Click to Vote" while the ballot loads.
            <Box
                className="published-ballot-loading"
                role="status"
                aria-live="polite"
                aria-busy="true"
                sx={{display: "flex", alignItems: "center", gap: 1}}
            >
                <CircularProgress
                    className="published-ballot-loading-progress"
                    size={24}
                    aria-hidden="true"
                />
                {t("a11y.loading")}
            </Box>
        )
    return <Outlet />
}
