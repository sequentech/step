// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import assert from "node:assert/strict"

const ids = new Set([
    "P3a", "P3b", "P4a", "P4b", "P5a", "P5b", "P6a", "P6b", "P6c", "P7a", "P7b",
    "P9a", "P9b", "P9c", "P10a", "P10b", "P12a", "P12b", "P13a", "P13b", "P14a", "P14b",
    "P15a", "P15b", "P16a", "P16b", "P17a", "P17b", "P19a", "P19b", "P21a", "P21b", "P22a", "P22b",
])
export const isLayoutCase = id => ids.has(id)
const title = ".screen-title-text"
const start = ".start-voting-button"
const declaration = ".security-confirmation-checkbox"
const next = ".voting-screen .next-button"
const back = ".voting-screen .back-button"
const chooser = ".election-item .click-to-vote-button"
const voting = ".voting-screen"
const candidates = voting + " .contest .candidate-item"
const list = voting + " .candidates-list"
const toggle = list + " .candidates-list-toggle"
const round = ".candidate-unchecked-icon, .candidate-checked-icon"
const texts = async (page, css) => (await page.locator(css).allInnerTexts()).map(value => value.trim())
const startDescriptions = {
    P9a: "Choose the city council.",
    P9b: "Choisissez le conseil municipal.",
    P9c: "The council meets monthly.",
    P17a: "Choisissez le conseil municipal.",
    P17b: "The council meets monthly.",
}
const contestDescriptions = {
    P9a: "Choose one councillor.",
    P9b: "Choisissez un conseiller.",
    P12a: "Choose one councillor.",
}

export const layoutLanguage = id => id === "P9b" ? "fr" : "en"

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
        case "P9a":
        case "P9b":
        case "P9c":
        case "P17a":
        case "P17b":
            assert.deepEqual(await texts(page, ".screen-description"), [startDescriptions[id]])
            return
        default:
            assert(isLayoutCase(id))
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

export async function checkBallotControls(page, id) {
    assert(isLayoutCase(id))
    const alice = page.locator(candidates + " .candidate-title").filter({hasText: /^Alice$/})
    const singleList = page.locator(list)
    const control = page.locator(toggle)
    switch (id) {
        case "P6a":
        case "P6b":
        case "P6c":
            assert.equal(await singleList.count(), 1)
            assert.equal(await alice.count(), 1)
            if (id === "P6a") {
                assert.equal(await control.count(), 0)
            } else {
                assert.equal(await control.count(), 1)
                assert.equal(await control.getAttribute("aria-expanded"), id === "P6b" ? "true" : "false")
                if (id === "P6c") {
                    assert.equal(await alice.isVisible(), false)
                    const panelId = await control.getAttribute("aria-controls")
                    assert(panelId && panelId.length <= 128)
                    await control.click()
                    await page.locator(toggle + '[aria-expanded="true"]').waitFor()
                    await page.waitForFunction(id => {
                        const panel = document.getElementById(id)
                        return panel && panel.getBoundingClientRect().height > 0
                            && getComputedStyle(panel).visibility === "visible"
                    }, panelId)
                }
            }
            await alice.waitFor()
            return
        case "P7a":
        case "P7b":
            assert.equal(await singleList.count(), 1)
            assert.equal(await singleList.locator(".candidates-list-checkbox").count(), id === "P7a" ? 1 : 0)
            assert.equal(await page.locator(candidates + " input.candidate-input").count(), 3)
            return
        case "P9a":
        case "P9b":
        case "P12a":
        case "P12b":
            assert.deepEqual(await texts(page, voting + " .contest .contest-description"),
                id === "P12b" ? [] : [contestDescriptions[id]])
            return
        case "P10a":
        case "P10b":
            assert.deepEqual(await texts(page, list + " .candidates-list-title"),
                id === "P10a" ? ["North ward", "South ward"] : ["South ward", "North ward"])
            assert.deepEqual(await texts(page, voting + " .candidates-subtype-title"), ["Incumbents"])
            return
        case "P15a":
        case "P15b":
            assert.deepEqual(await texts(page, voting + " .candidates-subtype-title"),
                id === "P15a" ? ["Incumbents", "Newcomers"] : ["Newcomers", "Incumbents"])
            return
        case "P22a":
        case "P22b":
            assert.deepEqual(await texts(page, list + " .candidates-list-title"), ["north", "south"])
            assert.deepEqual(await texts(page, voting + " .candidates-subtype-title"), ["incumbent"])
            return
        case "P13a":
        case "P13b": {
            const rows = page.locator(candidates)
            assert.equal(await rows.count(), 3)
            for (const row of await rows.all()) {
                assert.equal(await row.locator("input.candidate-input").count(), 1)
                assert.equal(await row.locator(round).count(), id === "P13a" ? 1 : 0)
            }
            return
        }
        case "P14a":
        case "P14b": {
            const singles = page.locator(voting + " .candidates-singles-container")
            assert.equal(await singles.count(), 1)
            assert.equal(await singles.evaluate(el => getComputedStyle(el).columnCount), id === "P14a" ? "2" : "1")
            return
        }
    }
}

const listOrder = ["South ward", "East ward", "North ward"]
const candidateOrder = ["Alice", "Bob", "Carol"]

export async function checkVisitOrders(page, id, startVoting) {
    if (!["P16a", "P16b", "P21a", "P21b"].includes(id)) return
    const lists = id.startsWith("P16")
    const selector = lists ? list + " .candidates-list-title" : candidates + " .candidate-title"
    const expected = lists ? listOrder : candidateOrder
    const observations = []
    for (let visit = 0; visit < 8; visit++) {
        if (visit) {
            await page.locator(back).click()
            await page.locator(next).waitFor({state: "hidden"})
            await page.locator(start).waitFor()
            assert.equal(await page.locator(chooser).first().isVisible(), false)
            await startVoting()
        }
        const actual = await texts(page, selector)
        // Every visit must show the same complete set. Sampling duplicate or missing rows
        // must never satisfy the shuffled-order check.
        assert.deepEqual([...actual].sort(), [...expected].sort())
        if (id === "P16a") assert.deepEqual(actual, listOrder)
        observations.push(actual)
    }
    const orders = new Set(observations.map(rows => JSON.stringify(rows)))
    if (id === "P16b" || id === "P21a") assert(orders.size >= 2)
    else assert.equal(orders.size, 1)
}

export async function checkMarkingPolicy(page, id) {
    if (id !== "P19a" && id !== "P19b") return
    const label = name => page.locator(candidates + " .candidate-title").filter({
        hasText: name === "Alice" ? /^Alice$/ : /^Bob$/,
    })
    const marked = () => texts(page, candidates + ':has(input.candidate-input:checked) .candidate-title')
    assert.deepEqual(await marked(), [])
    await label("Alice").click()
    assert.deepEqual(await marked(), ["Alice"])
    await label("Bob").click()
    if (id === "P19a") {
        assert.deepEqual(await marked(), ["Bob"])
    } else {
        assert.deepEqual((await marked()).sort(), ["Alice", "Bob"])
        await label("Alice").click()
        assert.deepEqual(await marked(), ["Bob"])
    }
}
