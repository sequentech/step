// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {Box, Stack, Typography} from "@mui/material"
import {toBCP47} from "@sequentech/ui-core"
import {useTranslation} from "react-i18next"
import {translatedLabel} from "@/services/resultLabels"
import {ResultsManifest, ResultsSqliteDataset} from "@/types/results"

/** As wide as the content of the header of the portal. */
export const contentStyle = {width: "100%", maxWidth: "lg", mx: "auto", px: {xs: 2, lg: 1}}

interface ResultsPageHeaderProps {
    title: string
    manifest: ResultsManifest
    dataset: ResultsSqliteDataset
    locale: string
    children?: React.ReactNode
}

export const ResultsPageHeader: React.FC<ResultsPageHeaderProps> = ({
    title,
    manifest,
    dataset,
    locale,
    children,
}) => {
    const {t} = useTranslation()
    const eventName = translatedLabel(dataset.election_event[0], locale, "")

    return (
        <Box
            className="seq-results-page__header"
            sx={{
                bgcolor: "white",
                borderBottom: 1,
                borderColor: "divider",
                color: "brandColor",
                py: {xs: 3, md: 5},
            }}
        >
            <Stack
                direction={{xs: "column", md: "row"}}
                alignItems={{md: "flex-end"}}
                justifyContent="space-between"
                gap={2}
                sx={contentStyle}
            >
                <Box className="seq-results-page__intro">
                    {eventName && (
                        <Typography className="seq-results-page__event" sx={{fontWeight: 600}}>
                            {eventName}
                        </Typography>
                    )}
                    <Typography
                        className="seq-results-page__title"
                        component="h1"
                        variant="h3"
                        sx={{fontSize: {xs: 32, md: 44}, my: 1}}
                    >
                        {title}
                    </Typography>
                    <Typography className="seq-results-page__description">
                        {t("resultsPortal.publishedResultsDescription")}
                    </Typography>
                    {manifest.published_at && (
                        <Typography className="seq-results-page__published" variant="body2">
                            {t("resultsPortal.publishedOn", {
                                date: new Intl.DateTimeFormat(toBCP47(locale), {
                                    dateStyle: "long",
                                    timeStyle: "short",
                                }).format(new Date(manifest.published_at)),
                            })}
                        </Typography>
                    )}
                </Box>
                {children}
            </Stack>
        </Box>
    )
}
