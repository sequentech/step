// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

/**
 * What the confirmation screen puts on the page, and what it leaves off.
 *
 * The sibling of `ReviewLayout.test.tsx`, and pinned for the same reason: this
 * arrangement is now a contract between the voting portal and the Election
 * Architect's preview rather than the inside of one route.
 *
 * The block that matters most here is the ballot identifier. It is rendered once,
 * the same way at every width: its heading, the whole value (wrapping, never cut),
 * and the copy and help buttons. A phone used to get a second rendering, a sentence
 * that the event's CSS could cut down to "Your Ballot …".
 */

import {ThemeProvider} from "@mui/material/styles"
import {act, fireEvent, render as mount, screen} from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import React from "react"

import theme from "../services/theme"
import {ConfirmationLayout} from "./ConfirmationLayout"

jest.mock("../components/QRCode/QRCode", () => ({
    __esModule: true,
    default: ({value}: {value: string}) => <div data-testid="stub-qr" data-value={value} />,
}))

const render = (ui: React.ReactElement) => mount(<ThemeProvider theme={theme}>{ui}</ThemeProvider>)

const props = {ballotId: "abc123"}

const LONG_ID = "eee6fe54bc8a5f3fce2d2b8aa1909259ceaf7df3266302b7ce1a65ad85a53a92"

const COPY_LABELS = {
    copy: "Copy ballot ID",
    copied: "Ballot ID copied",
    error: "Could not copy ballot ID",
    short: {copy: "Copy", copied: "Copied"},
}

/**
 * jsdom leaves `@media` rules out of `getComputedStyle`, so the breakpoint rules
 * that apply at `width` are folded in here: enough to tell whether an element, or
 * one of its ancestors, is `display: none` at that width.
 */
const hiddenAt = (element: Element, width: number): boolean => {
    const matchesWidth = (media: string) =>
        Array.from(media.matchAll(/\((min|max)-width:\s*([\d.]+)px\)/g)).every(([, bound, px]) =>
            bound === "min" ? width >= Number(px) : width <= Number(px)
        )
    const displayOf = (node: Element) => {
        let display = getComputedStyle(node).display
        for (const sheet of Array.from(document.styleSheets)) {
            for (const rule of Array.from(sheet.cssRules)) {
                if (rule instanceof CSSMediaRule && matchesWidth(rule.media.mediaText)) {
                    for (const inner of Array.from(rule.cssRules)) {
                        const style = (inner as CSSStyleRule).style
                        if (style?.display && node.matches((inner as CSSStyleRule).selectorText)) {
                            display = style.display
                        }
                    }
                }
            }
        }
        return display
    }
    for (let node: Element | null = element; node; node = node.parentElement) {
        if (displayOf(node) === "none") {
            return true
        }
    }
    return false
}

