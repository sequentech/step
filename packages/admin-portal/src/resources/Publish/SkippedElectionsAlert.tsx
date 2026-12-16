// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {Alert, AlertTitle, Box} from "@mui/material"
import {useTranslation} from "react-i18next"

/** Why the server left an election out of an event-wide change. */
export enum ESkippedElectionReason {
    /** With Seal at close, closed voting stays closed (VOTE-FREEZE). */
    BALLOT_BOX_SEAL_POLICY = "ballot-box-seal-policy",
    /** The event runs its own keys ceremonies and this election has none. */
    KEYS_CEREMONY_MISSING = "keys-ceremony-missing",
    /** The election's keys ceremony has no verified public key yet. */
    KEYS_CEREMONY_UNFINISHED = "keys-ceremony-unfinished",
    /** No active publication covers the election, so voting doesn't open there. */
    NO_PUBLISHED_BALLOTS = "no-published-ballots",
}

/** The event-wide change that left the elections out. */
export enum ESkippedElectionsVariant {
    /** An event-wide Start or Resume left them as they were. */
    VOTING_STATUS_CHANGE = "voting-status-change",
    /** An event publication doesn't carry them. */
    PUBLICATION = "publication",
}

export interface ISkippedElection {
    election_id: string
    election_name?: string | null
    reason: string
}

type TTranslate = (key: string, options?: Record<string, unknown>) => string

const REASON_TEXT_KEYS: Record<ESkippedElectionReason, string> = {
    [ESkippedElectionReason.BALLOT_BOX_SEAL_POLICY]: "publish.skippedElections.ballotBoxSealPolicy",
    [ESkippedElectionReason.KEYS_CEREMONY_MISSING]: "publish.skippedElections.keysCeremonyMissing",
    [ESkippedElectionReason.KEYS_CEREMONY_UNFINISHED]:
        "publish.skippedElections.keysCeremonyUnfinished",
    [ESkippedElectionReason.NO_PUBLISHED_BALLOTS]: "publish.skippedElections.noPublishedBallots",
}

const TITLE_KEYS: Record<ESkippedElectionsVariant, string> = {
    [ESkippedElectionsVariant.VOTING_STATUS_CHANGE]: "publish.skippedElections.title",
    [ESkippedElectionsVariant.PUBLICATION]: "publish.skippedElections.publicationTitle",
}

const isKnownReason = (reason: string): reason is ESkippedElectionReason =>
    Object.values<string>(ESkippedElectionReason).includes(reason)

/** The explanation of one skipped election, in the viewer's language. */
export const skippedElectionText = (
    t: TTranslate,
    {election_id, election_name, reason}: ISkippedElection
): string => {
    const name = election_name || election_id
    return isKnownReason(reason)
        ? t(REASON_TEXT_KEYS[reason], {name})
        : t("publish.skippedElections.other", {name, reason})
}

/** The heading of the list, for the change that left the elections out. */
export const skippedElectionsTitle = (
    t: TTranslate,
    variant: ESkippedElectionsVariant,
    count: number
): string => t(TITLE_KEYS[variant], {count})

/**
 * The elections an event-wide change left out, each with the server's
 * reason, until the administrator dismisses the list.
 */
export const SkippedElectionsAlert: React.FC<{
    skipped: ISkippedElection[]
    onClose: () => void
    variant?: ESkippedElectionsVariant
}> = ({skipped, onClose, variant = ESkippedElectionsVariant.VOTING_STATUS_CHANGE}) => {
    const {t} = useTranslation()
    if (!skipped.length) return null
    return (
        <Alert
            severity="info"
            onClose={onClose}
            closeText={t("publish.skippedElections.dismiss")}
            sx={{mb: 2}}
        >
            <AlertTitle>{skippedElectionsTitle(t, variant, skipped.length)}</AlertTitle>
            <Box component="ul" sx={{m: 0, pl: 2}}>
                {skipped.map((election) => (
                    <li key={election.election_id}>{skippedElectionText(t, election)}</li>
                ))}
            </Box>
        </Alert>
    )
}
