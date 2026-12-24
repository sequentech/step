/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {act, cleanup, render, screen} from "@testing-library/react"
import i18next from "i18next"
import {initReactI18next} from "react-i18next"
import {ETaskExecutionStatus} from "@sequentech/ui-core"
import englishTranslation from "@/translations/en"
import spanishTranslation from "@/translations/es"
import {TaskProgressCell, TaskProgressPanel} from "./TaskProgress"

jest.mock("@sequentech/ui-core", () => jest.requireActual("../../../ui-core/src/types/CoreTypes"))

const NOW = new Date("2026-12-23T10:02:11Z")
const uploading = {
    percentage: 47,
    message: {key: "ballotPublication.uploading", text: "Uploading"},
    unit: "files",
    done: 38400,
    total: 154000,
    updated_at: NOW.toISOString(),
}

type Component = typeof TaskProgressCell | typeof TaskProgressPanel

const element = (component: Component, progress: unknown, status: string) =>
    React.createElement(component, {status, progress, label: "Generate Ballot Publication"})

const show = (
    component: Component,
    progress: unknown,
    status: string = ETaskExecutionStatus.IN_PROGRESS
) => render(element(component, progress, status))

const wait = (seconds: number) => act(() => jest.advanceTimersByTime(seconds * 1000))

beforeAll(async () => {
    await i18next.use(initReactI18next).init({
        lng: "en",
        ns: ["translations"],
        defaultNS: "translations",
        resources: {en: englishTranslation, es: spanishTranslation},
        interpolation: {escapeValue: false},
    })
})

beforeEach(() => {
    jest.useFakeTimers()
    jest.setSystemTime(NOW)
})

afterEach(() => {
    cleanup()
    jest.useRealTimers()
})

describe("TaskProgressCell", () => {
    it("shows the bar, the percentage and what was done", () => {
        show(TaskProgressCell, uploading)

        const bar = screen.getByRole("progressbar", {name: "Generate Ballot Publication"})
        expect(bar.getAttribute("aria-valuenow")).toBe("47")
        expect(bar.getAttribute("aria-valuetext")).toBe(
            "47%, Uploading ballot files · 38,400 of 154,000"
        )
        expect(screen.getByText("47%")).toBeTruthy()
        expect(screen.getByText("Uploading ballot files · 38,400 of 154,000")).toBeTruthy()
    })

    it("writes numbers the way the user's language does", async () => {
        await act(() => i18next.changeLanguage("es"))
        try {
            show(TaskProgressCell, uploading)

            expect(screen.getByText(/38\.400.*154\.000/)).toBeTruthy()
        } finally {
            await act(() => i18next.changeLanguage("en"))
        }
    })

    it("shows a moving bar without a percentage when the total is not known", () => {
        show(TaskProgressCell, {
            message: {key: "some.newer.key", text: "Checking entries"},
            done: 41200,
            updated_at: NOW.toISOString(),
        })

        expect(screen.getByRole("progressbar").hasAttribute("aria-valuenow")).toBe(false)
        expect(screen.getByText("Checking entries · 41,200 so far")).toBeTruthy()
        expect(screen.queryByText(/%/)).toBeNull()
    })

    it("says that a running task does not report progress", () => {
        show(TaskProgressCell, null)

        expect(
            screen.getByRole("img", {name: "This task does not report progress"}).textContent
        ).toBe("–")
        expect(screen.queryByRole("progressbar")).toBeNull()
    })

    it.each([
        [ETaskExecutionStatus.SUCCESS, uploading],
        [ETaskExecutionStatus.FAILED, null],
    ])("is empty when the task is %s with %p", (status, progress) => {
        expect(show(TaskProgressCell, progress, status).container.textContent).toBe("")
    })

    it("keeps the last progress of a failed task", () => {
        show(TaskProgressCell, uploading, ETaskExecutionStatus.FAILED)
        wait(300)

        expect(screen.getByText("Uploading ballot files · 38,400 of 154,000")).toBeTruthy()
        expect(screen.getByText("47%")).toBeTruthy()
    })

    it("says for how long there was nothing new, until there is", () => {
        const {rerender} = show(TaskProgressCell, uploading)
        wait(119)
        expect(screen.queryByText(/no update/)).toBeNull()
        wait(2 * 60)
        expect(screen.getByText("Uploading ballot files · no update for 3 minutes")).toBeTruthy()
        expect(screen.getByText("47%")).toBeTruthy()

        // The browser's clock is an hour ahead: what counts is that it changed now
        jest.setSystemTime(new Date("2026-12-23T11:10:00Z"))
        const next = {...uploading, done: 40000, updated_at: "2026-12-23T10:10:00Z"}
        rerender(element(TaskProgressCell, next, ETaskExecutionStatus.IN_PROGRESS))
        wait(1)
        expect(screen.getByText("Uploading ballot files · 40,000 of 154,000")).toBeTruthy()
    })
})

describe("TaskProgressPanel", () => {
    it("adds the unit and when it was updated", () => {
        show(TaskProgressPanel, uploading)
        wait(1)

        expect(screen.getByText("Uploading ballot files")).toBeTruthy()
        expect(screen.getByText("38,400 of 154,000 files")).toBeTruthy()
        expect(screen.getByText("Updated 1 second ago")).toBeTruthy()
        wait(4 * 60)
        expect(screen.getByText("Updated 4 minutes ago")).toBeTruthy()
    })

    it("names the task until there is something to report", () => {
        show(TaskProgressPanel, undefined)

        expect(screen.getByText("Generate Ballot Publication")).toBeTruthy()
        expect(screen.getByRole("progressbar").hasAttribute("aria-valuenow")).toBe(false)
    })
})
