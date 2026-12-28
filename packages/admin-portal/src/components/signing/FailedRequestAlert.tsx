// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {useTranslation} from "react-i18next"
import {Alert, Box} from "@mui/material"
import {refusalReasons} from "@/lib/signing/status"

/** A failed request: the reasons its action was refused, or that the log has the details. */
export const FailedRequestAlert: React.FC<{result: Record<string, unknown> | null}> = ({
    result,
}) => {
    const {t} = useTranslation()
    const reasons = refusalReasons(result)
    if (reasons.length === 0) {
        return <Alert severity="error">{t("signing.widget.panel.failed")}</Alert>
    }
    return (
        <Alert severity="error" data-testid="signing-request-refused">
            {t("signing.widget.panel.refused")}
            <Box component="ul" sx={{m: 0, mt: 1, pl: 2.5, overflowWrap: "anywhere"}}>
                {reasons.map((reason, index) => (
                    <li key={`${index}:${reason}`}>{reason}</li>
                ))}
            </Box>
        </Alert>
    )
}
