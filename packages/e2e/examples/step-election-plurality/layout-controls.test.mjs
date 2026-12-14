// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import assert from "node:assert/strict"
import {test} from "node:test"
import {chromium} from "playwright-core"
import {checkBackControl, checkBallotControls, checkMarkingPolicy, checkStartControls, checkVisitOrders, isLayoutCase, layoutLanguage} from "./layout-controls.mjs"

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
    assert(!isLayoutCase("P11a"))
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

const candidateRows = round => ["Alice", "Bob", "Carol"].map(name =>
    '<div class="candidate-item"><input class="candidate-input" type="checkbox">' +
    (round ? '<span class="candidate-unchecked-icon"></span>' : '<span></span>') +
    '<span class="candidate-title">' + name + '</span></div>').join("")
const screen = markup => '<div class="voting-screen"><div class="contest">' + markup + '</div></div>'

test("private DOM distinguishes collapse/expanded/list-checkbox states", async t => {
    const browser = await chromium.launch()
    t.after(() => browser.close())
    const page = await browser.newPage()
    page.setDefaultTimeout(1200)
    const show = (expanded, checkbox) => {
        const toggle = expanded === null ? "" : `<button class="candidates-list-toggle"
            aria-expanded="${expanded}" aria-controls="«r0»-panel"
            onclick="this.setAttribute('aria-expanded','true');document.getElementById('«r0»-panel').hidden=false">Expand</button>`
        return page.setContent(screen(`<div class="candidates-list">${toggle}
            ${checkbox ? '<input class="candidates-list-checkbox" type="checkbox">' : ""}
            <div id="«r0»-panel" ${expanded === false ? "hidden" : ""}>${candidateRows(false)}</div></div>`))
    }
    for (const [id, expected] of [["P6a", null], ["P6b", true], ["P6c", false]]) {
        await show(expected, true)
        await checkBallotControls(page, id)
        assert(await page.getByText("Alice", {exact:true}).isVisible())
    }
    await show(true, true)
    await assert.rejects(checkBallotControls(page, "P6c"))
    await checkBallotControls(page, "P7a")
    await assert.rejects(checkBallotControls(page, "P7b"))
    await show(null, false)
    await checkBallotControls(page, "P7b")
})

test("private DOM distinguishes translated and missing descriptions and ordered headings", async t => {
    const browser = await chromium.launch()
    t.after(() => browser.close())
    const page = await browser.newPage()
    for (const [id, start, contest] of [
        ["P9a", "Choose the city council.", "Choose one councillor."],
        ["P9b", "Choisissez le conseil municipal.", "Choisissez un conseiller."],
        ["P9c", "The council meets monthly.", ""],
    ]) {
        await page.setContent(`<button class="start-voting-button">Start</button>
            <p class="screen-description">${start}</p>` +
            screen(`<div class="contest-description">${contest}</div>`))
        await checkStartControls(page,id)
        await checkBallotControls(page,id)
    }
    assert.equal(layoutLanguage("P9b"), "fr")
    assert.equal(layoutLanguage("P9a"), "en")
    await assert.rejects(checkStartControls(page, "P9b"))
    for (const [id, desc] of [["P12a", '<p class="contest-description">Choose one councillor.</p>'], ["P12b", ""]]) {
        await page.setContent(screen(desc))
        await checkBallotControls(page, id)
    }
    const headings = (northFirst = true) => screen((northFirst ? ["North ward","South ward"] : ["South ward","North ward"])
        .map(value => `<div class="candidates-list"><h3 class="candidates-list-title">${value}</h3></div>`).join("") +
        '<h4 class="candidates-subtype-title">Incumbents</h4>')
    await page.setContent(headings())
    await checkBallotControls(page, "P10a")
    await assert.rejects(checkBallotControls(page, "P10b"))
    await page.setContent(headings(false))
    await checkBallotControls(page, "P10b")
})

test("private DOM distinguishes all-candidate icon styles and computed columns", async t => {
    const browser = await chromium.launch()
    t.after(() => browser.close())
    const page = await browser.newPage({viewport:{height:900,width:1280}})
    for (const [round,count] of [[true,2],[false,1]]) {
        await page.setContent(screen(`<div class="candidates-singles-container" style="column-count:${count}">
            ${candidateRows(round)}</div>`))
        await checkBallotControls(page, round ? "P13a" : "P13b")
        await checkBallotControls(page, count === 2 ? "P14a" : "P14b")
        await assert.rejects(checkBallotControls(page, round ? "P13b" : "P13a"))
        await assert.rejects(checkBallotControls(page, count === 2 ? "P14b" : "P14a"))
    }
})

