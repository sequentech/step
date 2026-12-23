// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React, {useEffect, useId, useRef, useState} from "react"
import {useTranslation} from "react-i18next"
import {Alert, Box, Button, Drawer, IconButton, Stack, TextField, Typography} from "@mui/material"
import CloseIcon from "@mui/icons-material/Close"
import {
    checkBallotInclusion,
    noInclusionEvidence,
    type InclusionCheck,
    type InclusionLookup,
} from "@/services/TallyBallotInclusion"

const KEY = "tally.publicVerification.inclusion"

/**
 * The most characters the field takes: a full 64-hex-digit ballot hash with
 * room for the whitespace a copy and paste brings, far more than a Ballot ID.
 * Anything longer is no reference and reads as malformed.
 */
export const MAX_REFERENCE_LENGTH = 128

const SEVERITY: Record<InclusionCheck["status"], "success" | "warning" | "info" | "error"> = {
    included: "success",
    absent: "error",
    unavailable: "warning",
    malformed: "info",
}

const messageOf = (check: InclusionCheck) =>
    check.status === "unavailable" ? `${KEY}.unavailable.${check.reason}` : `${KEY}.${check.status}`

export interface TallyBallotInclusionProps {
    electionEventId: string
    tallySessionId: string
    /** A tally's inputs are final once it has finished. */
    finished: boolean
    /** Asks the platform; fails closed until the platform keeps a run's inputs. */
    lookup?: InclusionLookup
    /** Focuses the field when shown, as in the drawer. */
    autoFocus?: boolean
}

/**
 * Checks a voter's printed Ballot ID, or the full ballot hash the receipt
 * signs, against the inputs this tally actually counted. It shows only
 * included, absent or why that cannot be said: never the voter, the choices
 * or any other ballot data. A verdict belongs to one question in one tally
 * session: changing the text, the tally or its event clears it, and an
 * answer to an earlier question is dropped.
 */
export const TallyBallotInclusion: React.FC<TallyBallotInclusionProps> = ({
    electionEventId,
    tallySessionId,
    finished,
    lookup = noInclusionEvidence,
    autoFocus = false,
}) => {
    const {t} = useTranslation()
    const [typed, setTyped] = useState("")
    const [checking, setChecking] = useState(false)
    const [check, setCheck] = useState<InclusionCheck | null>(null)
    const asked = useRef(0)

    // Another tally, event or run state is another question: nothing of the
    // previous one stays, and its pending answer is dropped.
    useEffect(() => {
        asked.current += 1
        setTyped("")
        setCheck(null)
        setChecking(false)
    }, [electionEventId, tallySessionId, finished])

    // An answer that arrives after leaving the section is dropped.
    useEffect(
        () => () => {
            asked.current += 1
        },
        []
    )

    const submit = async (event: React.FormEvent) => {
        event.preventDefault()
        const question = ++asked.current
        setChecking(true)
        setCheck(null)
        const answer = await checkBallotInclusion(lookup, {electionEventId, tallySessionId}, typed)
        if (question !== asked.current) return
        setCheck(answer)
        setChecking(false)
    }

    return (
        <Stack
            component="form"
            spacing={2}
            onSubmit={submit}
            noValidate
            className="seq-admin-tally-ballot-inclusion"
        >
            <Typography variant="body2">{t(`${KEY}.description`)}</Typography>
            <TextField
                size="small"
                fullWidth
                label={t(`${KEY}.ballotId`)}
                placeholder="XXXX-XXXX"
                value={typed}
                onChange={(event) => {
                    asked.current += 1
                    setTyped(event.target.value)
                    setCheck(null)
                    setChecking(false)
                }}
                disabled={!finished}
                autoComplete="off"
                autoFocus={autoFocus && finished}
                slotProps={{
                    htmlInput: {
                        spellCheck: false,
                        maxLength: MAX_REFERENCE_LENGTH,
                        style: {fontFamily: "monospace"},
                    },
                }}
            />
            <Box>
                <Button
                    type="submit"
                    variant="outlined"
                    disabled={!finished || checking || !typed.trim()}
                >
                    {t(`${KEY}.check`)}
                </Button>
            </Box>
            {checking ? (
                <Typography role="status" variant="body2">
                    {t(`${KEY}.checking`)}
                </Typography>
            ) : null}
            {check ? (
                <Alert severity={SEVERITY[check.status]} role="status">
                    {t(messageOf(check))}
                </Alert>
            ) : null}
        </Stack>
    )
}

export interface TallyBallotInclusionDrawerProps extends TallyBallotInclusionProps {
    open: boolean
    onClose: () => void
}

/**
 * The inclusion check in a right-side drawer. Escape, the backdrop and the
 * close button close it; the check is only mounted while it is open, so
 * closing it forgets the question and its verdict, and an answer that
 * arrives later is dropped. Whoever opens it returns focus on close.
 */
export const TallyBallotInclusionDrawer: React.FC<TallyBallotInclusionDrawerProps> = ({
    open,
    onClose,
    ...check
}) => {
    const {t} = useTranslation()
    const titleId = useId()
    return (
        <Drawer
            anchor="right"
            open={open}
            onClose={onClose}
            disableRestoreFocus
            slotProps={{
                paper: {
                    "role": "dialog",
                    "aria-modal": true,
                    "aria-labelledby": titleId,
                    "sx": {width: {xs: "100%", sm: 520}, p: {xs: 2, sm: 3}},
                },
            }}
        >
            <Stack direction="row" sx={{alignItems: "flex-start", gap: 1, mb: 2}}>
                <Typography id={titleId} variant="h5" component="h2" sx={{flex: 1, minWidth: 0}}>
                    {t(`${KEY}.title`)}
                </Typography>
                <IconButton onClick={onClose} aria-label={t(`${KEY}.close`)}>
                    <CloseIcon />
                </IconButton>
            </Stack>
            {open ? (
                <TallyBallotInclusion
                    key={`${check.electionEventId}:${check.tallySessionId}`}
                    {...check}
                    autoFocus
                />
            ) : null}
        </Drawer>
    )
}
