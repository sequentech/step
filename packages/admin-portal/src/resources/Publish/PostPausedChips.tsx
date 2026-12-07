// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {Chip, Stack, SxProps, Theme} from "@mui/material"
import {getContrastRatio} from "@mui/material/styles"
import {useTranslation} from "react-i18next"
import {EVotingStatus, IElectionEventStatus, IElectionStatus} from "@sequentech/ui-core"

/** Where a Post's voting is paused: at the Post, or at the event while the Post is open. */
export enum EPostPause {
    POST = "post",
    EVENT = "event",
}

/** The online and the kiosk channel. */
const CHANNEL_STATUSES = ["voting_status", "kiosk_voting_status"] as const

export const postPauses = (
    electionStatus?: Partial<IElectionStatus> | null,
    eventStatus?: Partial<IElectionEventStatus> | null
): EPostPause[] => {
    const pauses: EPostPause[] = []
    if (CHANNEL_STATUSES.some((field) => electionStatus?.[field] === EVotingStatus.PAUSED)) {
        pauses.push(EPostPause.POST)
    }
    if (
        CHANNEL_STATUSES.some(
            (field) =>
                electionStatus?.[field] === EVotingStatus.OPEN &&
                eventStatus?.[field] === EVotingStatus.PAUSED
        )
    ) {
        pauses.push(EPostPause.EVENT)
    }
    return pauses
}

export const PostPausedChips: React.FC<{
    electionStatus?: Partial<IElectionStatus> | null
    eventStatus?: Partial<IElectionEventStatus> | null
    sx?: SxProps<Theme>
}> = ({electionStatus, eventStatus, sx}) => {
    const {t} = useTranslation()
    const pauses = postPauses(electionStatus, eventStatus)
    if (!pauses.length) return null
    return (
        <Stack
            direction="row"
            gap={1}
            sx={[{flexWrap: "wrap"}, ...(Array.isArray(sx) ? sx : [sx])]}
            className="post-paused-chips"
        >
            {pauses.map((pause) => (
                <Chip
                    key={pause}
                    size="small"
                    color="warning"
                    sx={({palette}) => {
                        const {black, white} = palette.common
                        const background = palette.warning.main
                        return {
                            color:
                                getContrastRatio(background, black) >=
                                getContrastRatio(background, white)
                                    ? black
                                    : white,
                        }
                    }}
                    className={`post-paused-${pause}`}
                    label={t(`publish.postPaused.${pause}`)}
                />
            ))}
        </Stack>
    )
}
