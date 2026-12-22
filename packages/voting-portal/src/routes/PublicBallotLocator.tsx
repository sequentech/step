// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useContext, useEffect, useState} from "react"
import {useTranslation} from "react-i18next"
import {useLocation, useNavigate, useParams} from "react-router-dom"
import {Box, Button, CircularProgress, Stack, TextField, Typography} from "@mui/material"
import {styled} from "@mui/material/styles"
import {translateFromPresentation} from "@sequentech/ui-core"
import {PageLimit, theme} from "@sequentech/ui-essentials"
import {SettingsContext} from "../providers/SettingsContextProvider"
import {useAppSelector} from "../store/hooks"
import {selectElectionEventById} from "../store/electionEvents/electionEventsSlice"
import useUpdateTranslation from "../hooks/useUpdateTranslation"
import {MessageFailed, MessageSuccess} from "../components/LookupMessage/LookupMessage"
import {isPublicBallotLookupAvailable} from "../utils/ballotTrackerUrl"
import {
    EPublicBallotLookupError,
    EPublicBallotLookupStatus,
    lookUpPublicBallot,
    normalizeBallotId,
    PublicBallotLookupResult,
} from "../services/publicBallotLookup"

const StyledTitle = styled(Typography)<{component?: React.ElementType}>`
    display: flex;
    flex-direction: row;
    gap: 16px;
    font-size: 24px;
    font-weight: 500;
    line-height: 27px;
    margin-top: 48px;
    margin-bottom: 16px;
`

const BALLOT_ID_ERROR_ID = "public-ballot-locator-input-error"

const ballotIdFromHash = (hash: string): string => {
    const text = hash.startsWith("#") ? hash.slice(1) : hash
    try {
        return decodeURIComponent(text)
    } catch {
        return text
    }
}

const ERROR_TEXTS: Record<EPublicBallotLookupError, string> = {
    [EPublicBallotLookupError.INVALID_REQUEST]: "publicBallotLocator.invalidLink",
    [EPublicBallotLookupError.NOT_OFFERED]: "publicBallotLocator.unavailable",
    [EPublicBallotLookupError.UNAVAILABLE]: "publicBallotLocator.error",
}

interface LookupState {
    ballotId: string
    result?: PublicBallotLookupResult
}

const LookupResult: React.FC<{lookup: LookupState}> = ({lookup}) => {
    const {t} = useTranslation()

    if (!lookup.result) {
        return (
            <Box className="public-ballot-locator-checking" display="flex" gap="8px">
                <CircularProgress
                    className="public-ballot-locator-checking-progress"
                    size={16}
                    color="inherit"
                    aria-hidden="true"
                />
                <span className="public-ballot-locator-checking-text">
                    {t("publicBallotLocator.checking")}
                </span>
            </Box>
        )
    }
    if ("error" in lookup.result) {
        return (
            <MessageFailed className="public-ballot-locator-error">
                {t(ERROR_TEXTS[lookup.result.error])}
            </MessageFailed>
        )
    }
    if (lookup.result.status === EPublicBallotLookupStatus.FOUND) {
        return (
            <MessageSuccess className="public-ballot-locator-success">
                {t("publicBallotLocator.found", {ballotId: lookup.ballotId})}
            </MessageSuccess>
        )
    }
    return (
        <MessageFailed
            className="public-ballot-locator-failure"
            sx={{flexDirection: "column", alignItems: "flex-start"}}
        >
            <span className="public-ballot-locator-failure-text">
                {t("publicBallotLocator.notFound", {ballotId: lookup.ballotId})}
            </span>
            <span className="public-ballot-locator-failure-reasons">
                {t("publicBallotLocator.notFoundReasons")}
            </span>
            <span className="public-ballot-locator-failure-other-election">
                {t("publicBallotLocator.notFoundOtherElection")}
            </span>
        </MessageFailed>
    )
}

/**
 * Shown while the event is unknown: its public configuration did not load, so
 * nothing can be said about its policy.
 */
const EventLoadError: React.FC = () => {
    const {t} = useTranslation()
    const navigate = useNavigate()

    return (
        <Stack className="public-ballot-locator-load-error" gap="16px" alignItems="flex-start">
            <MessageFailed className="public-ballot-locator-load-error-text" role="alert">
                {t("publicBallotLocator.loadError")}
            </MessageFailed>
            <Button
                className="normal public-ballot-locator-retry-button"
                sx={{width: "fit-content"}}
                // Reloads the page, and the configuration with it.
                onClick={() => navigate(0)}
            >
                {t("publicBallotLocator.retry")}
            </Button>
        </Stack>
    )
}

