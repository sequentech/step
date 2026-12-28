// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {isSelfContainedCss} from "./cssText"

describe("isSelfContainedCss", () => {
    it.each([
        "",
        "1px solid rgb(1, 2, 3)",
        "calc((100% - 2px) * 3)",
        "[full-start] minmax(1rem, 1fr) [full-end]",
        ".a:not([title]) > .b",
        "(min-width: 600px) and (max-width: 900px)",
        "f({a: b; c: d})",
        `"(" ';' "}" '"'`,
    ])("accepts %j", (text) => {
        expect(isSelfContainedCss(text)).toBe(true)
    })

    it.each([
        ["ends the declaration", "a; b"],
        ["opens a block", "a {b}"],
        ["is a block", "{a: b}"],
        ["closes a block", "a }"],
        ["leaves a parenthesis open", "f(a"],
        ["leaves a square bracket open", "f(a[b)"],
        ["leaves a brace open", "f(a{b)"],
        ["closes a parenthesis twice", "f(a))"],
        ["closes the wrong bracket", "f(a]"],
        ["crosses two brackets", "f([a)]"],
    ])("refuses text that %s", (_name, text) => {
        expect(isSelfContainedCss(text)).toBe(false)
    })
})
