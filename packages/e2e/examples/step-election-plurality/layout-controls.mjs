// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import assert from "node:assert/strict"

const ids = new Set(["P3a", "P3b", "P4a", "P4b", "P5a", "P5b"])
export const isLayoutCase = id => ids.has(id)
const title = ".screen-title-text"
const start = ".start-voting-button"
const declaration = ".security-confirmation-checkbox"
const next = ".voting-screen .next-button"
const back = ".voting-screen .back-button"
const chooser = ".election-item .click-to-vote-button"

export async function checkStartControls(page, id) {
    const loc = css => page.locator(css)
    await loc(start).waitFor()
    switch (id) {
        case "P3a":
            await loc(title).waitFor()
            assert.equal((await loc(title).innerText()).trim(), "City council")
            return
        case "P3b":
            await loc(title).waitFor()
            assert.equal((await loc(title).innerText()).trim(), "Spring council vote")
            return
        case "P4a":
            assert.equal(await loc(declaration).isVisible(), true)
            assert.equal(await loc(start).isEnabled(), false)
            return
        case "P4b":
            assert.equal(await loc(declaration).count(), 0)
            assert.equal(await loc(start).isEnabled(), true)
            return
        default:
            assert(id === "P5a" || id === "P5b")
    }
}

export async function checkBackControl(page, id, startVoting) {
    assert(isLayoutCase(id))
    if (id !== "P5a" && id !== "P5b") return
    const beginning = page.locator(start)
    const list = page.locator(chooser).first()
    await page.locator(back).click()
    await page.locator(next).waitFor({state: "hidden"})
    if (id === "P5a") {
        await beginning.waitFor()
        assert.equal(await list.isVisible(), false)
    } else {
        await list.waitFor()
        assert.equal(await beginning.isVisible(), false)
        await list.click()
    }
    await startVoting()
}
