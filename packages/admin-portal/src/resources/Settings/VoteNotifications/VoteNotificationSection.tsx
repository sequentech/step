// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {Box, Paper, Typography} from "@mui/material"

interface VoteNotificationSectionProps {
    title: string
    description?: string
    action?: React.ReactNode
    children: React.ReactNode
}

export const VoteNotificationSection: React.FC<VoteNotificationSectionProps> = ({
    title,
    description,
    action,
    children,
}) => (
    <Paper variant="outlined" sx={{p: 3, borderRadius: 2}}>
        <Box
            sx={{
                display: "flex",
                alignItems: "flex-start",
                justifyContent: "space-between",
                gap: 2,
                flexWrap: "wrap",
                mb: 2,
            }}
        >
            <Box sx={{flex: "1 1 320px"}}>
                <Typography variant="h6" component="h3" sx={{m: 0}}>
                    {title}
                </Typography>
                {description ? (
                    <Typography variant="body2" color="text.secondary">
                        {description}
                    </Typography>
                ) : null}
            </Box>
            {action}
        </Box>
        <Box sx={{display: "flex", flexDirection: "column", gap: 2}}>{children}</Box>
    </Paper>
)
