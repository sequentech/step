// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {act, fireEvent, render, screen, waitFor, within} from "@testing-library/react"
import {MemoryRouter, Route, Routes} from "react-router-dom"
import {EScreenCapturePolicy} from "@sequentech/ui-core"
import {CaptureGuard, PRINT_NOTICE_CLASS} from "./CaptureGuard"
import {CaptureNotice} from "./CaptureNotice"

jest.mock("react-i18next", () => ({
    useTranslation: () => ({t: (key: string) => `text of ${key}`, i18n: {language: "en"}}),
}))
jest.mock("../../store/hooks", () => ({
    useAppSelector: (selector: () => unknown) => selector(),
}))
jest.mock("../../store/ballotStyles/ballotStylesSlice", () => ({
    selectFirstBallotStyle: () => mockBallotStyle,
}))
jest.mock("../../store/electionEvents/electionEventsSlice", () => ({
    selectElectionEventById: () => () => mockElectionEvent,
}))
jest.mock("./useWindowUse", () => ({
    ...jest.requireActual("./useWindowUse"),
    isFramed: () => mockFramed,
}))

let mockBallotStyle: unknown
let mockElectionEvent: unknown
let mockFramed: boolean
let visibility: DocumentVisibilityState
let writeText: jest.Mock

const BALLOT = "/tenant/north/event/mayor/election/council/vote"

const withPolicy = (policy?: EScreenCapturePolicy) => {
    mockElectionEvent = {presentation: {screen_capture_policy: policy}}
}

const at = (element: React.ReactElement, path = BALLOT) =>
    render(
        <MemoryRouter initialEntries={[path]}>
            <Routes>
                <Route path="/tenant/:tenantId/event/:eventId/*" element={element} />
            </Routes>
        </MemoryRouter>
    )

/** Every rule on the page; emotion inserts rules without text in its fast mode. */
const stylesheet = () =>
    Array.from(document.styleSheets)
        .flatMap((sheet) => Array.from(sheet.cssRules).map((rule) => rule.cssText))
        .join("\n")

const hide = () =>
    act(() => {
        visibility = "hidden"
        document.dispatchEvent(new Event("visibilitychange"))
    })

const show = () =>
    act(() => {
        visibility = "visible"
        document.dispatchEvent(new Event("visibilitychange"))
    })

const blur = () => act(() => void window.dispatchEvent(new FocusEvent("blur")))
const focus = () => act(() => void window.dispatchEvent(new FocusEvent("focus")))
const cover = () => screen.queryByTestId("capture-cover")
const reminder = () => document.body.querySelector(".capture-reminder")
const alertReminder = () => screen.queryByRole("alert")
const statusReminder = () => screen.queryByRole("status")

beforeAll(() => {
    Object.defineProperty(document, "visibilityState", {
        configurable: true,
        get: () => visibility,
    })
})

beforeEach(() => {
    mockBallotStyle = undefined
    mockFramed = false
    visibility = "visible"
    withPolicy(EScreenCapturePolicy.WARN_AND_MASK)
    jest.spyOn(document, "hasFocus").mockReturnValue(true)
    writeText = jest.fn().mockResolvedValue(undefined)
    Object.defineProperty(navigator, "clipboard", {configurable: true, value: {writeText}})
})

afterEach(() => {
    jest.useRealTimers()
    jest.restoreAllMocks()
})

describe("the policy", () => {
    it.each([
        ["the policy is disabled", {screen_capture_policy: EScreenCapturePolicy.DISABLED}],
        ["the event has no policy", {}],
        ["the event has no presentation", undefined],
        ["the policy is a value the portal doesn't know", {screen_capture_policy: "mask"}],
    ])("changes nothing when %s", (_case, presentation) => {
        mockElectionEvent = {presentation}
        const notice = at(<CaptureNotice />)
        expect(notice.container).toBeEmptyDOMElement()
        notice.unmount()

        const {container} = at(<CaptureGuard />)
        hide()
        fireEvent.keyUp(window, {key: "PrintScreen", code: "PrintScreen"})
        expect(fireEvent.keyDown(window, {key: "p", ctrlKey: true})).toBe(true)
        expect(container).toBeEmptyDOMElement()
        expect(document.body.querySelector(`.${PRINT_NOTICE_CLASS}`)).toBeNull()
        expect(cover()).toBeNull()
        expect(reminder()).toBeNull()
        expect(writeText).not.toHaveBeenCalled()
    })

    it("is read from the published ballot before the event", () => {
        mockBallotStyle = {
            ballot_eml: {election_event_presentation: {screen_capture_policy: "warn"}},
        }
        withPolicy(EScreenCapturePolicy.DISABLED)
        at(<CaptureNotice />)
        expect(screen.getByRole("note")).toBeInTheDocument()
    })
})

