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
const CUSTOM_CSS = `
.${ROW_CLASS}--total-valid-votes td,
.${ROW_CLASS}--total-valid-votes th {
    font-weight: 700;
}
`
const validVotesValue = `.${ROW_CLASS}--total-valid-votes .${VALUE_CELL_CLASS}`
const eligibleCensusValue = `.${ROW_CLASS}--eligible-census .${VALUE_CELL_CLASS}`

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
        const modifiers: string[] = await browser.execute(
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
        const shown =
            modifiers[modifiers.length - 1] === WEIGHT_MODIFIER ? modifiers.slice(0, -1) : modifiers
        browser.assert.deepStrictEqual(shown, ROW_MODIFIERS)
    })

    test("lets custom CSS restyle a single row", function (browser: NightwatchAPI) {
        browser.assert.not
            .cssProperty(validVotesValue, "font-weight", "700")
            .execute(
                function (css: string) {
                    const style = document.createElement("style")
                    style.textContent = css
                    document.head.appendChild(style)
                },
                [CUSTOM_CSS]
            )
            .assert.cssProperty(validVotesValue, "font-weight", "700")
            .assert.not.cssProperty(eligibleCensusValue, "font-weight", "700")
    })

    after(function (browser) {
        browser.end()
    })
})
