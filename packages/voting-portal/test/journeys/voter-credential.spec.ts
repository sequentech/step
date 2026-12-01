// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {test, expect, IDS} from "./fixtures"
import {review} from "./flow"
import {
    ballotSigningBytes,
    verifiesVoterSignature,
    voterSubject,
    withVoterCredentials,
} from "./credential"
import {loadCore} from "@sequentech/ui-test-kit/wasm/node"

test("with voter credentials, the cast ballot carries the browser key's signature and its credential", async ({
    page,
    portal,
}) => {
    let answer!: () => void
    const credentials = withVoterCredentials(portal, {
        hold: new Promise((resolve) => (answer = resolve)),
    })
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
    expect(ballotId).toMatch(/^[0-9a-f]{64}$/)
    await cast.click()
    await expect(page).toHaveURL(/\/confirmation/)
    await expect(page.getByTestId("ballot-id").first()).toHaveText(ballotId!)

    const [request] = portal.graphql.callsTo("IssueVoterCredential")
    const [insert] = portal.graphql.callsTo("InsertCastVote")
    expect(insert.variables).toMatchObject({electionId: IDS.election, ballotId})
    const ballot = JSON.parse(String(insert.variables.content))
    expect(ballot.voter_signing_pk).toBe(request.variables.voterSigningPk)
    expect(Buffer.from(ballot.voter_signing_pk, "base64")).toHaveLength(65)
    const signs = (signedBallotId: string) =>
        verifiesVoterSignature(
            ballot.voter_signing_pk,
            ballot.voter_ballot_signature,
            ballotSigningBytes(signedBallotId, IDS.election, ballot)
        )
    expect(signs(ballotId!)).toBe(true)
    expect(signs("0".repeat(64))).toBe(false)
    expect(credentials.issued).toHaveLength(1)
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

test("a credential that the published issuer did not sign leaves the ballot uncastable", async ({
    page,
    portal,
}) => {
    withVoterCredentials(portal, {published: "another key"})
    await review(page, portal)
    await expect(page.getByRole("alert")).toContainText(
        "An unknown error occurred while casting your vote"
    )
    await expect(page.getByRole("button", {name: "Cast ballot", exact: true})).toBeDisabled()
    await expect(page.getByRole("button", {name: "Audit ballot", exact: true})).toBeDisabled()
    expect(portal.graphql.callsTo("IssueVoterCredential")).toHaveLength(1)
    expect(portal.graphql.callsTo("InsertCastVote")).toEqual([])
})

test("the voter subject is the digest sequent-core makes", () => {
    // The same vector as sequent-core's tests/voter_credentials.rs.
    expect(
        voterSubject(
            "90505c8a-23a9-4cdf-a26b-4e19f6a097d5",
            "11111111-2222-4333-8444-555555555555",
            "pseudonym-1"
        )
    ).toBe("5f3b3e9d978fc5b3f3219b574272dce23c5574a8bea615c2e79e228a826e87b6")
})
