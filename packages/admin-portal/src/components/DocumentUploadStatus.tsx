// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {Alert, Box, CircularProgress, Typography} from "@mui/material"
import {useTranslation} from "react-i18next"
import {DocumentUploadState} from "@/hooks/useDocumentUpload"

/** Goes next to the `DropFile` of an upload: its progress, or why it failed. */
export const DocumentUploadStatus: React.FC<{state: DocumentUploadState}> = ({state}) => {
    const {t} = useTranslation()

    return (
        <Box sx={{width: "100%"}} aria-live="polite">
            {state.stage ? (
                <Box
                    className="document-upload-stage"
                    sx={{display: "flex", alignItems: "center", gap: 1, marginY: 1}}
                >
                    <CircularProgress size={18} />
                    <Typography variant="body2">
                        {t(`documentUpload.stage.${state.stage}`)}
                    </Typography>
                </Box>
            ) : null}
            {state.failure ? (
                <Alert className="document-upload-failure" severity="error" sx={{marginY: 1}}>
                    {t(`documentUpload.error.${state.failure}`)}
                </Alert>
            ) : null}
        </Box>
    )
}
