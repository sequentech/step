// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import assert from "node:assert/strict"
import {test} from "node:test"
import {chromium} from "playwright-core"
import {kioskEntry, checkBackControl, checkBallotControls, checkMarkingPolicy, checkStartControls, checkVisitOrders, checkTwoContestReview, chooseExpectedSlate, isLayoutCase, layoutLanguage, layoutViewport, openCouncilElectionInExpectedOrder, selectAcrossContestPages} from "./layout-controls.mjs"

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
    assert(!isLayoutCase("P18c"))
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
    for (const id of ["P18a","P18b"]) {
        assert(isLayoutCase(id))
        await show(false)
        await checkMarkingPolicy(page,id)
        assert.deepEqual((await page.locator(".candidate-item:has(input:checked) .candidate-title").allInnerTexts()).sort(),["Alice","Bob"])
    }
    for (const [radio,id] of [[true,"P19a"],[false,"P19b"]]) {
        await show(radio)
        await checkMarkingPolicy(page,id)
        assert.deepEqual(await page.locator(".candidate-item:has(input:checked) .candidate-title").allInnerTexts(),["Bob"])
        await show(radio)
        await assert.rejects(checkMarkingPolicy(page,id === "P19a" ? "P19b" : "P19a"))
    }
})

test("explicit invalid candidate appears in exactly the intended container", async t => {
    const browser = await chromium.launch()
    t.after(() => browser.close())
    const page = await browser.newPage()
    for (const [id, position] of [["P2a", "top"], ["P2b", "bottom"]]) {
        await page.setContent(`<div class="voting-screen"><div class="candidates-${position}-blank-invalid">
            <span class="candidate-title">Invalid vote</span></div></div>`)
        await checkBallotControls(page, id)
        await assert.rejects(checkBallotControls(page, id === "P2a" ? "P2b" : "P2a"))
    }
})

test("grouped and separate contest pages visit real controls and verify per-contest selections", async t => {
    const browser = await chromium.launch()
    t.after(() => browser.close())
    const page = await browser.newPage()
    page.setDefaultTimeout(1200)
    const council = ["Council seats", "Alice"]
    const board = ["Board seats", "Dan"]
    const contest = ([name, candidate]) => `<section class="contest"><div class="contest-title-text">${name}</div>
        <label class="candidate-item"><input class="candidate-input" type="checkbox">
        <span class="candidate-title">${candidate}</span></label></section>`
    for (const [id, pages] of [["P1a", [[council, board]]], ["P1b", [[council], [board]]]]) {
        const render = (questions, index) => `<div class="voting-screen" ${index === 0 ? "" : "hidden"}>
            ${questions.map(contest).join("")}
            <button class="next-button" onclick="this.parentElement.remove();document.querySelector('.voting-screen, .review-screen').hidden=false">Next</button>
        </div>`
        await page.setContent(pages.map(render).join("").replace(/ hidden>/g, " data-hidden>") + `
            <div class="review-screen" hidden><div class="hash-text">Synthetic</div>
            ${[council, board].map(contest).join("")}</div>`)
        // Keep only the current page's controls in the DOM, as the real portal does.
        await page.evaluate(() => {
            const deferred = document.querySelector("[data-hidden]")
            if (!deferred) return
            deferred.remove()
            document.querySelector(".next-button").addEventListener("click", () => {
                document.body.prepend(deferred)
                document.querySelector(".review-screen").hidden = true
            }, {once: true})
        })
        await selectAcrossContestPages(page, id)
        await checkTwoContestReview(page, "P20a")
        await checkTwoContestReview(page, "P20c")
        await assert.rejects(checkTwoContestReview(page, "P20b"))
    }
    await page.setContent(`<div class="review-screen">${[board, council].map(contest).join("")}</div>`)
    await checkTwoContestReview(page, "P20b")
    await assert.rejects(checkTwoContestReview(page, "P20a"))
})

test("mobile slate visibility and localized stable IDs choose the expected card", async t => {
    const browser = await chromium.launch()
    t.after(() => browser.close())
    const page = await browser.newPage({viewport: layoutViewport("S1a")})
    page.setDefaultTimeout(1200)
    const show = (expanded, translated) => page.setContent(`<div class="voting-screen">
        ${[["blue","Blue team"],["green",translated ? "Équipe verte" : "Green team"]].map(([key,name]) => `
            <div class="slate-card" data-slate-id="${key}">
            <span class="slate-name">${name}</span>
            <button class="slate-candidate-list-toggle" aria-expanded="${expanded}">List</button>
            <div class="slate-candidate-list" ${expanded ? "" : "hidden"}>Members</div>
            <button class="slate-apply-button" onclick="document.querySelector('.slate-applied-notice-text').hidden=false;document.body.dataset.applied='${key}'">Choose</button>
            </div>`).join("")}
            <p class="slate-applied-notice-text" hidden>Slate applied</p>
        </div>`)
    await show(false, false)
    await assert.rejects(chooseExpectedSlate(page, "S1b"))
    await chooseExpectedSlate(page, "S1a")
    assert.equal(await page.locator("body").getAttribute("data-applied"), "blue")
    await show(true, false)
    await chooseExpectedSlate(page, "S1b")
    await assert.rejects(chooseExpectedSlate(page, "S2"))
    await show(true, true)
    await chooseExpectedSlate(page, "S2")
    assert.equal(await page.locator("body").getAttribute("data-applied"), "green")
})


test("election order follows both configured orders; City council opens by label", async t => {
    const browser = await chromium.launch()
    t.after(() => browser.close())
    const page = await browser.newPage()
    for (const [id, names] of [["P11a", ["City council", "School board"]], ["P11b", ["School board", "City council"]]]) {
        await page.setContent(names.map(name => `<div class="election-item"><h2 class="election-title">${name}</h2>
            <button class="click-to-vote-button" onclick="document.body.dataset.opened=this.previousElementSibling.textContent">Vote</button>
            </div>`).join(""))
        await assert.rejects(openCouncilElectionInExpectedOrder(page, id === "P11a" ? "P11b" : "P11a"))
        await openCouncilElectionInExpectedOrder(page, id)
        assert.equal(await page.locator("body").getAttribute("data-opened"), "City council")
    }
})

test("only the offered kiosk election displays an open vote button",async t => {
    const browser = await chromium.launch()
    t.after(() => browser.close())
    const page = await browser.newPage()
    page.setDefaultTimeout(1200)
    const item = (name,status,button) => '<div class="election-item"><div class="election-title">'+name+'</div><div class="election-open-status">'+status+'</div>'+(button?'<button class="click-to-vote-button"></button>':'')+'</div>'
    const offered = item("Kiosk offered","Open",true)
    await page.setContent(offered + item("Kiosk withheld","Closed",false))
    assert.equal(await (await kioskEntry(page)).count(),1)
    for (const bad of [item("Kiosk withheld","Open",false),item("Kiosk withheld","Closed",true)]) {
        await page.setContent(offered + bad)
        await assert.rejects(kioskEntry(page))
    }
})
