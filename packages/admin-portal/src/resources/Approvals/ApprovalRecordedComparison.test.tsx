/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {render, screen} from "@testing-library/react"
import "@testing-library/jest-dom"
import i18next from "i18next"
import {I18nextProvider, initReactI18next} from "react-i18next"
import en from "@/translations/en"
import {ApprovalRecordedComparison} from "./ApprovalRecordedComparison"
import {EFieldMatch, EIdentityMethod, humanizeField} from "./approvalMatrix"
import type {IDecisionDetails} from "./approvalReview"

const COMPARED = ["firstName", "middleName", "lastName"]

const i18n = i18next.createInstance()

beforeAll(async () => {
    await i18n.use(initReactI18next).init({
        lng: "en",
        defaultNS: "translations",
        resources: {en},
        interpolation: {escapeValue: false},
    })
})

const decision = (fields: Record<string, EFieldMatch>): IDecisionDetails => ({
    matrixVersion: 1,
    rule: null,
    conditions: {},
    identity: EIdentityMethod.VERIFIED,
    voterFound: true,
    alreadyEnrolled: false,
    approvedVoters: 0,
    fields,
})

const renderRecorded = (fields: Record<string, EFieldMatch>) => {
    render(
        <I18nextProvider i18n={i18n}>
            <ApprovalRecordedComparison
                decision={decision(fields)}
                comparedFields={COMPARED}
                fieldLabel={humanizeField}
                decidedAt="Jan 5, 2026, 10:00 AM"
                outcome="Last rule of matrix version 1 · Send to a person"
            />
        </I18nextProvider>
    )
    return (name: string) => screen.getByRole("rowheader", {name}).closest("tr")
}

it("lists the first and the middle name on rows of their own", () => {
    const row = renderRecorded({
        firstName: EFieldMatch.MATCHES,
        middleName: EFieldMatch.DIFFERS,
        lastName: EFieldMatch.MATCHES,
    })
    expect(row("First Name")).toHaveTextContent("Same")
    expect(row("Middle Name")).toHaveTextContent("Different")
    expect(row("Middle Name")).toHaveAttribute("data-same", "false")
    expect(screen.queryByRole("rowheader", {name: /and Middle Name/})).toBeNull()
})

it("shows the middle name of a decision that didn't record it as not recorded", () => {
    const row = renderRecorded({firstName: EFieldMatch.MATCHES, lastName: EFieldMatch.MATCHES})
    expect(row("First Name")).toHaveTextContent("Same")
    expect(row("Middle Name")).toHaveTextContent("Not recorded")
})
