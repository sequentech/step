// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {render} from "@testing-library/react"
import {IElectionEventPresentation} from "@sequentech/ui-core"
import {EventStyles, useEventCss} from "./EventBranding"

jest.mock("@sequentech/ui-essentials/public/Sequent_logo.svg", () => "platform-logo", {
    virtual: true,
})
jest.mock("@sequentech/ui-essentials/public/blank_logo.svg", () => "blank-logo", {virtual: true})
jest.mock("../../providers/SettingsContextProvider", () => ({
    SettingsContext: require("react").createContext({
        globalSettings: {PUBLIC_BUCKET_URL: "https://files.example.org/public/"},
    }),
}))

const Page: React.FC<{css: string}> = ({css}) => (
    <EventStyles customCss={useEventCss({css} as IElectionEventPresentation)} />
)

test("gives the browser only what the event's CSS may load", () => {
    const insertRule = jest.spyOn(CSSStyleSheet.prototype, "insertRule")
    render(
        <Page
            css={`
                .a {
                    width: fil "x;background-image:url(https://elsewhere.example/a.png);y" a-b;
                }
                .b {
                    background-image: url(https://files.example.org/public/b.png);
                }
            `}
        />
    )
    const rules = insertRule.mock.calls.map(([rule]) => rule).join("\n")

    expect(rules).not.toContain("elsewhere.example")
    expect(rules).toContain('url("https://files.example.org/public/b.png")')
})