describe.each([EScreenCapturePolicy.WARN, EScreenCapturePolicy.WARN_AND_MASK])(
    "the %s policy",
    (policy) => {
        beforeEach(() => withPolicy(policy))

        it("tells the voter in the page, without interrupting, that the ballot is secret", () => {
            at(<CaptureNotice />)
            const notice = screen.getByRole("note")
            expect(notice).toHaveTextContent("text of captureProtection.notice.title")
            expect(notice).toHaveTextContent("text of captureProtection.notice.text")
            expect(reminder()).toBeNull()
        })

        it("puts the watermark over the ballot, out of the way of the voter", () => {
            at(<CaptureGuard />)
            const watermark = screen.getByTestId("capture-watermark")
            expect(watermark).toHaveAttribute("aria-hidden", "true")
            expect(watermark).toHaveTextContent("text of captureProtection.watermark")
            expect(watermark).toHaveStyle({pointerEvents: "none"})
        })

        it("reminds the voter after a PrintScreen key press, until they close it", async () => {
            at(<CaptureGuard />)
            fireEvent.keyUp(window, {key: "PrintScreen", code: "PrintScreen"})
            expect(alertReminder()).toHaveTextContent(
                "text of captureProtection.reminders.screenshot"
            )

            fireEvent.click(
                within(reminder() as HTMLElement).getByRole("button", {
                    name: "text of captureProtection.close",
                })
            )
            await waitFor(() => expect(reminder()).toBeNull())
        })

        it("reminds the voter on coming back to a hidden page, and Escape closes it", async () => {
            at(<CaptureGuard />)
            hide()
            expect(reminder()).toBeNull()
            show()
            expect(statusReminder()).toHaveTextContent("text of captureProtection.reminders.return")
            expect(alertReminder()).toBeNull()

            fireEvent.keyDown(document, {key: "Escape"})
            await waitFor(() => expect(reminder()).toBeNull())
        })

        it("closes the reminder on coming back after two seconds, even under the pointer", () => {
            jest.useFakeTimers()
            at(<CaptureGuard />)
            hide()
            show()
            const shown = statusReminder() as HTMLElement
            expect(shown).toHaveTextContent("text of captureProtection.reminders.return")
            expect(shown).not.toContainElement(document.activeElement as HTMLElement)
            fireEvent.mouseEnter(reminder() as HTMLElement)
            act(() => void jest.advanceTimersByTime(1999))
            expect(statusReminder()).not.toBeNull()
            act(() => void jest.advanceTimersByTime(1))
            // The time the snackbar takes to go.
            act(() => void jest.advanceTimersByTime(500))
            expect(reminder()).toBeNull()
        })

        it("leaves a reminder the voter hasn't closed in place on coming back", () => {
            jest.useFakeTimers()
            at(<CaptureGuard />)
            fireEvent.keyUp(window, {key: "PrintScreen"})
            hide()
            show()
            act(() => void jest.advanceTimersByTime(5000))
            expect(alertReminder()).toHaveTextContent(
                "text of captureProtection.reminders.screenshot"
            )
            expect(statusReminder()).toBeNull()
        })

        it("keeps the PrintScreen reminder until the voter closes it", () => {
            jest.useFakeTimers()
            at(<CaptureGuard />)
            fireEvent.keyUp(window, {key: "PrintScreen"})
            act(() => void jest.advanceTimersByTime(60000))
            expect(alertReminder()).toHaveTextContent(
                "text of captureProtection.reminders.screenshot"
            )
        })
    }
)

describe("the warn policy", () => {
    beforeEach(() => withPolicy(EScreenCapturePolicy.WARN))

    it("neither covers the ballot nor blocks printing", () => {
        at(<CaptureGuard />)
        hide()
        expect(cover()).toBeNull()
        show()
        blur()
        expect(cover()).toBeNull()
        expect(fireEvent.keyDown(window, {key: "p", ctrlKey: true})).toBe(true)
        expect(document.body.querySelector(`.${PRINT_NOTICE_CLASS}`)).toBeNull()
        expect(stylesheet()).not.toContain(PRINT_NOTICE_CLASS)
    })

    it("leaves the clipboard alone", () => {
        at(<CaptureGuard />)
        fireEvent.keyUp(window, {key: "PrintScreen"})
        expect(writeText).not.toHaveBeenCalled()
    })
})

