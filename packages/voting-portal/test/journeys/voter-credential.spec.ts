// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {test, expect, IDS} from "./fixtures"
import {review} from "./flow"
import {withVoterCredentials} from "./credential"
import {loadCore} from "@sequentech/ui-test-kit/wasm/node"

test("with voter credentials, the cast ballot carries the browser key's signature and its credential", async ({
    page,
    portal,
}) => {
    let answer!: () => void
    const credentials = withVoterCredentials(
        portal,
        new Promise((resolve) => (answer = resolve))
    )
    await review(page, portal)
    const cast = page.getByRole("button", {name: "Cast ballot", exact: true})
    const audit = page.getByRole("button", {name: "Audit ballot", exact: true})
    await expect.poll(() => portal.graphql.callsTo("IssueVoterCredential").length).toBe(1)
    await expect(cast).toBeDisabled()
    await expect(audit).toBeDisabled()

    answer()
    await expect(cast).toBeEnabled()
    await expect(audit).toBeEnabled()
    const ballotId = (await page.getByText(/^Your Ballot ID:/).textContent())?.match(
        /[0-9a-f]{64}/
    )?.[0]
    await cast.click()
    await expect(page).toHaveURL(/\/confirmation/)
    await expect(page.getByTestId("ballot-id").first()).toHaveText(ballotId!)

    const [request] = portal.graphql.callsTo("IssueVoterCredential")
    const [insert] = portal.graphql.callsTo("InsertCastVote")
    expect(insert.variables).toMatchObject({electionId: IDS.election, ballotId})
    const ballot = JSON.parse(String(insert.variables.content))
    expect(ballot.voter_signing_pk).toBe(request.variables.voterSigningPk)
    expect(Buffer.from(ballot.voter_signing_pk, "base64")).toHaveLength(65)
    expect(Buffer.from(ballot.voter_ballot_signature, "base64")).toHaveLength(64)
    expect(ballot.voter_credential).toEqual(credentials.issued[0])
    const core = await loadCore()
    expect(
        core.verify_voter_credential_js(
            ballot.voter_credential,
            credentials.issuer,
            IDS.tenant,
            IDS.event,
            ballot.voter_signing_pk
        )
    ).toBe(true)
})
