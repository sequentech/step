// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import assert from "node:assert/strict"

const review = ".review-screen"
const confirm = ".confirm-cast-ballot-dialog .ok-button"
const unfilled = ".unfilled-contests-dialog"
const receipt = ".confirmation-screen .ballot-id-value-desktop"
const error = ".cast-ballot-error"

export async function castThroughExpectedDialog(page, expected, wait) {
    assert(["none", "confirm", "unfilled"].includes(expected))
    const loc = css => page.locator(css)
    const item = loc(unfilled + " .unfilled-contest")
    const regular = loc(confirm)
    const result = loc(receipt)
    const outcomes = item.or(regular).or(result).or(loc(error))
    await loc(review + " .cast-ballot-button").click()
    await wait(outcomes.filter({visible: true}).first())
    for (const [name, element] of [["unfilled", item.first()], ["confirm", regular], ["none", result]]) {
        assert.equal(await element.isVisible(), expected === name)
    }
    assert.equal(await loc(error).isVisible(), false)
    if (expected === "unfilled") {
        assert.equal(await item.count(), 1)
        assert.equal((await item.locator(".unfilled-contest-name").innerText()).trim(), "Council seats")
        assert.match(await item.locator(".unfilled-contest-count").innerText(), /^\s*1\s+of\s+2\s*$/)
        await loc(unfilled + " .ok-button").click()
        await item.first().waitFor({state: "hidden"})
    } else if (expected === "confirm") {
        await regular.click()
        await regular.waitFor({state: "hidden"})
    }
    await wait(outcomes.filter({visible: true}).first())
    assert.equal(await item.first().isVisible(), false)
    assert.equal(await regular.isVisible(), false)
    assert.equal(await loc(error).isVisible(), false)
    assert.equal(await result.isVisible(), true)
    return result
}
