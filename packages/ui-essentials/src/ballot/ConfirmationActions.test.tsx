// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

/**
 * The row under the confirmation screen: *Print* and *Finish*.
 *
 * Lifted out of the portal's `ConfirmationScreen` for the same reason as `ReviewActions` —
 * the Election Architect's preview drew two plain buttons with the right words and neither
 * shape, and this screen is one a client reviews closely because it is the last thing a
 * voter sees.
 */

import {ThemeProvider} from "@mui/material/styles"
import {screen} from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import React from "react"
import {I18nextProvider} from "react-i18next"

import {theme} from "../services/theme"
import {ConfirmationActions} from "./ConfirmationActions"
import {catalogue, inAHost, OTHER_WORDS, PORTAL_WORDS} from "./testCatalogue"

const render = inAHost
const WORDS = PORTAL_WORDS.confirmationScreen

describe("the buttons under a cast ballot", () => {
    it("offers Print and Finish, in the catalogue's words", () => {
        render(<ConfirmationActions />)

        expect(screen.getByText(WORDS.printButton)).toBeInTheDocument()
        expect(screen.getByText(WORDS.finishButton)).toBeInTheDocument()
    })

    it("draws Print as the secondary of the two, with its printer", () => {
        const {container} = render(<ConfirmationActions onPrint={() => undefined} />)

        const print = screen.getByText(WORDS.printButton).closest("button")
        expect(print?.className).toContain("secondary")
        expect(container.querySelectorAll("svg").length).toBeGreaterThanOrEqual(1)
    })

    it("carries the class name a client's stylesheet targets", () => {
        render(<ConfirmationActions onFinish={() => undefined} />)

        expect(document.querySelector(".finish-button")).not.toBeNull()
    })

    it("waits with a spinner while the receipt is being made", async () => {
        const print = jest.fn()
        render(<ConfirmationActions printing onPrint={print} />)

        expect(document.querySelector(".MuiCircularProgress-root")).not.toBeNull()
        const button = screen.getByRole("button", {name: WORDS.printButton})
        expect(button).toHaveAttribute("aria-busy", "true")
        expect(button).toHaveAttribute("aria-disabled", "true")

        await userEvent.click(button)
        expect(print).not.toHaveBeenCalled()
    })

    it("keeps its label and normal look while the receipt is made", () => {
        // A stylesheet's rule for disabled buttons (white text on Print's white face)
        // blanked the button, so a busy Print is not a disabled one.
        render(<ConfirmationActions printing onPrint={() => undefined} />)

        const button = screen.getByRole("button", {name: WORDS.printButton})
        expect(button).not.toBeDisabled()
        expect(button).not.toHaveClass("Mui-disabled")
        expect(button).toHaveClass("print-receipt-button-busy")
        expect(screen.getByText(WORDS.printButton)).toBeVisible()
    })

    it("comes back pressable once the receipt is done or has failed", async () => {
        const print = jest.fn()
        const i18n = catalogue()
        const {rerender} = render(<ConfirmationActions printing onPrint={print} />, i18n)

        // The same host, now with the receipt done: the catalogue and theme stay.
        rerender(
            <I18nextProvider i18n={i18n}>
                <ThemeProvider theme={theme}>
                    <ConfirmationActions onPrint={print} />
                </ThemeProvider>
            </I18nextProvider>
        )
        const button = screen.getByRole("button", {name: WORDS.printButton})
        expect(button).not.toHaveAttribute("aria-busy")
        expect(button).not.toHaveClass("print-receipt-button-busy")
        expect(document.querySelector(".print-receipt-icon")).not.toBeNull()

        await userEvent.click(button)
        expect(print).toHaveBeenCalledTimes(1)
    })

    it("draws Print dead where there is no receipt to print", () => {
        // A preview's position: the receipt comes from a cast vote.
        render(<ConfirmationActions onFinish={() => undefined} />)

        expect(screen.getByText(WORDS.printButton).closest("button")).toBeDisabled()
        expect(screen.getByText(WORDS.finishButton).closest("button")).not.toBeDisabled()
    })

    it("reports both to the host", async () => {
        const print = jest.fn()
        const finish = jest.fn()
        render(<ConfirmationActions onPrint={print} onFinish={finish} />)

        await userEvent.click(screen.getByText(WORDS.printButton))
        await userEvent.click(screen.getByText(WORDS.finishButton))

        expect(print).toHaveBeenCalled()
        expect(finish).toHaveBeenCalled()
    })

    it("follows the catalogue into another language", () => {
        render(<ConfirmationActions />, catalogue(OTHER_WORDS, "es"))

        expect(screen.getByText("Imprimir")).toBeInTheDocument()
        expect(screen.queryByText(WORDS.printButton)).toBeNull()
    })
})

describe("the ovcs fixes carried into the shared confirmation row", () => {
    it("leaves Print out when there is nothing to print", () => {
        render(<ConfirmationActions withPrint={false} onFinish={() => undefined} />)

        expect(document.querySelector(".print-receipt-button")).toBeNull()
        expect(document.querySelector(".finish-button")).not.toBeNull()
    })

    it("announces the wait for a receipt rather than only spinning", () => {
        const {rerender} = render(<ConfirmationActions printing onPrint={() => undefined} />)

        expect(screen.getByRole("status")).toHaveTextContent("a11y.loading")
        expect(document.querySelector(".print-receipt-progress")).toHaveAttribute(
            "aria-hidden",
            "true"
        )

        rerender(<ConfirmationActions onPrint={() => undefined} />)
        expect(screen.getByRole("status")).toHaveTextContent("")
    })
})
