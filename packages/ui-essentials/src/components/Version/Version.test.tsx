/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {cleanup, render} from "@testing-library/react"
import "@testing-library/jest-dom"
import {ThemeProvider} from "@mui/material/styles"
import Version, {BUILD_HASH_PREFIX_LENGTH, shortBuildHash} from "./Version"
import theme from "../../services/theme"

jest.mock("react-i18next", () => ({useTranslation: () => ({t: (key: string) => key})}))

afterEach(cleanup)

// Synthetic 40-char build hash; not taken from any deployment.
const LONG_HASH = "0123456789abcdef0123456789abcdef01234567"

describe("shortBuildHash", () => {
    it("keeps a 12-char prefix plus ellipsis for long hashes", () => {
        expect(BUILD_HASH_PREFIX_LENGTH).toBe(12)
        expect(shortBuildHash(LONG_HASH)).toBe("0123456789ab…")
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

    it("shows a short hash prefix and keeps the full value reachable", () => {
        const {container} = renderVersion({
            header: "hash.header",
            version: {main: LONG_HASH},
            maxLength: BUILD_HASH_PREFIX_LENGTH,
        })
        const value = container.querySelector(".app-version-value") as HTMLElement
        const visible = value.querySelector("[aria-hidden='true']")
        expect(visible).toHaveTextContent(/^0123456789ab…$/)
        // Full exact value: for screen readers, for the tooltip, and focusable to reveal it.
        expect(value).toHaveTextContent(LONG_HASH)
        expect(value).toHaveAttribute("data-full-value", LONG_HASH)
        expect(value).toHaveAttribute("tabindex", "0")
    })

    it.each(["-", "dev", "abc1234"])("renders short hash %p as-is", (hash) => {
        const {container} = renderVersion({
            header: "hash.header",
            version: {main: hash},
            maxLength: BUILD_HASH_PREFIX_LENGTH,
        })
        const value = container.querySelector(".app-version-value") as HTMLElement
        expect(value.textContent).toBe(hash)
        expect(value).not.toHaveAttribute("tabindex")
    })

    it("never shortens the version itself", () => {
        const release = "v11.0.0-rc.51-with-a-long-suffix"
        const {container} = renderVersion({version: {main: release}})
        expect(container.querySelector(".app-version-value")!.textContent).toBe(release)
    })
})
