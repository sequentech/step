/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {cleanup, fireEvent, render, screen} from "@testing-library/react"
import {Tabs} from "./Tabs"

jest.mock("react-i18next", () => ({
    useTranslation: () => ({t: (key: string) => key}),
}))

const elements = [
    {label: "Data", component: () => React.createElement("div", null, "Data panel")},
    {
        label: "Tally sheet imports",
        component: () => React.createElement("div", null, "Imports panel"),
    },
    {
        label: "Scheduled events",
        component: () => React.createElement("div", null, "Events panel"),
    },
]

afterEach(cleanup)

describe("Tabs", () => {
    it("constrains the scrollable tab bar to the available container width", () => {
        render(React.createElement(Tabs, {elements}))

        const tabBar = screen.getByRole("tablist").closest(".MuiTabs-root")
        expect(tabBar).not.toBeNull()
        expect(window.getComputedStyle(tabBar!.parentElement!).width).toBe("100%")
        expect(tabBar!.querySelector(".MuiTabs-scrollableX")).not.toBeNull()
    })

    it("keeps tab selection and panel rendering working", () => {
        const onSelectedTabChange = jest.fn()
        render(React.createElement(Tabs, {elements, onSelectedTabChange}))

        expect(screen.getByText("Data panel")).toBeTruthy()
        fireEvent.click(screen.getByRole("tab", {name: "Scheduled events"}))

        expect(onSelectedTabChange).toHaveBeenCalledWith(2)
        expect(
            screen.getByRole("tab", {name: "Scheduled events"}).getAttribute("aria-selected")
        ).toBe("true")
        expect(screen.getByText("Events panel")).toBeTruthy()
        expect(screen.queryByText("Data panel")).toBeNull()
    })
})

it.each([-1, Number.NaN, 1.5, 99])(
    "renders the first allowed panel for invalid selection %s",
    (selectedTab) => {
        const onSelectedTabChange = jest.fn()
        render(React.createElement(Tabs, {elements, selectedTab, onSelectedTabChange}))
        expect(screen.getByText("Data panel")).toBeTruthy()
        expect(onSelectedTabChange).toHaveBeenCalledWith(0)
    }
)

describe("a tab linked by tabId", () => {
    const late = {
        id: "late",
        label: "Late tab",
        component: () => React.createElement("div", null, "Late panel"),
    }
    afterEach(() => window.history.replaceState(null, "", "/"))

    it("opens once it appears, e.g. after permissions load", () => {
        window.history.replaceState(null, "", "/?tabId=late")
        const onSelectedTabChange = jest.fn()
        const {rerender} = render(React.createElement(Tabs, {elements, onSelectedTabChange}))
        expect(screen.getByText("Data panel")).toBeTruthy()
        rerender(React.createElement(Tabs, {elements: [...elements, late], onSelectedTabChange}))
        expect(screen.getByText("Late panel")).toBeTruthy()
        expect(onSelectedTabChange).toHaveBeenCalledWith(3)
    })

    it("does not take over a tab the user picked meanwhile", () => {
        window.history.replaceState(null, "", "/?tabId=late")
        const {rerender} = render(React.createElement(Tabs, {elements}))
        fireEvent.click(screen.getByRole("tab", {name: "Scheduled events"}))
        rerender(React.createElement(Tabs, {elements: [...elements, late]}))
        expect(screen.getByText("Events panel")).toBeTruthy()
        expect(screen.queryByText("Late panel")).toBeNull()
    })
})

it("opens a late linked tab even when the address's tabIndex is not a tab yet", () => {
    window.history.replaceState(null, "", "/?tabId=late&tabIndex=2")
    const late = {
        id: "late",
        label: "Late tab",
        component: () => React.createElement("div", null, "Late panel"),
    }
    const onSelectedTabChange = jest.fn()
    const {rerender} = render(React.createElement(Tabs, {elements: [], onSelectedTabChange}))
    rerender(React.createElement(Tabs, {elements: [elements[0], late], onSelectedTabChange}))
    expect(screen.getByText("Late panel")).toBeTruthy()
    expect(onSelectedTabChange).toHaveBeenLastCalledWith(1)
    window.history.replaceState(null, "", "/")
})
