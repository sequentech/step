/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {fireEvent, render, screen, waitFor} from "@testing-library/react"
import {ExportElectionMenu} from "./ExportElectionMenu"

jest.mock("@apollo/client", () => ({}))
jest.mock("@/components/StyledAppAtom", () => ({StyledAppAtom: "div"}))
jest.mock("@/queries/FetchDocument", () => ({}))
jest.mock("@/resources/Reports/ReportSigning", () => ({ReportRequestLinks: () => null}))
jest.mock("@/providers/SettingsContextProvider", () => ({
    SettingsContext: require("react").createContext({
        globalSettings: {ACTIVATE_MIRU_EXPORT: true},
    }),
}))
jest.mock("react-i18next", () => ({useTranslation: () => ({t: (key: string) => key})}))
jest.mock("@sequentech/ui-core", () => ({}))
jest.mock(
    "@sequentech/ui-essentials",
    () => ({theme: {palette: {primary: {dark: "black"}, white: "white"}}}),
    {virtual: true}
)
jest.mock("../MiruExport", () => ({MiruExport: () => "Areas"}))
jest.mock("./GeneratePdf", () => ({GeneratePDF: () => "PDF"}))
jest.mock("./GenerateReport", () => ({GenerateReport: () => "Ballot images"}))
jest.mock("./GenerateResultsXlsx", () => ({GenerateResultsXlsx: () => "XLSX"}))

test("lists the areas only while the menu is open, unlike the entries that download", async () => {
    render(
        React.createElement(ExportElectionMenu, {
            documentsList: [
                {documents: {html: "report"}, name: "Election", class_type: "election"},
            ],
            electionEventId: "event",
            electionId: "election",
            itemName: "Election",
            tallySessionId: "tally",
            onCreateTransmissionPackage: jest.fn(),
        })
    )
    // A PDF or report is generated and downloaded by its entry after the menu closes.
    const content = () => document.getElementById("menu-export-election")!.textContent
    expect(content()).toContain("PDF")
    expect(content()).toContain("Ballot images")
    expect(content()).not.toContain("Areas")

    fireEvent.click(screen.getByText("common.label.actions"))
    expect(content()).toContain("Areas")

    fireEvent.click(document.querySelector("#menu-export-election .MuiBackdrop-root")!)
    expect(content()).toContain("Areas")
    await waitFor(() => expect(content()).not.toContain("Areas"))
    expect(content()).toContain("PDF")
    expect(content()).toContain("Ballot images")
})