const PublicBallotLocator: React.FC = () => {
    const {tenantId, eventId, electionId} = useParams()
    const location = useLocation()
    const navigate = useNavigate()
    const {t, i18n} = useTranslation()
    const {globalSettings, defaultLanguageTouched, setDefaultLanguageTouched} =
        useContext(SettingsContext)
    const electionEvent = useAppSelector(selectElectionEventById(eventId))
    useUpdateTranslation({electionEvent}, defaultLanguageTouched, setDefaultLanguageTouched)

    const hasuraUrl = globalSettings.HASURA_URL
    const presentation = electionEvent?.presentation
    const available = isPublicBallotLookupAvailable(presentation)
    const eventName = translateFromPresentation(presentation, "name", i18n.language, {
        defaultLanguageCode: presentation?.language_conf?.default_language_code,
    })

    const hashText = ballotIdFromHash(location.hash)
    // The fragment the page was opened with is taken as a Ballot ID, and a wrong
    // one is reported. A later fragment counts only when it is a whole Ballot
    // ID: the page's own links, such as the skip link to the main content,
    // change the fragment too, and must leave the input and the result alone.
    const [hashBallotId, setHashBallotId] = useState<string | undefined>(() =>
        normalizeBallotId(hashText)
    )
    const [inputBallotId, setInputBallotId] = useState<string>(hashText)
    const [invalidInput, setInvalidInput] = useState<boolean>(
        hashText.trim() !== "" && !hashBallotId
    )
    useEffect(() => {
        const ballotId = normalizeBallotId(hashText)
        if (!ballotId) {
            return
        }
        setHashBallotId(ballotId)
        setInputBallotId(hashText)
        setInvalidInput(false)
    }, [hashText])
    // Counts checks, so that checking the same Ballot ID again asks again.
    const [attempt, setAttempt] = useState<number>(0)
    const [lookup, setLookup] = useState<LookupState | undefined>(undefined)

    useEffect(() => {
        if (!available || !hashBallotId || !hasuraUrl || !tenantId || !eventId || !electionId) {
            setLookup(undefined)
            return
        }

        let active = true
        const controller = new AbortController()
        setLookup({ballotId: hashBallotId})
        const check = async () => {
            const result = await lookUpPublicBallot(
                {
                    hasuraUrl,
                    tenantId,
                    electionEventId: eventId,
                    electionId,
                    ballotId: hashBallotId,
                },
                controller.signal
            )
            if (active) {
                setLookup({ballotId: hashBallotId, result})
            }
        }
        void check()
        return () => {
            active = false
            controller.abort()
        }
    }, [available, hashBallotId, hasuraUrl, tenantId, eventId, electionId, attempt])

    const onSubmit = (event: React.FormEvent<HTMLFormElement>) => {
        event.preventDefault()
        const ballotId = normalizeBallotId(inputBallotId)
        if (!ballotId) {
            setInvalidInput(true)
            return
        }
        setInvalidInput(false)
        if (ballotId === hashBallotId) {
            setInputBallotId(ballotId)
            setAttempt((value) => value + 1)
            return
        }
        // The new fragment starts the check.
        navigate(
            {pathname: location.pathname, search: location.search, hash: `#${ballotId}`},
            {replace: true}
        )
    }

    return (
        <PageLimit maxWidth="lg" className="public-ballot-locator-screen screen">
            <Stack className="public-ballot-locator-content">
                <StyledTitle className="screen-title" variant="h1">
                    <Box className="screen-title-text">{t("publicBallotLocator.title")}</Box>
                </StyledTitle>

                {eventName ? (
                    <Typography
                        className="public-ballot-locator-event"
                        component="p"
                        sx={{fontSize: "18px", fontWeight: "bold", marginBottom: "16px"}}
                    >
                        {eventName}
                    </Typography>
                ) : null}

                {!electionEvent ? <EventLoadError /> : null}
                {electionEvent && !available ? (
                    <MessageFailed className="public-ballot-locator-unavailable">
                        {t("publicBallotLocator.unavailable")}
                    </MessageFailed>
                ) : null}
                {available ? (
                    <>
                        <Typography
                            className="screen-description"
                            variant="body1"
                            component="div"
                            sx={{color: theme.palette.customGrey.contrastText}}
                        >
                            {t("publicBallotLocator.description")}
                        </Typography>
                        <Typography
                            className="public-ballot-locator-note"
                            variant="body2"
                            component="div"
                            sx={{color: theme.palette.customGrey.main, marginTop: "8px"}}
                        >
                            {t("publicBallotLocator.note")}
                        </Typography>

                        <Box
                            className="public-ballot-locator-status"
                            role="status"
                            sx={{marginTop: "24px", marginBottom: "16px"}}
                        >
                            {lookup && !invalidInput ? <LookupResult lookup={lookup} /> : null}
                        </Box>

                        <Box
                            component="form"
                            className="public-ballot-locator-form"
                            onSubmit={onSubmit}
                            noValidate
                            sx={{display: "flex", flexDirection: "column", gap: "10px"}}
                        >
                            <TextField
                                className="ballot-id-field public-ballot-locator-input"
                                value={inputBallotId}
                                onChange={(event: React.ChangeEvent<HTMLInputElement>) => {
                                    setInputBallotId(event.target.value)
                                    setInvalidInput(false)
                                }}
                                label={t("a11y.ballotIdLabel")}
                                placeholder={t("publicBallotLocator.placeholder")}
                                error={invalidInput}
                                slotProps={{
                                    htmlInput: {
                                        "className": "ballot-id-input",
                                        "autoComplete": "off",
                                        "spellCheck": false,
                                        "aria-describedby": invalidInput
                                            ? BALLOT_ID_ERROR_ID
                                            : undefined,
                                    },
                                    inputLabel: {shrink: true},
                                }}
                            />
                            <Typography
                                className="ballot-id-error public-ballot-locator-input-error"
                                id={BALLOT_ID_ERROR_ID}
                                role="alert"
                                component="div"
                                sx={{color: theme.palette.red.main}}
                            >
                                {invalidInput ? t("publicBallotLocator.invalidBallotId") : ""}
                            </Typography>
                            <Button
                                type="submit"
                                className="normal locate-ballot-button public-ballot-locator-button"
                                sx={{width: "fit-content"}}
                            >
                                <span className="locate-ballot-label">
                                    {t("publicBallotLocator.check")}
                                </span>
                            </Button>
                        </Box>
                    </>
                ) : null}
            </Stack>
        </PageLimit>
    )
}

export default PublicBallotLocator
