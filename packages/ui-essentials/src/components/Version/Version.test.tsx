/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {cleanup, render, screen} from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import "@testing-library/jest-dom"
import {ThemeProvider} from "@mui/material/styles"
import Version, {
    BUILD_HASH_COPY_SIZE_PX,
    BUILD_HASH_COPY_SLOT_PX,
    BUILD_HASH_PREFIX_LENGTH,
} from "./Version"
import theme from "../../services/theme"

jest.mock("react-i18next", () => ({useTranslation: () => ({t: (key: string) => key})}))

afterEach(() => {
    cleanup()
    window.getSelection()?.removeAllRanges()
    Reflect.deleteProperty(navigator, "clipboard")
})

// Synthetic 64-char (SHA-256 sized) build digest; not taken from any deployment.
const DIGEST = "0123456789abcdef".repeat(4)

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

    it("keeps the exact 64-char digest in the DOM and leaves truncation to CSS", () => {
        expect(DIGEST).toHaveLength(64)
        const {container} = renderDigest()
        const value = container.querySelector(".app-version-value") as HTMLElement

        expect(value.textContent).toBe(DIGEST)
        expect(container.textContent).not.toContain("…")
        expect(container.textContent).not.toContain("...")
        expect(value).toHaveStyle({
            overflow: "hidden",
            whiteSpace: "nowrap",
            textOverflow: "ellipsis",
        })
        // The Copy control sits outside the selectable hash text.
        expect(value.querySelector("button")).toBeNull()
    })

    it("puts the Copy icon inside the same hash box, at its right, in a reserved slot", () => {
        const {container} = renderDigest()
        const value = container.querySelector(".app-version-value") as HTMLElement
        const copy = screen.getByRole("button", {name: "hash.copy"})
        const box = value.parentElement as HTMLElement

        expect(box).toHaveClass("app-version-hash-box")
        expect(copy.parentElement).toBe(box)
        expect(box.contains(value)).toBe(true)
        // Text first, icon after it (to its right), never inside the text.
        expect(value.compareDocumentPosition(copy) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
        expect(value.contains(copy)).toBe(false)

        // The icon is taken out of flow and pinned to the box's right edge,
        // inside a right padding at least as wide as itself: no overlap with
        // the text and no text movement when the icon appears.
        expect(BUILD_HASH_COPY_SLOT_PX).toBeGreaterThanOrEqual(BUILD_HASH_COPY_SIZE_PX)
        expect(box).toHaveStyle({
            position: "relative",
            paddingRight: `${BUILD_HASH_COPY_SLOT_PX}px`,
        })
        expect(copy).toHaveStyle({
            position: "absolute",
            right: "2px",
            width: `${BUILD_HASH_COPY_SIZE_PX}px`,
        })
        expect(2 + BUILD_HASH_COPY_SIZE_PX).toBeLessThanOrEqual(BUILD_HASH_COPY_SLOT_PX)
    })

    it("sizes the monospace text to the first 10 characters plus the CSS ellipsis", () => {
        expect(BUILD_HASH_PREFIX_LENGTH).toBe(10)
        const {container} = renderDigest()
        const value = container.querySelector(".app-version-value") as HTMLElement
        expect(value).toHaveStyle({
            fontFamily: "monospace",
            letterSpacing: "normal",
            width: "11ch",
            minWidth: "11ch",
            maxWidth: "11ch",
            overflow: "hidden",
            whiteSpace: "nowrap",
            textOverflow: "ellipsis",
        })
        // Sizing is CSS only; the DOM keeps the exact full digest.
        expect(value.textContent).toBe(DIGEST)
    })

    it("selecting the whole hash text yields every character", () => {
        const {container} = renderDigest()
        const value = container.querySelector(".app-version-value") as HTMLElement
        window.getSelection()!.selectAllChildren(value)
        expect(window.getSelection()!.toString()).toBe(DIGEST)
    })

    it("renders the hash text without a case transform so native copy keeps lowercase", () => {
        const {container} = renderDigest()
        const value = container.querySelector(".app-version-value") as HTMLElement
        expect(value).toHaveStyle({textTransform: "none"})
        expect(value.textContent).toBe(DIGEST)
        expect(value.textContent).toBe(DIGEST.toLowerCase())
        expect(value.textContent).toMatch(/[a-f]/)
    })

    it("offers no reveal: no title, tooltip, popover or dialog", async () => {
        const user = userEvent.setup()
        const {container} = renderDigest()
        expect(container.querySelector("[title]")).toBeNull()
        expect(container.querySelector("[aria-haspopup], [aria-describedby]")).toBeNull()

        await user.hover(container.querySelector(".app-version-value") as HTMLElement)
        await user.tab()
        await user.hover(screen.getByRole("button", {name: "hash.copy"}))
        expect(screen.queryByRole("tooltip")).not.toBeInTheDocument()
        expect(screen.queryByRole("dialog")).not.toBeInTheDocument()
        expect(screen.queryByRole("textbox")).not.toBeInTheDocument()
        expect(screen.getAllByRole("button")).toHaveLength(1)
    })

    it("copies the exact full digest with the keyboard-operated Copy button", async () => {
        const user = userEvent.setup()
        const writeText = jest.fn().mockResolvedValue(undefined)
        Object.defineProperty(navigator, "clipboard", {configurable: true, value: {writeText}})
        renderDigest()

        await user.tab()
        const copy = screen.getByRole("button", {name: "hash.copy"})
        expect(copy).toHaveFocus()
        await user.keyboard("{Enter}")

        expect(writeText).toHaveBeenCalledTimes(1)
        expect(writeText).toHaveBeenCalledWith(DIGEST)
        expect(await screen.findByRole("status")).toHaveTextContent("hash.copied")
    })

    it("selects the full hash text when the clipboard is unavailable", async () => {
        const user = userEvent.setup()
        Object.defineProperty(navigator, "clipboard", {configurable: true, value: undefined})
        renderDigest()

        await user.tab()
        await user.keyboard("{Enter}")

        expect(await screen.findByRole("status")).toHaveTextContent("hash.copyUnavailable")
        expect(window.getSelection()!.toString()).toBe(DIGEST)
    })

    it.each(["-", "dev", "abc1234", "0123456789"])(
        "renders short hash %p as static text with no Copy control",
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

    it("never truncates the version itself", () => {
        const release = "v11.0.0-rc.51-with-a-long-suffix"
        const {container} = renderVersion({version: {main: release}})
        const value = container.querySelector(".app-version-value") as HTMLElement
        expect(value.textContent).toBe(release)
        expect(value).not.toHaveStyle({textOverflow: "ellipsis"})
        expect(screen.queryByRole("button")).not.toBeInTheDocument()
    })
})
