// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {useTranslation} from "react-i18next"
import {Box} from "@mui/material"
import {styled} from "@mui/material/styles"
import {EFieldMatch, FieldLabel} from "./approvalMatrix"
import {IDecisionDetails} from "./approvalReview"
import {Help} from "./approvalStyles"

const RecordedTable = styled("table")({
    "width": "100%",
    "borderCollapse": "collapse",
    "border": "1px solid #E3E7EF",
    "fontSize": "14px",
    "& th, & td": {
        padding: "8px 16px",
        borderBottom: "1px solid #E3E7EF",
        textAlign: "left",
    },
    "& th": {width: "40%", fontWeight: 600},
    "& tr[data-same='false']": {background: "#FFF6E0"},
})

export interface ApprovalRecordedComparisonProps {
    decision: IDecisionDetails
    comparedFields: string[]
    fieldLabel: FieldLabel
    /** When the rules decided: the enrollment's date, written out. */
    decidedAt: string
    /** What the rules decided, such as "Last rule of version 1 · Reject". */
    outcome: string
}

/**
 * What the approval rules saw when they decided the enrollment: the comparison recorded
 * with the decision, which the registry may no longer agree with.
 */
export const ApprovalRecordedComparison: React.FC<ApprovalRecordedComparisonProps> = ({
    decision,
    comparedFields,
    fieldLabel,
    decidedAt,
    outcome,
}) => {
    const {t} = useTranslation()
    const yesNo = (value: boolean) => t(`approvalsScreen.matrix.dialog.${value ? "yes" : "no"}`)
    const result = (field: string) => {
        const value = decision.fields[field]
        return value === EFieldMatch.MATCHES
            ? t("approvalsScreen.review.same")
            : value === EFieldMatch.DIFFERS
              ? t("approvalsScreen.review.differs")
              : t("approvalsScreen.matrix.example.notRecorded")
    }
    return (
        <Box component="section" aria-labelledby="approval-recorded" sx={{marginBottom: "24px"}}>
            <Box component="h4" id="approval-recorded" sx={{margin: "0 0 8px", fontSize: "15px"}}>
                {t("approvalsScreen.review.recorded.title", {date: decidedAt})}
            </Box>
            <Help>{t("approvalsScreen.review.recorded.help")}</Help>
            <RecordedTable>
                <tbody>
                    <tr>
                        <th scope="row">{t("approvalsScreen.review.recorded.decided")}</th>
                        <td>{outcome}</td>
                    </tr>
                    <tr>
                        <th scope="row">{t("approvalsScreen.matrix.dialog.voterFound")}</th>
                        <td>{yesNo(decision.voterFound)}</td>
                    </tr>
                    <tr>
                        <th scope="row">{t("approvalsScreen.matrix.dialog.alreadyEnrolled")}</th>
                        <td>{yesNo(decision.voterFound && decision.alreadyEnrolled)}</td>
                    </tr>
                    {decision.voterFound &&
                        comparedFields.map((field) => (
                            <tr
                                key={field}
                                data-same={decision.fields[field] !== EFieldMatch.DIFFERS}
                            >
                                <th scope="row">{fieldLabel(field)}</th>
                                <td>{result(field)}</td>
                            </tr>
                        ))}
                </tbody>
            </RecordedTable>
        </Box>
    )
}
