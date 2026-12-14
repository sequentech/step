// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import assert from "node:assert/strict"
import {test} from "node:test"
import {chromium} from "playwright-core"
import {checkBackControl, checkStartControls, isLayoutCase} from "./layout-controls.mjs"

test("private Chromium DOM probes distinguish P3/P4 states and reject swapped controls", async t => {
    const browser = await chromium.launch()
    t.after(() => browser.close())
    const page = await browser.newPage()
    page.setDefaultTimeout(1200)
    const show = (title, mandatory) => page.setContent(`
        <h2 class="screen-title-text">${title}</h2>
        ${mandatory ? '<input class="security-confirmation-checkbox" type="checkbox">' : ""}
        <button class="start-voting-button" ${mandatory ? "disabled" : ""}>Start</button>`)
    for (const [title, branch] of [["City council", "P3a"], ["Spring council vote", "P3b"]]) {
        await show(title, false)
        await checkStartControls(page, branch)
        await assert.rejects(checkStartControls(page, branch === "P3a" ? "P3b" : "P3a"))
    }
    for (const [mandatory, branch] of [[true, "P4a"], [false, "P4b"]]) {
        await show("City council", mandatory)
        await checkStartControls(page, branch)
        await assert.rejects(checkStartControls(page, branch === "P4a" ? "P4b" : "P4a"))
    }
    assert(!isLayoutCase("P6a"))
})

test("private Chromium DOM probes follow Back to the exact destination, then restart", async t => {
    const browser = await chromium.launch()
    t.after(() => browser.close())
    const page = await browser.newPage()
    page.setDefaultTimeout(1200)
    const show = destination => page.setContent(`
        <div class="voting-screen"><button class="next-button">Next</button><button class="back-button"
            onclick="this.parentElement.hidden=true;document.querySelector('.${destination}').hidden=false">Back</button></div>
        <button class="start-voting-button" hidden>Start</button>
        <div class="election-item" hidden>
            <button class="click-to-vote-button"
                onclick="this.parentElement.hidden=true;document.querySelector('.start-voting-button').hidden=false">Choose</button>
        </div>`)
    for (const [destination, branch] of [["start-voting-button", "P5a"], ["election-item", "P5b"]]) {
        await show(destination)
        let restarts = 0
        await checkBackControl(page, branch, async () => {
            assert.equal(await page.locator(".start-voting-button").isVisible(), true)
            restarts++
        })
        assert.equal(restarts, 1)
        await show(destination)
        await assert.rejects(checkBackControl(page, branch === "P5a" ? "P5b" : "P5a", async () => {
            restarts++
        }))
        assert.equal(restarts, 1, "A wrong Back destination cannot restart the case")
    }
})
