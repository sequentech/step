// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {EVotingStatus, IElectionEventStatus} from "@sequentech/ui-core"

const VOTER_CAN_LOG_IN = [EVotingStatus.OPEN, EVotingStatus.PAUSED]

/** Key of the lookup table, written with the names of the values it joins. */
export const keyFormat = (mapping: {sources: string[]; separator: string}): string =>
    mapping.sources.map((source) => `<${source}>`).join(mapping.separator)

/** Whether voters may be voting in any channel, so a new area affects them. */
export const isVotingInProgress = (status?: IElectionEventStatus | null): boolean =>
    [
        status?.voting_status,
        status?.kiosk_voting_status,
        status?.early_voting_status,
        status?.telephone_voting_status,
    ].some((channel) => !!channel && VOTER_CAN_LOG_IN.includes(channel))
