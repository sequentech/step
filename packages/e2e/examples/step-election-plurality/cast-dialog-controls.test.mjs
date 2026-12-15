// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import assert from "node:assert/strict"
import {test} from "node:test"
import {chromium} from "playwright-core"
import {castThroughExpectedDialog} from "./cast-dialog-controls.mjs"

const mock = (stages, count) => `
    <div class="review-screen"><button class="cast-ballot-button" onclick="advance()">Cast</button></div>
    <div class="confirm-cast-ballot-dialog" hidden><button class="ok-button" onclick="advance()">Yes</button></div>
    <div class="unfilled-contests-dialog" hidden><div class="unfilled-contest">
        <span class="unfilled-contest-name">Council seats</span>
        <span class="unfilled-contest-count">${count}</span>
    </div><button class="ok-button" onclick="advance()">Accept</button></div>
    <div class="confirmation-screen" hidden><span class="ballot-id-value-desktop">fixture</span></div>
    <div class="cast-ballot-error" hidden>Failed</div>
    <script>
        (() => {
        const stages = ${JSON.stringify(stages)};
        const targets = {none: ".confirmation-screen", unfilled: ".unfilled-contests-dialog",
            confirm: ".confirm-cast-ballot-dialog", error: ".cast-ballot-error"};
        window.advance = () => {
            Object.values(targets).forEach(selector => document.querySelector(selector).hidden = true);
            document.querySelector(targets[stages.shift()]).hidden = false;
        };
        })();
    </script>`

test("only the expected cast dialog can lead to the receipt", async t => {
    const browser = await chromium.launch()
    t.after(() => browser.close())
    const page = await browser.newPage()
    page.setDefaultTimeout(1500)
    const wait = locator => locator.waitFor()
    for (const [kind, stages] of [["none", ["none"]], ["confirm", ["confirm", "none"]], ["unfilled", ["unfilled", "none"]]]) {
        await page.setContent(mock(stages, "1 of 2"))
        assert.equal(await (await castThroughExpectedDialog(page, kind, wait)).innerText(), "fixture")
    }
    for (const [kind, stages, count] of [
        ["none", ["confirm"], "1 of 2"],
        ["confirm", ["none"], "1 of 2"],
        ["unfilled", ["unfilled", "confirm"], "1 of 2"],
        ["unfilled", ["unfilled"], "0 of 2"],
        ["none", ["error"], "1 of 2"],
    ]) {
        await page.setContent(mock(stages, count))
        await assert.rejects(castThroughExpectedDialog(page, kind, wait))
    }
})
