/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {cleanup, render, screen, waitFor} from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import "@testing-library/jest-dom"
import {ThemeProvider} from "@mui/material/styles"
import Version, {BUILD_HASH_PREFIX_LENGTH, shortBuildHash} from "./Version"
import theme from "../../services/theme"

jest.mock("react-i18next", () => ({useTranslation: () => ({t: (key: string) => key})}))

afterEach(() => {
    cleanup()
    Reflect.deleteProperty(navigator, "clipboard")
})

// Synthetic 64-char (SHA-256 sized) build digest; not taken from any deployment.
const DIGEST = "0123456789abcdef".repeat(4)

describe("shortBuildHash", () => {
    it("keeps a 12-char prefix plus ellipsis for long hashes", () => {
        expect(DIGEST).toHaveLength(64)
        expect(BUILD_HASH_PREFIX_LENGTH).toBe(12)
        expect(shortBuildHash(DIGEST)).toBe("0123456789ab…")
    })

    it.each([
        ["", ""],
        ["-", "-"],
        ["dev", "dev"],
        ["abc1234", "abc1234"],
        ["0123456789ab", "0123456789ab"],
    ])("leaves short or placeholder value %p unchanged", (value, expected) => {
        expect(shortBuildHash(value)).toBe(expected)
    })

    it("treats a missing value as empty", () => {
        expect(shortBuildHash(undefined)).toBe("")
        expect(shortBuildHash(null)).toBe("")
    })
})

describe("Version", () => {
    const renderVersion = (props: React.ComponentProps<typeof Version>) =>
        render(
            <ThemeProvider theme={theme}>
                <Version {...props} />
            </ThemeProvider>
        )

    const renderDigest = () =>
        renderVersion({
            header: "hash.header",
            version: {main: DIGEST},
            maxLength: BUILD_HASH_PREFIX_LENGTH,
        })

    const openWithKeyboard = async (user: ReturnType<typeof userEvent.setup>) => {
        await user.tab()
        const reveal = screen.getByRole("button", {name: "hash.showFull"})
        expect(reveal).toHaveFocus()
        expect(reveal).toHaveAttribute("aria-expanded", "false")
        await user.keyboard("{Enter}")
        const dialog = await screen.findByRole("dialog", {name: "hash.fullTitle"})
        expect(reveal).toHaveAttribute("aria-expanded", "true")
        // Opening moves focus to the read-only full value, already selected.
        const field = screen.getByRole("textbox", {name: "hash.fullTitle"}) as HTMLInputElement
        await waitFor(() => expect(field).toHaveFocus())
        return dialog
    }

    it("shows a short prefix and reveals the exact 64-char digest from the keyboard", async () => {
        const user = userEvent.setup()
        const {container} = renderDigest()
        expect(container.querySelector(".app-version-value")!.textContent).toBe("0123456789ab…")

        await openWithKeyboard(user)
        const field = screen.getByRole("textbox", {name: "hash.fullTitle"})
        expect(field).toHaveValue(DIGEST)
        expect(field).toHaveAttribute("readonly")

        await user.keyboard("{Escape}")
        await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument())
        expect(screen.getByRole("button", {name: "hash.showFull"})).toHaveFocus()
    })

    it("copies the exact full digest with a keyboard-operated Copy button", async () => {
        const user = userEvent.setup()
        const writeText = jest.fn().mockResolvedValue(undefined)
        Object.defineProperty(navigator, "clipboard", {configurable: true, value: {writeText}})
        renderDigest()

        await openWithKeyboard(user)
        screen.getByRole("button", {name: "hash.copy"}).focus()
        await user.keyboard("{Enter}")

        expect(writeText).toHaveBeenCalledTimes(1)
        expect(writeText).toHaveBeenCalledWith(DIGEST)
        expect(await screen.findByRole("status")).toHaveTextContent("hash.copied")
    })

    it("falls back to the selected full value when the clipboard is unavailable", async () => {
        const user = userEvent.setup()
        Object.defineProperty(navigator, "clipboard", {configurable: true, value: undefined})
        renderDigest()

        await openWithKeyboard(user)
        screen.getByRole("button", {name: "hash.copy"}).focus()
        await user.keyboard("{Enter}")

        expect(await screen.findByRole("status")).toHaveTextContent("hash.copyUnavailable")
        const field = screen.getByRole("textbox", {name: "hash.fullTitle"}) as HTMLInputElement
        await waitFor(() => expect(field).toHaveFocus())
        expect(field.value.slice(field.selectionStart!, field.selectionEnd!)).toBe(DIGEST)
    })

    it.each(["-", "dev", "abc1234", "0123456789ab"])(
        "renders short hash %p as static text with no reveal control",
        (hash) => {
            const {container} = renderVersion({
                header: "hash.header",
                version: {main: hash},
                maxLength: BUILD_HASH_PREFIX_LENGTH,
            })
            expect(container.querySelector(".app-version-value")!.textContent).toBe(hash)
            expect(screen.queryByRole("button")).not.toBeInTheDocument()
        }
    )

    it("treats a missing main value as empty static text", () => {
        const {container} = renderVersion({
            header: "hash.header",
            version: {},
            maxLength: BUILD_HASH_PREFIX_LENGTH,
        })
        expect(container.querySelector(".app-version-value")!.textContent).toBe("")
        expect(screen.queryByRole("button")).not.toBeInTheDocument()
        expect(container.querySelector("[tabindex]")).toBeNull()
    })

    it("never shortens the version itself", () => {
        const release = "v11.0.0-rc.51-with-a-long-suffix"
        const {container} = renderVersion({version: {main: release}})
        expect(container.querySelector(".app-version-value")!.textContent).toBe(release)
        expect(screen.queryByRole("button")).not.toBeInTheDocument()
    })
})
