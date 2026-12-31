/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {act, render, screen} from "@testing-library/react"
import {ETallyType} from "@/types/ceremonies"
import {IMiruTransmissionPackageData} from "@/types/miru"
import {
    ElectionEventTallyContextProvider,
    shouldResetTallyView,
    useElectionEventTallyStore,
} from "@/providers/ElectionEventTallyProvider"
import {EditElectionEventTally} from "./EditElectionEventTally"

jest.mock("../Tally/ListTally", () => ({
    ListTally: () => require("react").createElement("div", null, "tally-list"),
}))
jest.mock("../Tally/TallyCeremony", () => ({
    TallyCeremony: () => require("react").createElement("div", null, "tally-wizard"),
}))
jest.mock("../Tally/TallyCeremonyTrustees", () => ({
    TallyCeremonyTrustees: () =>
        require("react").createElement("div", null, "tally-trustee-wizard"),
}))
jest.mock("@/components/MiruExportWizard", () => ({
    MiruExportWizard: () => require("react").createElement("div", null, "miru-wizard"),
}))

const miruExport: IMiruTransmissionPackageData = {
    election_id: "election-1",
    area_id: "area-1",
    servers: [],
    documents: [],
    logs: [],
    threshold: 1,
}

let store: ReturnType<typeof useElectionEventTallyStore>

const StoreProbe: React.FC = () => {
    store = useElectionEventTallyStore()
    return null
}

const renderTally = () =>
    render(
        React.createElement(
            ElectionEventTallyContextProvider,
            null,
            React.createElement(StoreProbe),
            React.createElement(EditElectionEventTally)
        )
    )

describe("EditElectionEventTally", () => {
    it("shows the tally list by default", () => {
        renderTally()
        expect(screen.getByText("tally-list")).toBeTruthy()
    })

    it.each([
        ["a tally creation was started", () => store.setCreatingFlag(ETallyType.ELECTORAL_RESULTS)],
        [
            "an initialization report was started",
            () => store.setCreatingFlag(ETallyType.INITIALIZATION_REPORT),
        ],
        ["a ceremony was created but not started", () => store.setCreatedFlag(true)],
        ["a tally session is open", () => store.setTallyId("tally-1")],
        ["a trustee tally session is open", () => store.setTallyId("tally-1", true)],
        ["a MIRU export is open", () => store.setSelectedTallySessionData(miruExport)],
    ])("returns to the tally list after resetTallyView when %s", (_name, openWizard) => {
        renderTally()

        act(() => openWizard())
        expect(screen.queryByText("tally-list")).toBeNull()

        act(() => store.resetTallyView())
        expect(screen.getByText("tally-list")).toBeTruthy()
    })

    it("keeps the wizard when only the tally id is cleared", () => {
        renderTally()

        act(() => store.setCreatingFlag(ETallyType.ELECTORAL_RESULTS))
        act(() => store.setTallyId(null))
        expect(screen.getByText("tally-wizard")).toBeTruthy()
    })
})

describe("shouldResetTallyView", () => {
    it("goes back to the list when no tally session is open", () => {
        expect(shouldResetTallyView({tallyId: null, isTallyTabActive: false})).toBe(true)
        expect(shouldResetTallyView({tallyId: null, isTallyTabActive: true})).toBe(true)
    })

    it("returns to an open tally session when coming from another tab", () => {
        expect(shouldResetTallyView({tallyId: "tally-1", isTallyTabActive: false})).toBe(false)
    })

    it("goes back to the list when the Tally tab is clicked while on it", () => {
        expect(shouldResetTallyView({tallyId: "tally-1", isTallyTabActive: true})).toBe(true)
    })
})
