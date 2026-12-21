// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useEffect, useState} from "react"
import {Alert, Stack, Typography} from "@mui/material"
import {useTranslation} from "react-i18next"
import {EVotingStatus} from "@sequentech/ui-core"
import type {IRetainedSignedClose} from "@/types/lifecycle"
import {electionSealChannels} from "@/services/sealOnStop"
import {useTimeZoneService} from "./timeZoneService"

/** The columns of a Post that tell which of its channels a signed close still closes. */
export interface IRetainedCloseElection {
    status?: unknown
    voting_channels?: unknown
}

/**
 * The channels `close` still closes at `election`: those the Post enables,
 * within the close's channels, that aren't CLOSED. A channel that never
 * started counts, since the close would stop it if it opened later.
 */
export const pendingSignedCloseChannels = (
    close: Pick<IRetainedSignedClose, "channels">,
    election: IRetainedCloseElection
): Array<string> =>
    electionSealChannels(election)
        .filter(
            ({channel, enabled, status}) =>
                enabled &&
                status !== EVotingStatus.CLOSED &&
                (close.channels == null || close.channels.includes(channel))
        )
        .map(({channel}) => channel)

export interface IShownRetainedClose {
    close: IRetainedSignedClose
    /** The channels a pending close still closes; empty once it was processed. */
    channels: Array<string>
}

/**
 * The retained closes worth a notice: every processed one, as a record, and
 * a pending one only while a channel it covers is still open, or yet to
 * open, at its Post. A Post that hasn't loaded shows none.
 */
export const shownRetainedCloses = (
    closes: ReadonlyArray<IRetainedSignedClose>,
    electionOf: (electionId: string) => IRetainedCloseElection | undefined
): Array<IShownRetainedClose> =>
    closes.flatMap((close) => {
        if (close.fired_at) return [{close, channels: []}]
        const election = electionOf(close.election_id)
        const channels = election ? pendingSignedCloseChannels(close, election) : []
        return channels.length ? [{close, channels}] : []
    })

/** Display the signed instant, never the editable row's replacement wall time. */
export const RetainedSignedCloseNotice: React.FC<{
    close: IRetainedSignedClose
    /** The channels it still closes at the Post, from [`pendingSignedCloseChannels`]. */
    channels: ReadonlyArray<string>
    zone: string
    electionName: string
    now?: number
}> = ({close, channels, zone, electionName, now = Date.now()}) => {
    const {t} = useTranslation()
    const service = useTimeZoneService()
    const signed = {
        time: service.formatDateTimeZone(close.scheduled_at, zone, service.text),
        code: close.authorized_by.code,
        signers: close.authorized_by.signers.join(", "),
    }
    const withSigners = close.authorized_by.signers.length > 0
    const testId = `retained-close-${close.scheduled_event_id}-${close.election_id}`
    if (close.fired_at) {
        return (
            <Alert severity="info" data-testid={testId}>
                <Typography component="h3" variant="body2" sx={{fontWeight: 600}}>
                    {t("lifecycle.signedClose.processed", {
                        time: service.formatDateTimeZone(close.fired_at, zone, service.text),
                    })}
                </Typography>
                <Typography variant="body2">
                    {t(
                        withSigners
                            ? "lifecycle.signedClose.result"
                            : "lifecycle.signedClose.resultNoSigners",
                        signed
                    )}
                </Typography>
            </Alert>
        )
    }
    return (
        <Alert severity="warning" data-testid={testId}>
            <Typography component="h3" variant="body2" sx={{fontWeight: 600}}>
                {t("lifecycle.signedClose.title", {election: electionName})}
            </Typography>
            <Typography variant="body2">
                {t(
                    withSigners
                        ? "lifecycle.signedClose.notice"
                        : "lifecycle.signedClose.noticeNoSigners",
                    signed
                )}
            </Typography>
            <Typography variant="body2">
                {t("lifecycle.signedClose.channels", {
                    channels: channels
                        .map((channel) => t(`common.channel.${channel.toLowerCase()}`))
                        .join(", "),
                })}
            </Typography>
            {Date.parse(close.scheduled_at) <= now ? (
                <Typography variant="body2">{t("lifecycle.signedClose.reached")}</Typography>
            ) : null}
        </Alert>
    )
}

export const RetainedSignedCloses: React.FC<{
    closes: ReadonlyArray<IRetainedSignedClose>
    /** The Post of each close, whose status and channels decide whether it shows. */
    electionOf: (electionId: string) => IRetainedCloseElection | undefined
    zoneOf: (electionId: string) => string
    nameOf: (electionId: string) => string
    unavailable?: boolean
}> = ({closes, electionOf, zoneOf, nameOf, unavailable = false}) => {
    const {t} = useTranslation()
    const [now, setNow] = useState(Date.now)
    const shown = shownRetainedCloses(closes, electionOf)
    const pending = shown.some(({close}) => !close.fired_at)
    useEffect(() => {
        if (!pending) return
        const timer = setInterval(() => setNow(Date.now()), 15_000)
        return () => clearInterval(timer)
    }, [pending])
    if (!shown.length && !unavailable) return null
    return (
        <Stack spacing={1} data-testid="retained-signed-closes">
            {unavailable ? (
                <Alert severity="warning">{t("lifecycle.signedClose.unavailable")}</Alert>
            ) : null}
            {shown
                .sort((a, b) => Date.parse(a.close.scheduled_at) - Date.parse(b.close.scheduled_at))
                .map(({close, channels}) => (
                    <RetainedSignedCloseNotice
                        key={`${close.scheduled_event_id}:${close.election_id}:${close.fingerprint}`}
                        close={close}
                        channels={channels}
                        zone={zoneOf(close.election_id)}
                        electionName={nameOf(close.election_id)}
                        now={now}
                    />
                ))}
        </Stack>
    )
}