describe("the confirmation screen's arrangement", () => {
    it.each([375, 1024])(
        "shows the identifier once, whole and under its heading, at %i px",
        (width) => {
            render(
                <ConfirmationLayout
                    ballotId={LONG_ID}
                    ballotIdCopyLabels={COPY_LABELS}
                    onBallotIdHelp={() => undefined}
                />
            )

            const [value, ...others] = screen.getAllByTestId("ballot-id")
            expect(others).toHaveLength(0)
            expect(value).toHaveTextContent(LONG_ID)
            expect(screen.getAllByText(LONG_ID)).toHaveLength(1)
            expect(document.querySelector(".ballot-id-value-mobile")).toBeNull()

            const label = screen.getByRole("heading", {name: "confirmationScreen.ballotId"})
            const copy = screen.getByRole("button", {name: COPY_LABELS.copy})
            const help = document.querySelector(".ballot-id-help-button")!
            for (const element of [label, value, copy, help]) {
                expect(hiddenAt(element, width)).toBe(false)
            }
            expect(copy).toHaveTextContent("Copy")
            expect(getComputedStyle(value).textOverflow).not.toBe("ellipsis")
            expect(getComputedStyle(value).overflowWrap).toBe("anywhere")
        }
    )

    it("keeps the copy and help buttons together, after the identifier", () => {
        render(
            <ConfirmationLayout
                {...props}
                ballotIdCopyLabels={COPY_LABELS}
                onBallotIdHelp={() => undefined}
            />
        )

        const actions = document.querySelector(".ballot-id-border > .ballot-id-actions")!
        expect(actions.previousElementSibling).toBe(screen.getByTestId("ballot-id"))
        expect(actions.querySelector(".hash-copy-button")).not.toBeNull()
        expect(actions.querySelector(".ballot-id-help-button")).not.toBeNull()
    })

    it("has no empty actions group when there is nothing to copy or explain", () => {
        render(<ConfirmationLayout {...props} />)

        expect(document.querySelector(".ballot-id-actions")).toBeNull()
    })

    it("renders the identifier as plain text when it links nowhere", () => {
        // A demo, and a preview: there is no tracker to send anybody to. An
        // anchor with no `href` is not a link to a browser or a screen reader,
        // which is the behaviour wanted — not a link that goes nowhere.
        const {container} = render(<ConfirmationLayout {...props} />)

        expect(container.querySelector("a[href]")).toBeNull()
    })

    it("makes the identifier a button when it only answers a click", async () => {
        // The portal's demo mode: no tracker, but a click explains why. An anchor
        // with no `href` is out of the tab order, so a keyboard user could never
        // reach that explanation.
        const onBallotIdClick = jest.fn()
        const {container} = render(
            <ConfirmationLayout {...props} onBallotIdClick={onBallotIdClick} />
        )

        const identifier = screen.getByRole("button", {name: "abc123"})
        expect(container.querySelector("a[href]")).toBeNull()
        identifier.focus()
        await userEvent.keyboard("{Enter}")
        expect(onBallotIdClick).toHaveBeenCalledTimes(1)
    })

    it("links to the tracker when there is one, in a new tab", () => {
        render(<ConfirmationLayout {...props} ballotIdHref="https://verify.example/abc123" />)

        const link = screen.getByRole("link")
        expect(link).toHaveAttribute("href", "https://verify.example/abc123")
        expect(link).toHaveAttribute("target", "_blank")
    })

    it("leaves out the QR when nothing was given to encode", () => {
        // The preview's case. A QR of an empty string is a scannable square
        // that leads nowhere, which is worse than no square.
        render(<ConfirmationLayout {...props} />)

        expect(screen.queryByTestId("stub-qr")).toBeNull()
    })

    it("encodes exactly what it was handed", () => {
        render(<ConfirmationLayout {...props} qrValue="https://verify.example/abc" />)

        expect(screen.getByTestId("stub-qr")).toHaveAttribute(
            "data-value",
            "https://verify.example/abc"
        )
    })

    it("takes the breadcrumb, the actions and the dialogs from its caller", () => {
        render(
            <ConfirmationLayout
                {...props}
                steps={<div data-testid="steps" />}
                actions={<div data-testid="actions" />}
            >
                <div data-testid="dialogs" />
            </ConfirmationLayout>
        )

        expect(screen.getByTestId("steps")).toBeInTheDocument()
        expect(screen.getByTestId("actions")).toBeInTheDocument()
        expect(screen.getByTestId("dialogs")).toBeInTheDocument()
    })

    it("offers no help buttons unless somebody can answer them", () => {
        const bare = render(<ConfirmationLayout {...props} />)
        // One button is always there: the tick beside the identifier.
        const before = bare.container.querySelectorAll("button").length
        bare.unmount()

        const helped = render(
            <ConfirmationLayout
                {...props}
                onTitleHelp={() => undefined}
                onBallotIdHelp={() => undefined}
            />
        )

        expect(helped.container.querySelectorAll("button").length).toBe(before + 2)
    })
})

