// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React, {useEffect, useRef, useState} from "react"
import {useTranslation} from "react-i18next"
import {Alert, Button, Stack, TextField, Typography} from "@mui/material"
import {
    checkBallotInclusion,
    noInclusionEvidence,
    type InclusionCheck,
    type InclusionLookup,
} from "@/services/TallyBallotInclusion"

const KEY = "tally.publicVerification.inclusion"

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
}

/**
 * Checks a voter's printed Ballot ID against the inputs this tally actually
 * counted. It shows only included, absent or why that cannot be said: never
 * the voter, the choices or any other ballot data.
 */
export const TallyBallotInclusion: React.FC<TallyBallotInclusionProps> = ({
    electionEventId,
    tallySessionId,
    finished,
    lookup = noInclusionEvidence,
}) => {
    const {t} = useTranslation()
    const [typed, setTyped] = useState("")
    const [checking, setChecking] = useState(false)
    const [check, setCheck] = useState<InclusionCheck | null>(null)
    const asked = useRef(0)

    // An answer that arrives after leaving the section, or after another
    // question, is dropped.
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
        const answer = await checkBallotInclusion(
            lookup,
            {electionEventId, tallySessionId},
            typed
        )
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
            <Typography variant="subtitle2">{t(`${KEY}.title`)}</Typography>
            <Typography variant="body2">{t(`${KEY}.description`)}</Typography>
            <Stack direction="row" spacing={2} alignItems="flex-start">
                <TextField
                    size="small"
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
                    inputProps={{spellCheck: false, maxLength: 32}}
                />
                <Button
                    type="submit"
                    variant="outlined"
                    disabled={!finished || checking || !typed.trim()}
                >
                    {t(`${KEY}.check`)}
                </Button>
            </Stack>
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
