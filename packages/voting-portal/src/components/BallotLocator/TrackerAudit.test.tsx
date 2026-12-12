// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {render, screen} from "@testing-library/react"
import "@testing-library/jest-dom"
import {TrackerAudit} from "./TrackerAudit"

jest.mock("react-i18next", () => ({
    useTranslation: () => ({t: (key: string) => key}),
}))

describe("the tracker's card for an audited ballot", () => {
    it("says it was opened only on the voter's device, and decodes nothing", () => {
        render(<TrackerAudit scanUrl="https://hub.example/audit" />)
        expect(screen.getByRole("status")).toHaveClass("tracker-audit-on-device")
        expect(screen.getByText("ballotLocator.audit.onDevice.title")).toBeVisible()
        expect(screen.getByText("ballotLocator.audit.onDevice.text")).toBeVisible()
    })

    it("links to the verifier's scan page", () => {
        render(<TrackerAudit scanUrl="https://hub.example/audit" />)
        expect(
            screen.getByRole("link", {name: "ballotLocator.audit.onDevice.link"})
        ).toHaveAttribute("href", "https://hub.example/audit")
    })

    it("shows no link without a verifier", () => {
        render(<TrackerAudit />)
        expect(screen.queryByRole("link")).toBeNull()
    })
})