describe("where this screen's words come from", () => {
    /*
     * `confirmationScreen.*`, and not props. Five of this screen's strings — its heading,
     * its description, the identifier's label and the two lines over the QR — arrived from
     * the caller until `EA-F3-015`, so a client's override reached the portal and not the
     * preview. `t` is mocked in this file to return the key, so a key on screen is the
     * string having gone through i18n.
     */

    it("asks the catalogue for every one of them", () => {
        render(<ConfirmationLayout {...props} qrValue="https://verify.example/abc" />)

        for (const key of [
            "confirmationScreen.title",
            "confirmationScreen.description",
            "confirmationScreen.ballotId",
            "confirmationScreen.verifyCastTitle",
            "confirmationScreen.verifyCastDescription",
        ]) {
            expect(screen.getByText(key)).toBeInTheDocument()
        }
    })

    it("says a ballot was cast blank only when it was", () => {
        // A flag, not the sentence: the sentence belongs in the catalogue with the rest of
        // the screen.
        const plain = render(<ConfirmationLayout {...props} />)
        expect(plain.queryByText("confirmationScreen.blankBallot.description")).toBeNull()
        plain.unmount()

        render(<ConfirmationLayout {...props} isBlankBallot />)
        expect(screen.getByText("confirmationScreen.blankBallot.description")).toBeInTheDocument()
    })
})

describe("the ovcs fixes carried into the shared confirmation screen", () => {
    it("titles the screen as its one level-one heading, with level-two sections", () => {
        render(<ConfirmationLayout {...props} qrValue="https://tracker" />)

        expect(screen.getByRole("heading", {level: 1})).toHaveTextContent(
            "confirmationScreen.title"
        )
        expect(screen.getAllByRole("heading", {level: 2}).map((h) => h.textContent)).toEqual([
            "confirmationScreen.ballotId",
            "confirmationScreen.verifyCastTitle",
        ])
    })

    it("draws the check mark as decoration, not as a nameless button", () => {
        render(<ConfirmationLayout {...props} />)

        const mark = document.querySelector(".ballot-id-status-icon")
        expect(mark).not.toBeNull()
        expect(mark?.closest("button")).toBeNull()
        expect(screen.queryAllByRole("button")).toHaveLength(0)
    })

    it("marks the identifier for tests", () => {
        render(<ConfirmationLayout {...props} />)

        expect(screen.getAllByTestId("ballot-id")).toHaveLength(1)
    })

    it("offers to copy the identifier when given the words for it", () => {
        const labels = {copy: "Copy", copied: "Copied", error: "Failed"}
        render(<ConfirmationLayout {...props} ballotIdCopyLabels={labels} />)

        expect(screen.getByRole("button", {name: "Copy"})).toBeInTheDocument()
    })

    it("prints the short copy label when given one, and copies the whole identifier", async () => {
        const writeText = jest.fn().mockResolvedValue(undefined)
        Object.defineProperty(navigator, "clipboard", {configurable: true, value: {writeText}})
        try {
            render(<ConfirmationLayout ballotId={LONG_ID} ballotIdCopyLabels={COPY_LABELS} />)

            await act(async () =>
                fireEvent.click(screen.getByRole("button", {name: COPY_LABELS.copy}))
            )

            expect(writeText).toHaveBeenCalledWith(LONG_ID)
            expect(screen.getByRole("button", {name: COPY_LABELS.copied})).toHaveTextContent(
                "Copied"
            )
        } finally {
            Reflect.deleteProperty(navigator, "clipboard")
        }
    })

    it("makes the help button a 44 px target", () => {
        render(<ConfirmationLayout {...props} onBallotIdHelp={() => undefined} />)

        expect(document.querySelector(".ballot-id-help-button")).toHaveStyle({
            width: "44px",
            height: "44px",
        })
    })

    it("names its help buttons", () => {
        render(
            <ConfirmationLayout
                {...props}
                onTitleHelp={() => undefined}
                onBallotIdHelp={() => undefined}
            />
        )

        expect(document.querySelector(".screen-help-button")).toHaveAttribute("aria-label")
        expect(document.querySelector(".ballot-id-help-button")).toHaveAttribute("aria-label")
    })

    it("shows no identifier, link or QR when nothing was cast, but keeps the host's dialogs", () => {
        render(
            <ConfirmationLayout {...props} isFullyAcclaimed qrValue="https://tracker">
                <div data-testid="a-dialog" />
            </ConfirmationLayout>
        )

        expect(screen.getByRole("heading", {level: 1})).toHaveTextContent(
            "confirmationScreen.acclamation.title"
        )
        expect(screen.queryAllByTestId("ballot-id")).toHaveLength(0)
        expect(screen.queryByTestId("stub-qr")).toBeNull()
        expect(screen.getByTestId("a-dialog")).toBeInTheDocument()
    })
})
