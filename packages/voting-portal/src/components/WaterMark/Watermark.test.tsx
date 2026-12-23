// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {render} from "@testing-library/react"
import {MemoryRouter} from "react-router-dom"
import WatermarkBackground from "./Watermark"

let mockDemo = true
jest.mock("../../store/hooks", () => ({useAppSelector: () => mockDemo}))

/** Every rule on the page; emotion inserts rules without text in its fast mode. */
const stylesheet = () =>
    Array.from(document.styleSheets)
        .flatMap((sheet) => Array.from(sheet.cssRules).map((rule) => rule.cssText))
        .join("\n")

test("a demo tiles the bundled banner, not one at the host's root", () => {
    // The portal also runs below another path, as the voter preview the Election
    // Architect frames, where `/demo-banner.png` is the host's and does not exist.
    mockDemo = true
    const {container} = render(
        <MemoryRouter>
            <WatermarkBackground />
        </MemoryRouter>
    )
    expect(container.querySelector(".watermark-background")).not.toBeNull()
    // jest resolves images to this module path; a bundler to the asset's own URL.
    expect(stylesheet()).toContain("url(static-asset)")
    expect(stylesheet()).not.toContain("/demo-banner.png")
})

test("the banner is fixed to the viewport, not as tall as the ballot", () => {
    // iOS Safari can drop the backing store of a layer as tall as a long ballot, which
    // leaves the ballot white at the end of the scroll.
    mockDemo = true
    const {container} = render(
        <MemoryRouter>
            <WatermarkBackground />
        </MemoryRouter>
    )
    const banner = container.querySelector<HTMLElement>(".watermark-background")
    expect(banner).not.toBeNull()
    const style = getComputedStyle(banner as HTMLElement)
    expect(style.position).toBe("fixed")
    expect(style.width).toBe("100vw")
    expect(style.height).toBe("100vh")
    expect(style.pointerEvents).toBe("none")
})

test("an election that is not a demo has no watermark", () => {
    mockDemo = false
    const {container} = render(
        <MemoryRouter>
            <WatermarkBackground />
        </MemoryRouter>
    )
    expect(container.querySelector(".watermark-background")).toBeNull()
})
