// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import assert from "node:assert/strict"

export async function checkNext(page, outcome) {
    const next = page.locator(".voting-screen .next-button")
    const paper = page.locator(".ballot-validation-dialog .dialog-paper")
    const review = page.locator(".review-screen .cast-ballot-button")
    await next.click()
    await review.or(paper).first().waitFor()
    if (outcome === "review") {
        assert.equal(await paper.count(), 0)
        await review.waitFor()
        return
    }
    assert(["warn","invalid","refuse"].includes(outcome))
    await paper.waitFor()
    assert.equal((await paper.locator(".dialog-title-text").innerText()).trim(),
        outcome === "warn" ? "Review your ballot" : "Invalid or blank vote")
    assert.equal(await paper.locator(".cancel-button").count(), outcome==="refuse" ? 0 : 1)
    await paper.locator(".ok-button").click()
    await paper.waitFor({state:"hidden"})
    if (outcome==="refuse") {
        await next.waitFor()
        assert.equal(await review.count(),0)
    } else await review.waitFor()
}

export async function checkBehaviour(page,name) {
    const items = page.locator(".voting-screen .contest .candidate-item")
    const item = label => items.filter({has:page.getByText(label,{exact:true})})
    const click = label => item(label).locator(".candidate-title").click()
    const rank = async (label, ordinal) => {
        await item(label).locator(".candidate-position-select [role=combobox]").click()
        const options=page.locator(".candidate-preference-options li.candidate-preference-option")
        await options.nth(ordinal).click()
        await options.first().waitFor({state:"hidden"})
    }
    if(name.startsWith("BB2")) {
        const over=["BB2f","BB2g"].includes(name)
        await click(over?"Alice":"Invalid vote")
        if(over) await click("Bob")
        if(["BB2a","BB2b"].includes(name)) await click("Alice")
        if(over || ["BB2a","BB2b"].includes(name)){
            const marked=[]
            for(const field of await items.all()){
                if(await field.locator("input.candidate-input").first().isChecked())
                    marked.push((await field.locator(".candidate-title").innerText()).trim())
            }
            assert.deepEqual(marked,over?["Alice","Bob"]:name==="BB2a"?["Invalid vote","Alice"]:["Alice"])
        }
    } else if(name.startsWith("BB5")){
        await rank("Alice",1)
        await rank("Bob",["BB5a","BB5b"].includes(name)?1:3)
    }
    const outcomes={BB1b:"warn",BB1d:"refuse",BB2d:"warn",BB2e:"refuse",BB2g:"invalid",
        BB5a:"invalid",BB5b:"refuse",BB5c:"invalid",BB5d:"refuse"}
    await checkNext(page,outcomes[name]??"review")
    if(outcomes[name]==="refuse"){
        if(name==="BB2e") await click("Invalid vote")
        if(name.startsWith("BB5")) await rank("Bob",2)
        else await click("Alice")
        await checkNext(page,"review")
    }
    const notes=page.locator(".review-screen .contest-validation-info, .review-screen .contest-validation-warning")
    if(name==="BB1a") assert.equal(await notes.count(),0)
    if(["BB1b","BB1c","BB2d"].includes(name)){
        assert.equal(await notes.count(),1)
        assert.equal(await notes.getAttribute("data-warn-id"),name==="BB2d"?"errors.explicit.alert":"errors.implicit.blankVote")
        assert.equal((await notes.locator(".warn-box-severity").innerText()).trim().replace(/:$/,"").trim(),"Information")
        const message=await notes.locator(".warn-box-content").evaluate(el=>{
            const copy=el.cloneNode(true)
            copy.querySelectorAll(".warn-box-severity").forEach(n=>n.remove())
            return copy.textContent.trim().replace(/\s+/g," ")
        })
        assert.equal(message,name==="BB2d"?"Selection marked will be considered invalid vote.":"You have not selected any candidate.")
    }
}