test("private DOM verifies subtype order, key fallback and the English reader's default text", async t => {
    const browser = await chromium.launch()
    t.after(() => browser.close())
    const page = await browser.newPage()
    for (const [id, headings] of [["P15a", ["Incumbents","Newcomers"]], ["P15b", ["Newcomers","Incumbents"]]]) {
        await page.setContent(screen(headings.map(value => `<h4 class="candidates-subtype-title">${value}</h4>`).join("")))
        await checkBallotControls(page,id)
        await assert.rejects(checkBallotControls(page,id === "P15a" ? "P15b" : "P15a"))
    }
    for (const id of ["P22a","P22b"]) {
        await page.setContent(screen('<div class="candidates-list"><h3 class="candidates-list-title">north</h3></div>' +
            '<div class="candidates-list"><h3 class="candidates-list-title">south</h3></div>' +
            '<h4 class="candidates-subtype-title">incumbent</h4>'))
        await checkBallotControls(page,id)
        await page.locator(".candidates-list-title").first().evaluate(node => {node.textContent = "North ward"})
        await assert.rejects(checkBallotControls(page,id))
    }
    for (const [id,value] of [["P17a","Choisissez le conseil municipal."],["P17b","The council meets monthly."]]) {
        assert.equal(layoutLanguage(id), "en")
        await page.setContent(`<button class="start-voting-button">Start</button><p class="screen-description">${value}</p>`)
        await checkStartControls(page,id)
        await assert.rejects(checkStartControls(page,id === "P17a" ? "P17b" : "P17a"))
    }
})

test("private DOM requires all eight complete visits, testing an unchanged vs changing order", async t => {
    const browser = await chromium.launch()
    t.after(() => browser.close())
    const page = await browser.newPage()
    let starts
    async function exercise(lists, changing, id, malformed = false) {
        starts = 0
        const rows = lists ? ["South ward","East ward","North ward"] : ["Alice","Bob","Carol"]
        await page.setContent('<button class="start-voting-button">Start</button>' +
            '<div class="voting-screen" hidden><button class="next-button">Next</button>' +
            '<button class="back-button" onclick="this.parentElement.hidden=true;document.querySelector(\'.start-voting-button\').hidden=false">Back</button>' +
            '<div class="contest" id="rows"></div></div>')
        const startVoting = async () => {
            starts++
            const order = changing && starts % 2 === 0 ? rows.slice().reverse() : rows
            const shown = malformed && starts === 3 ? order.slice(1) : order
            await page.evaluate(({lists, shown}) => {
                document.getElementById("rows").innerHTML = shown.map(text => lists
                    ? `<div class="candidates-list"><h3 class="candidates-list-title">${text}</h3></div>`
                    : `<div class="candidate-item"><span class="candidate-title">${text}</span></div>`).join("")
                document.querySelector(".start-voting-button").hidden = true
                document.querySelector(".voting-screen").hidden = false
            },{lists,shown})
        }
        await startVoting()
        await checkVisitOrders(page,id,startVoting)
    }
    for (const [lists, changing, id] of [[true,false,"P16a"],[true,true,"P16b"],[false,true,"P21a"],[false,false,"P21b"]]) {
        await exercise(lists,changing,id)
        assert.equal(starts,8)
        await assert.rejects(exercise(lists,!changing,id))
        await assert.rejects(exercise(lists,changing,id,true))
    }
})

test("private DOM distinguishes radio from cumulative marking and ends with Bob only", async t => {
    const browser = await chromium.launch()
    t.after(() => browser.close())
    const page = await browser.newPage()
    const show = radio => page.setContent(screen(candidateRows(false))).then(() => page.evaluate(radio => {
        const inputs = [...document.querySelectorAll("input.candidate-input")]
        for (const input of inputs) {
            input.nextElementSibling.nextElementSibling.addEventListener("click", () => {
                if (radio) inputs.filter(item => item !== input).forEach(item => {item.checked = false})
                input.checked = !input.checked
            })
        }
    },radio))
    for (const [radio,id] of [[true,"P19a"],[false,"P19b"]]) {
        await show(radio)
        await checkMarkingPolicy(page,id)
        assert.deepEqual(await page.locator(".candidate-item:has(input:checked) .candidate-title").allInnerTexts(),["Bob"])
        await show(radio)
        await assert.rejects(checkMarkingPolicy(page,id === "P19a" ? "P19b" : "P19a"))
    }
})
