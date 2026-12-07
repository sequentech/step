// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {afterEach, describe, expect, it} from "vitest"
import {BRAND_BOTTOM, BRAND_RIGHT, BRAND_TOP, brandReach, watchBrandReach} from "./fullscreenBrand"

afterEach(() => {
    document.querySelectorAll("[data-test-root]").forEach((root) => root.remove())
})

describe("brandReach", () => {
    it("reaches down from the top when the mark is in the top half of the window", () => {
        expect(brandReach({top: 16, bottom: 91, right: 346}, 1133)).toEqual({
            top: 91,
            bottom: 0,
            right: 346,
        })
    })

    it("reaches up from the bottom when the mark is in the bottom half", () => {
        expect(brandReach({top: 827, bottom: 903, right: 329}, 915)).toEqual({
            top: 0,
            bottom: 88,
            right: 0,
        })
    })

    it("rounds up, so that nothing ends under the edge of the mark", () => {
        expect(brandReach({top: 16, bottom: 90.2, right: 345.3}, 800)).toEqual({
            top: 91,
            bottom: 0,
            right: 346,
        })
        expect(brandReach({top: 700.6, bottom: 780, right: 300}, 800)).toEqual({
            top: 0,
            bottom: 100,
            right: 0,
        })
    })

    it("takes no room for a mark a realm hides", () => {
        expect(brandReach({top: 0, bottom: 0, right: 0}, 800)).toEqual({
            top: 0,
            bottom: 0,
            right: 0,
        })
    })
})

/** A page with the mark, styled as a realm would, in a root that gets the variables. */
function page(style: string) {
    const root = document.createElement("div")
    root.dataset.testRoot = ""
    const brand = document.createElement("div")
    brand.setAttribute("style", style)
    root.append(brand)
    document.body.append(root)
    return {root, brand}
}

const frames = () => new Promise((resolve) => requestAnimationFrame(() => setTimeout(resolve, 50)))

describe("watchBrandReach", () => {
    it("tells the page how far the mark reaches, as it is drawn", () => {
        const {root, brand} = page(
            "position: fixed; top: 16px; left: 16px; width: 330px; height: 75px"
        )
        const stop = watchBrandReach(brand, root)
        expect(root.style.getPropertyValue(BRAND_TOP)).toBe("91px")
        expect(root.style.getPropertyValue(BRAND_BOTTOM)).toBe("0px")
        expect(root.style.getPropertyValue(BRAND_RIGHT)).toBe("346px")
        stop()
    })

    it("follows the mark when a realm's CSS makes it taller", async () => {
        const {root, brand} = page("position: fixed; top: 16px; left: 16px; height: 40px")
        const stop = watchBrandReach(brand, root)
        expect(root.style.getPropertyValue(BRAND_TOP)).toBe("56px")
        brand.style.height = "75px"
        await frames()
        expect(root.style.getPropertyValue(BRAND_TOP)).toBe("91px")
        stop()
    })

    it("follows the mark to the bottom of the window", async () => {
        const {root, brand} = page("position: fixed; top: 16px; left: 16px; height: 40px")
        const stop = watchBrandReach(brand, root)
        brand.style.top = "auto"
        brand.style.bottom = "12px"
        window.dispatchEvent(new Event("resize"))
        expect(root.style.getPropertyValue(BRAND_TOP)).toBe("0px")
        expect(root.style.getPropertyValue(BRAND_BOTTOM)).toBe("52px")
        expect(root.style.getPropertyValue(BRAND_RIGHT)).toBe("0px")
        stop()
    })

    it("follows the mark when the page moves it from one step to the next", async () => {
        const {root, brand} = page("position: fixed; top: 16px; left: 16px; height: 40px")
        const style = document.createElement("style")
        style.textContent = ".at-bottom ~ .moved { top: auto !important; bottom: 12px }"
        document.head.append(style)
        const step = document.createElement("div")
        root.prepend(step)
        root.append(brand)
        brand.classList.add("moved")
        const stop = watchBrandReach(brand, root)
        expect(root.style.getPropertyValue(BRAND_TOP)).toBe("56px")
        step.className = "at-bottom"
        await frames()
        expect(root.style.getPropertyValue(BRAND_TOP)).toBe("0px")
        expect(root.style.getPropertyValue(BRAND_BOTTOM)).toBe("52px")
        step.className = ""
        await frames()
        expect(root.style.getPropertyValue(BRAND_TOP)).toBe("56px")
        stop()
        style.remove()
    })

    it("counts what spills out of the mark", () => {
        const {root, brand} = page(
            "position: fixed; top: 16px; left: 16px; width: 100px; height: 40px"
        )
        const spill = document.createElement("div")
        spill.setAttribute("style", "height: 70px")
        brand.append(spill)
        const stop = watchBrandReach(brand, root)
        expect(root.style.getPropertyValue(BRAND_TOP)).toBe("86px")
        stop()
    })

    it("leaves the page as it was once stopped", () => {
        const {root, brand} = page("position: fixed; top: 16px; left: 16px; height: 40px")
        watchBrandReach(brand, root)()
        expect(root.style.getPropertyValue(BRAND_TOP)).toBe("")
        expect(root.style.getPropertyValue(BRAND_BOTTOM)).toBe("")
        expect(root.style.getPropertyValue(BRAND_RIGHT)).toBe("")
    })
})
