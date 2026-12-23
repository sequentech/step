// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {Chip, ChipProps, Tooltip} from "@mui/material"
import ScienceOutlinedIcon from "@mui/icons-material/ScienceOutlined"
import {useTranslation} from "react-i18next"
import {ELocalProviderReason, localProviderReason} from "@/services/messaging"
import {IMessagingAccount, IMessagingProviderDeployment} from "@/types/messaging"

const emphasis = {
    "bgcolor": "warning.light",
    "color": "common.black",
    "fontWeight": 600,
    "& .MuiChip-icon": {color: "inherit"},
}

interface LocalProviderBadgeProps extends Pick<ChipProps, "id" | "sx"> {
    reason?: ELocalProviderReason
}

export const LocalProviderBadge: React.FC<LocalProviderBadgeProps> = ({id, sx, reason}) => {
    const {t} = useTranslation()
    const badge = (
        <Chip
            component="span"
            id={id}
            tabIndex={reason ? 0 : undefined}
            sx={Array.isArray(sx) ? [emphasis, ...sx] : [emphasis, sx ?? {}]}
            size="small"
            color="warning"
            icon={<ScienceOutlinedIcon />}
            label={t("messaging.providerChoice.local")}
        />
    )
    return reason ? (
        <Tooltip describeChild title={t(`messaging.providerChoice.${reason}`)}>
            {badge}
        </Tooltip>
    ) : (
        badge
    )
}

export const AccountLocalProviderBadge: React.FC<
    Pick<LocalProviderBadgeProps, "id" | "sx"> & {
        account: Pick<IMessagingAccount, "sender" | "provider_deployment">
        deployment?: IMessagingProviderDeployment
    }
> = ({account, deployment = account.provider_deployment, ...props}) => {
    const reason = localProviderReason(account.sender, deployment)
    return reason ? <LocalProviderBadge {...props} reason={reason} /> : null
}
