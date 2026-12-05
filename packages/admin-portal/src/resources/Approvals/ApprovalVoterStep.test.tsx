/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {render, screen, within} from "@testing-library/react"
import "@testing-library/jest-dom"
import i18next from "i18next"
import {I18nextProvider, initReactI18next} from "react-i18next"
import en from "@/translations/en"
import {humanizeField} from "./approvalMatrix"
import {ApprovalVoterStep} from "./ApprovalVoterStep"
import {
    IApplication,
    IRegistryVoter,
    jointNames,
    applicantData,
    rankCandidates,
} from "./approvalReview"

// PQRI Annex A (Bid Bulletin No. 1, p. 87): First name, Middle name, Last name, Birthday and
// Post are five rows. Synthetic values only.
const COMPARED = ["firstName", "middleName", "lastName", "dateOfBirth", "embassy"]

const i18n = i18next.createInstance()

beforeAll(async () => {
    await i18n.use(initReactI18next).init({
        lng: "en",
        defaultNS: "translations",
        resources: {en},
        interpolation: {escapeValue: false},
    })
})

const voter: IRegistryVoter = {
    id: "voter-1",
    username: "voter.one",
    first_name: "Juan",
    last_name: "Dela Cruz",
    attributes: {middleName: ["N/A"], dateOfBirth: ["1990-01-01"], embassy: ["Tokyo PE"]},
}

const renderStep = (applicant_data: Record<string, string>) => {
    const application: IApplication = {applicant_data}
    const candidates = rankCandidates(application, [voter], COMPARED, [])
    render(
        <I18nextProvider i18n={i18n}>
            <ApprovalVoterStep
                candidates={candidates}
                comparedFields={COMPARED}
                fieldLabel={(field) => humanizeField(field)}
                chosen="voter-1"
                onChoose={() => undefined}
                search=""
                onSearch={() => undefined}
                loading={false}
                failed={false}
                jointNames={jointNames(applicantData(application))}
                readOnly
                application={application}
            />
        </I18nextProvider>
    )
    return screen.getAllByRole("row").slice(1)
}

const base = {
    "firstName": "JUAN",
    "lastName": "DELA CRUZ",
    "dateOfBirth": "1990-01-01",
    "embassy": "Tokyo PE",
    "sequent.read-only.id-card-type": "philippinePassport",
}

it("shows the middle name viz-ocr read as its own row, with its tier", () => {
    const rows = renderStep({
        ...base,
        middleName: "",
        middleNameOcrPresent: "false",
        middleNameOcrTier: "A",
    })
    expect(rows).toHaveLength(5)
    const middle = rows[1]
    expect(within(middle).getByText("Read from the passport (tier A)")).toBeInTheDocument()
    expect(within(middle).getByText("N/A")).toBeInTheDocument()
    expect(within(middle).getByText("Same")).toBeInTheDocument()
})

it("shows a Middle name row as not compared when the passport's wasn't read", () => {
    const rows = renderStep({...base, middleName: ""})
    expect(rows).toHaveLength(5)
    expect(within(rows[1]).getByText("Not read from the passport")).toBeInTheDocument()
    expect(within(rows[1]).getByText("Not compared")).toBeInTheDocument()
})
