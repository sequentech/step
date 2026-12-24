// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {NightwatchAPI} from "nightwatch"

import {electionEventLink, testUrl} from ".."

const electionEventId = process.env.ADMIN_PORTAL_TEST_TALLY_ELECTION_EVENT_ID
const tallySessionId = process.env.ADMIN_PORTAL_TEST_TALLY_SESSION_ID
const configured = Boolean(electionEventId && tallySessionId)
const resultsTimeoutMs = 60_000

const ROW_CLASS = "seq-tally-results-participation-summary__row"
const VALUE_CELL_CLASS = "seq-tally-results-participation-summary__value-cell"
const ROW_MODIFIERS = [
    "eligible-census",
    "total-auditable-votes",
    "total-votes-counted",
    "total-valid-votes",
    "total-invalid-votes",
    "explicit-invalid-votes",
    "implicit-invalid-votes",
    "blank-votes",
    "explicit-blank-votes",
    "implicit-blank-votes",
]
const WEIGHT_MODIFIER = "weight"
// A color no tenant style uses, so the check does not depend on the tenant's own custom CSS.
const MARKER_COLOR = "rgb(1, 2, 3)"
const CUSTOM_CSS = `
.${ROW_CLASS}--total-valid-votes td,
.${ROW_CLASS}--total-valid-votes th {
    outline: 1px solid ${MARKER_COLOR};
}
`
const validVotesValue = `.${ROW_CLASS}--total-valid-votes .${VALUE_CELL_CLASS}`
const eligibleCensusValue = `.${ROW_CLASS}--eligible-census .${VALUE_CELL_CLASS}`

// Nightwatch logs a script that fails in the page and resolves its result as
// null instead of rejecting, so every script here returns a non-null value.
async function inPage<T>(step: string, action: () => PromiseLike<T | null>): Promise<T> {
    const result = await action()
    if (result === null) {
        throw new Error(`Could not ${step} in the tally results page`)
    }
    return result
}

function rowModifiers(browser: NightwatchAPI): Promise<string[]> {
    return inPage("read the participation summary rows", () =>
        browser.execute(
            function (rowClass: string) {
                const table = document.querySelector(
                    ".seq-tally-results-participation-summary__table"
                )
                const rows = table ? Array.from(table.querySelectorAll(`.${rowClass}`)) : []
                return rows.map((row) => {
                    const modifier = Array.from(row.classList).find((name) =>
                        name.startsWith(`${rowClass}--`)
                    )
                    return modifier ? modifier.slice(rowClass.length + 2) : ""
                })
            },
            [ROW_CLASS]
        )
    )
}

function outlineColors(browser: NightwatchAPI): Promise<Array<string | null>> {
    return inPage("read the outline colors of the value cells", () =>
        browser.execute(
            function (selectors: string[]) {
                return selectors.map((selector) => {
                    const element = document.querySelector(selector)
                    return element ? getComputedStyle(element).outlineColor : null
                })
            },
            [[validVotesValue, eligibleCensusValue]]
        )
    )
}

async function injectCss(browser: NightwatchAPI, css: string): Promise<void> {
    await inPage("inject custom CSS", () =>
        browser.execute(
            function (text: string) {
                const style = document.createElement("style")
                style.textContent = text
                document.head.appendChild(style)
                return true
            },
            [css]
        )
    )
}

describe("tally results CSS hooks", function () {
    const test = configured ? it : it.skip

    before(function (browser) {
        if (!configured) {
            return
        }
        browser
            .login()
            .navigateTo(`${testUrl}/${electionEventLink}/${electionEventId}`)
            .click({
                selector: "//*[@role='tab' and normalize-space()='Tally']",
                locateStrategy: "xpath",
            })
            .click({
                selector: `//tr[td[normalize-space()='${tallySessionId}']]//*[@data-testid='DescriptionIcon']`,
                locateStrategy: "xpath",
            })
            .waitForElementVisible(`.${ROW_CLASS}`, resultsTimeoutMs)
    })

    test("gives each participation summary row its modifier", async function (browser: NightwatchAPI) {
        const modifiers = await rowModifiers(browser)
        const shown =
            modifiers[modifiers.length - 1] === WEIGHT_MODIFIER ? modifiers.slice(0, -1) : modifiers
        browser.assert.deepStrictEqual(shown, ROW_MODIFIERS)
    })

    test("lets custom CSS restyle a single row", async function (browser: NightwatchAPI) {
        const [validVotesBefore, eligibleCensusBefore] = await outlineColors(browser)
        browser.assert.ok(validVotesBefore !== null, "Total Valid Votes value cell is shown")
        browser.assert.ok(eligibleCensusBefore !== null, "Eligible Census value cell is shown")
        browser.assert.notStrictEqual(validVotesBefore, MARKER_COLOR)
        await injectCss(browser, CUSTOM_CSS)
        const [validVotesAfter, eligibleCensusAfter] = await outlineColors(browser)
        browser.assert.strictEqual(validVotesAfter, MARKER_COLOR)
        browser.assert.strictEqual(eligibleCensusAfter, eligibleCensusBefore)
    })

    after(function (browser) {
        browser.end()
    })
})