describe("the warn-and-mask policy", () => {
    it("covers the ballot while the page is hidden, and reminds the voter when it is back", () => {
        at(<CaptureGuard />)
        expect(cover()).toBeNull()
        hide()
        expect(cover()).toHaveTextContent("text of captureProtection.cover.title")
        expect(reminder()).toBeNull()
        show()
        expect(cover()).toBeNull()
        expect(statusReminder()).toHaveTextContent("text of captureProtection.reminders.return")
    })

    it("covers the ballot while the window has no focus", () => {
        at(<CaptureGuard />)
        blur()
        expect(cover()).not.toBeNull()
        focus()
        expect(cover()).toBeNull()
        expect(statusReminder()).toHaveTextContent("text of captureProtection.reminders.return")
    })

    it("stays covered until the page is both visible and focused", () => {
        at(<CaptureGuard />)
        blur()
        hide()
        show()
        expect(cover()).not.toBeNull()
        focus()
        expect(cover()).toBeNull()
    })

    it("uncovers when the voter clicks, even without a focus event", () => {
        at(<CaptureGuard />)
        blur()
        fireEvent.pointerDown(cover()!)
        expect(cover()).toBeNull()
    })

    it("starts covered in a window that has no focus", () => {
        jest.spyOn(document, "hasFocus").mockReturnValue(false)
        at(<CaptureGuard />)
        expect(cover()).not.toBeNull()
    })

    it("covers a framed preview only while it is hidden, not when its page takes the focus", () => {
        mockFramed = true
        jest.spyOn(document, "hasFocus").mockReturnValue(false)
        at(<CaptureGuard />)
        expect(cover()).toBeNull()
        blur()
        expect(cover()).toBeNull()
        hide()
        expect(cover()).not.toBeNull()
        show()
        expect(cover()).toBeNull()
    })

    it("prints only a line saying printing isn't allowed, while the screen is open", () => {
        const view = at(<CaptureGuard />)
        const printNotice = document.body.querySelector(`:scope > .${PRINT_NOTICE_CLASS}`)
        expect(printNotice).toHaveTextContent("text of captureProtection.printBlocked")
        expect(stylesheet()).toMatch(
            new RegExp(`@media print\\s*{\\s*body\\s*>\\s*\\*:not\\(\\.${PRINT_NOTICE_CLASS}\\)`)
        )

        view.unmount()
        expect(document.body.querySelector(`.${PRINT_NOTICE_CLASS}`)).toBeNull()
        expect(stylesheet()).not.toContain(PRINT_NOTICE_CLASS)
    })

    it.each([
        ["Ctrl+P", {key: "p", ctrlKey: true}],
        ["Cmd+P", {key: "p", metaKey: true}],
        ["Ctrl+P on Dvorak", {key: "p", code: "KeyR", ctrlKey: true}],
        ["Ctrl+P on a layout without Latin letters", {key: "з", code: "KeyP", ctrlKey: true}],
    ])("refuses %s with a reminder", (_shortcut, keys) => {
        at(<CaptureGuard />)
        expect(fireEvent.keyDown(window, keys)).toBe(false)
        expect(alertReminder()).toHaveTextContent("text of captureProtection.reminders.print")
    })

    it.each([
        ["Ctrl+C", {key: "c", ctrlKey: true}],
        ["P alone", {key: "p"}],
        ["Ctrl+Shift+P, Firefox's private window", {key: "P", ctrlKey: true, shiftKey: true}],
        ["Ctrl+L on Dvorak", {key: "l", code: "KeyP", ctrlKey: true}],
    ])("lets %s through", (_shortcut, keys) => {
        at(<CaptureGuard />)
        expect(fireEvent.keyDown(window, keys)).toBe(true)
        expect(reminder()).toBeNull()
    })

    it("empties the clipboard after a PrintScreen key press", () => {
        at(<CaptureGuard />)
        fireEvent.keyUp(window, {key: "PrintScreen", code: "PrintScreen"})
        expect(writeText).toHaveBeenCalledWith("")
    })

    it("still reminds the voter when the browser refuses the clipboard", async () => {
        writeText.mockRejectedValue(new Error("Write permission denied"))
        at(<CaptureGuard />)
        fireEvent.keyUp(window, {key: "PrintScreen"})
        await act(async () => undefined)
        expect(reminder()).toHaveTextContent("text of captureProtection.reminders.screenshot")
    })

    it("works without a clipboard", () => {
        Object.defineProperty(navigator, "clipboard", {configurable: true, value: undefined})
        at(<CaptureGuard />)
        fireEvent.keyUp(window, {key: "PrintScreen"})
        expect(reminder()).toHaveTextContent("text of captureProtection.reminders.screenshot")
    })

    it("stops listening when the screen closes", () => {
        const view = at(<CaptureGuard />)
        view.unmount()
        hide()
        expect(cover()).toBeNull()
        expect(fireEvent.keyDown(window, {key: "p", ctrlKey: true})).toBe(true)
    })
})
