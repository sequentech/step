// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {ITallyExecutionStatus} from "@/types/ceremonies"
import {styled} from "@mui/material/styles"
import {statusColor} from "@/resources/Tally/constants"
import {Chip, ChipProps} from "@mui/material"
import {theme} from "@sequentech/ui-essentials"

interface TrusteeItemsProps {
    status: string
    size?: ChipProps["size"]
}

const StyledChips = styled("div", {
    shouldForwardProp: (prop) => prop !== "size",
})<Pick<TrusteeItemsProps, "size">>(({size}) => ({
    display: "flex",
    padding: size === "small" ? 0 : "1px 7px",
    flexDirection: "row",
    alignItems: "center",
    gap: "4px",
}))

export const StatusChip: React.FC<TrusteeItemsProps> = (props) => {
    const {status, size} = props

    return (
        <StyledChips size={size}>
            <Chip
                size={size}
                sx={{
                    backgroundColor: statusColor(props.status ?? ITallyExecutionStatus.STARTED),
                    color: theme.palette.background.default,
                }}
                label={status?.length ? status.toUpperCase() : "-"}
            />
        </StyledChips>
    )
}
