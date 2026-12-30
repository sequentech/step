// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useId, useState} from "react"
import {Box, Button, Typography} from "@mui/material"
import {downloadBlob} from "@sequentech/ui-core"
import {useTranslation} from "react-i18next"
import {Cell, fileText, ResultsFileFormat} from "@/services/resultsFile"

const MEDIA_TYPES = {
    [ResultsFileFormat.CSV]: "text/csv;charset=utf-8",
    [ResultsFileFormat.TXT]: "text/plain;charset=utf-8",
}

interface ResultsDownloadProps {
    /** Without its extension. */
    fileName: string
    readTable: () => Promise<Cell[][]>
    onFail: () => void
}

/** Buttons to save the results as a file, which is only prepared when it is asked for. */
export const ResultsDownload: React.FC<ResultsDownloadProps> = ({fileName, readTable, onFail}) => {
    const {t} = useTranslation()
    const titleId = useId()
    const [isPreparing, setIsPreparing] = useState(false)
    const [hasFailed, setHasFailed] = useState(false)

    const save = async (format: ResultsFileFormat) => {
        setIsPreparing(true)
        setHasFailed(false)
        try {
            const text = fileText(await readTable(), format)
            await downloadBlob(
                new Blob([text], {type: MEDIA_TYPES[format]}),
                `${fileName}.${format}`
            )
        } catch (error) {
            console.warn("Unable to prepare the file with the results", error)
            setHasFailed(true)
            onFail()
        }
        setIsPreparing(false)
    }

    return (
        <Box
            className="seq-results-download"
            role="group"
            aria-labelledby={titleId}
            sx={{display: "flex", flexWrap: "wrap", alignItems: "center", gap: 1}}
        >
            <Typography
                id={titleId}
                className="seq-results-download__title"
                variant="body2"
                color="text.secondary"
            >
                {t("resultsPortal.download.title")}
            </Typography>
            {Object.values(ResultsFileFormat).map((format) => (
                <Button
                    key={format}
                    className={`seq-results-download__button seq-results-download__button--${format}`}
                    variant="secondary"
                    disabled={isPreparing}
                    onClick={() => void save(format)}
                    sx={{minHeight: 36, borderRadius: 1}}
                >
                    {format.toUpperCase()}
                </Button>
            ))}
            {hasFailed && (
                <Typography
                    className="seq-results-download__error"
                    role="alert"
                    variant="body2"
                    color="error"
                    sx={{width: "100%"}}
                >
                    {t("resultsPortal.state.loadErrorMessage")}
                </Typography>
            )}
        </Box>
    )
}
