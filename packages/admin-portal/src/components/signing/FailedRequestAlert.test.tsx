/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {render, screen} from "@testing-library/react"
import {FailedRequestAlert} from "./FailedRequestAlert"

jest.mock("react-i18next", () => ({
    useTranslation: () => ({t: (key: string) => key}),
}))

const failure = (error: Record<string, unknown>) => ({error})

it("lists each reason the action was refused for", () => {
    render(
        <FailedRequestAlert
            result={failure({
                code: "tally-invalid",
                message: "The action could not run.",
                reasons: ["the first reason", "the second reason"],
            })}
        />
    )
    expect(screen.getByText("signing.widget.panel.refused")).toBeTruthy()
    const items = screen.getAllByRole("listitem").map((item) => item.textContent)
    expect(items).toEqual(["the first reason", "the second reason"])
})

it.each([
    ["no reasons", failure({code: "tally-invalid", message: "The action could not run."})],
    ["empty reasons", failure({code: "tally-invalid", reasons: []})],
    ["no result", null],
])("says only that the action failed with %s", (_, result) => {
    render(<FailedRequestAlert result={result} />)
    expect(screen.getByText("signing.widget.panel.failed")).toBeTruthy()
    expect(screen.queryByRole("list")).toBeNull()
    expect(screen.queryByText("signing.widget.panel.refused")).toBeNull()
})
