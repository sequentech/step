// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {Chip, ChipProps} from "@mui/material"
import ScienceOutlinedIcon from "@mui/icons-material/ScienceOutlined"
import {useTranslation} from "react-i18next"

const emphasis = {
    "bgcolor": "warning.light",
    "color": "common.black",
    "fontWeight": 600,
    "& .MuiChip-icon": {color: "inherit"},
}

export const LocalProviderBadge: React.FC<Pick<ChipProps, "id" | "sx">> = ({id, sx}) => {
    const {t} = useTranslation()
    return (
        <Chip
            component="span"
            id={id}
            sx={Array.isArray(sx) ? [emphasis, ...sx] : [emphasis, sx ?? {}]}
            size="small"
            color="warning"
            icon={<ScienceOutlinedIcon />}
            label={t("messaging.providerChoice.local")}
        />
    )
}
