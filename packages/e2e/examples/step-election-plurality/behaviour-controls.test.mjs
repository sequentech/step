// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {strict as assert} from "node:assert"
import {test} from "node:test"
import {chromium} from "playwright-core"
import {checkNext} from "./behaviour-controls.mjs"

test("the voter can distinguish a warning, a blocking refusal and a direct review",async t=>{
    const browser = await chromium.launch()
    t.after(()=>browser.close())
    const page=await browser.newPage()
    page.setDefaultTimeout(1200)
    const fixture = async kind=>{
        const dialog='<div class="ballot-validation-dialog"><div class="dialog-paper"><span class="dialog-title-text">'+
            (kind==="warn"?"Review your ballot":"Invalid or blank vote")+'</span>'+
            (kind==="refuse"?"":'<button class="cancel-button"></button>')+
            '<button class="ok-button" onclick="paper.remove();'+(kind==="refuse"?"":"review.hidden=false")+'">OK</button></div></div>'
        await page.setContent('<div class="voting-screen"><button class="next-button" onclick="paper.hidden=false">Next</button></div>'+
            '<div id="paper" hidden>'+(kind==="review"?"":dialog)+'</div>'+
            '<div id="review" class="review-screen" '+(kind==="review"?"":"hidden")+'><button class="cast-ballot-button">Cast</button></div>')
        if(kind==="refuse") await page.locator("#review").evaluate(el=>el.remove())
    }
    for (const kind of ["review","warn","invalid","refuse"]) {
        await fixture(kind)
        await checkNext(page,kind)
    }
    await fixture("refuse")
    await assert.rejects(checkNext(page,"invalid"))
})
