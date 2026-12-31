/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {render} from "@testing-library/react"
import {styled} from "@mui/material/styles"
import {sanitizePresentationCss} from "@sequentech/ui-core"
import PresentationStyles from "./PresentationStyles"

jest.mock(
    "@sequentech/ui-core",
    () => ({
        ...jest.requireActual("../../../../ui-core/src/services/sanitizePresentationCss"),
        ...jest.requireActual("../../../../ui-core/src/services/pageBranding"),
    }),
    {virtual: true}
)

const cssScope = {
    baseUrl: "https://vote.example.org/tenant/t1/event/e1/election-chooser",
    publicBucketUrl: "https://files.example.org/public/",
}

const insertRule = jest.spyOn(CSSStyleSheet.prototype, "insertRule")

beforeEach(() => {
    insertRule.mockClear()
})

const applyCss = (css: string, children?: React.ReactNode) =>
    render(
        <PresentationStyles
            customCss={sanitizePresentationCss(css, cssScope)}
            cssScope={cssScope}
            className="page"
        >
            {children}
        </PresentationStyles>
    )

/** The rules that the browser is given, without optional spaces and generated class names. */
const givenRules = () =>
    insertRule.mock.calls.map(([rule]) =>
        rule
            .replace(/\.css-[\w-]+/g, ".wrapper")
            .replace(/\s*([{}:;,])\s*/g, "$1")
            .replace(/;}/g, "}")
    )

const COMPLETE_STRING = /"[^"]*"|'[^']*'/g

/** What the browser reads as CSS: the rules without the content of their strings. */
const givenCode = () =>
    givenRules()
        .join("\n")
        .replace(COMPLETE_STRING, (text) => (text.length > 2 ? "<text>" : "<empty>"))

describe("PresentationStyles", () => {
    describe.each([
        ["width", (css: string) => `width: fil "x;${css};y" a-b`],
        ["max-width", (css: string) => `max-width: stretch "x;${css};y" a-b`],
        ["min-height", (css: string) => `min-height: fil "x;${css};y" a-b`],
        ["inline-size", (css: string) => `inline-size: fil "x;${css};y" a-b`],
        ["block-size", (css: string) => `block-size: stretch "x;${css};y" a-b`],
        ["max-lines", (css: string) => `max-lines: fil "x;${css};y" a-b`],
        ["display", (css: string) => `display: "x;${css};y" ex`],
        ["align-items", (css: string) => `align-items: 'x;${css};"'`],
        ["justify-content", (css: string) => `justify-content: "s;${css};y" x-b`],
    ])("a string in %s", (_property, declaration) => {
        it("cannot load a file from another site", () => {
            applyCss(
                `.a { ${declaration("background-image:url(https://elsewhere.example/a.png)")}; }`
            )

            expect(givenCode()).not.toContain("elsewhere.example")
        })

        it("cannot add text to the page", () => {
            applyCss(`.a::after { ${declaration("content:'Other'")}; }`)

            expect(givenCode()).not.toMatch(/content:[^;}]*<text>/)
        })
    })

    it("gives the browser everything that the CSS may use", () => {
        applyCss(`
            color: rgb(1, 2, 3);
            .banner { user-select: none; background-image: url(https://files.example.org/public/a.png); }
            .divider::before { content: ""; }
            .title { font-family: "Open Sans", sans-serif; &:hover { color: blue; } }
            @media (max-width: 600px) { .banner { display: none; } }
            @keyframes pulse { from { opacity: 0; } to { opacity: 1; } }
        `)

        expect(givenRules()).toEqual(
            expect.arrayContaining([
                ".wrapper{color:rgb(1,2,3)}",
                '.wrapper .banner{-webkit-user-select:none;-moz-user-select:none;-ms-user-select:none;user-select:none;background-image:url("https://files.example.org/public/a.png")}',
                '.wrapper .divider::before{content:""}',
                '.wrapper .title{font-family:"Open Sans",sans-serif}',
                ".wrapper .title:hover{color:blue}",
                "@media (max-width:600px){.wrapper .banner{display:none}}",
                "@keyframes pulse{from{opacity:0}to{opacity:1}}",
            ])
        )
    })

    it("leaves the styles of the components inside alone", () => {
        const Arrow = styled("span")`
            &::after {
                content: "next";
                background-image: url(https://elsewhere.example/arrow.png);
            }
        `
        applyCss(".a { color: red; }", <Arrow />)

        expect(givenRules()).toContain(
            '.wrapper::after{content:"next";background-image:url(https://elsewhere.example/arrow.png)}'
        )
    })

    it("hides the version when the platform's branding is hidden", () => {
        applyCss("")

        expect(givenRules()).toContain(
            ".wrapper.platform-branding-hidden .app-version{display:none}"
        )
    })
})
