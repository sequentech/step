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
import {IApplication, IRegistryVoter, rankCandidates} from "./approvalReview"
import {ERegistryLookup} from "./registryLookup"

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

const renderStep = (applicant_data: Record<string, string>, registered = voter) => {
    const application: IApplication = {applicant_data}
    const candidates = rankCandidates(application, [registered], COMPARED, [])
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
                lookup={ERegistryLookup.DONE}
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

it("compares the middle name a passport doesn't give with the registry's on its own row", () => {
    const santos = {...voter, attributes: {...voter.attributes, middleName: ["Santos"]}}
    const rows = renderStep({...base, middleName: ""}, santos)
    expect(rows.map((row) => row.textContent)).toEqual([
        "First NameJUANJuanSame",
        "Middle Name—SantosDifferent",
        "Last NameDELA CRUZDela CruzSame",
        "Date Of BirthJan 1, 1990Jan 1, 1990Same",
        "EmbassyTokyo PETokyo PESame",
    ])
    expect(rows[1]).toHaveAttribute("data-same", "false")
    expect(screen.queryByText("Not compared")).toBeNull()
    expect(screen.queryByText(/together|first name alone/)).toBeNull()
    expect(
        screen.getByText("Names ignore capital letters, accents and hyphens.")
    ).toBeInTheDocument()
})

it.each([
    ["a driver's license", "driversLicense"],
    ["a seafarer's book", "seamanBook"],
])("compares the first and the middle name of %s on rows of their own", (_, document) => {
    const santos = {...voter, attributes: {...voter.attributes, middleName: ["Santos"]}}
    const rows = renderStep(
        {
            ...base,
            "firstName": "Juan",
            "middleName": "Santos",
            "sequent.read-only.id-card-type": document,
        },
        santos
    )
    expect(rows).toHaveLength(5)
    expect(rows[0]).toHaveTextContent("First NameJuanJuanSame")
    expect(rows[1]).toHaveTextContent("Middle NameSantosSantosSame")
    expect(screen.queryByRole("rowheader", {name: /and Middle Name/})).toBeNull()
})

describe("when the registry finds nobody", () => {
    const NO_MATCH = "No voter in the registry matches. Try searching by name or email."
    const renderEmpty = (lookup: ERegistryLookup) =>
        render(
            <I18nextProvider i18n={i18n}>
                <ApprovalVoterStep
                    candidates={[]}
                    comparedFields={COMPARED}
                    fieldLabel={(field) => humanizeField(field)}
                    chosen={null}
                    onChoose={() => undefined}
                    search=""
                    onSearch={() => undefined}
                    lookup={lookup}
                />
            </I18nextProvider>
        )

    it("says no voter matches once the lookup is done", () => {
        renderEmpty(ERegistryLookup.DONE)
        expect(screen.getByText(NO_MATCH)).toBeInTheDocument()
    })

    it("says the enrollment's Post is out of the reviewer's reach", () => {
        renderEmpty(ERegistryLookup.OUT_OF_REACH)
        expect(screen.getByRole("status")).toHaveTextContent(
            "Your permission labels don't reach this enrollment's Post, so its voters can't be looked up in the registry."
        )
        expect(screen.queryByText(NO_MATCH)).toBeNull()
    })

    it("says the lookup failed", () => {
        renderEmpty(ERegistryLookup.FAILED)
        expect(screen.getByRole("alert")).toHaveTextContent("The registry could not be searched.")
        expect(screen.queryByText(NO_MATCH)).toBeNull()
    })

    it("shows the lookup going on", () => {
        renderEmpty(ERegistryLookup.LOADING)
        expect(
            screen.getByRole("progressbar", {name: "Looking in the registry"})
        ).toBeInTheDocument()
        expect(screen.queryByText(NO_MATCH)).toBeNull()
    })
})
