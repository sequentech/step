// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {readFile} from "node:fs/promises"
import {
    test as votingTest,
    expect,
    eventPath as votingEventPath,
    IDS,
} from "../../../voting-portal/test/journeys/fixtures"
import {serveDist} from "@sequentech/ui-test-kit/server/static"
import {loadCore} from "@sequentech/ui-test-kit/wasm/node"
import type {IDecodedVoteContest} from "sequent-core"
import {EElectionEventContestEncryptionPolicy} from "@sequentech/ui-core"
import {verifierServices, eventPath, serveVerifier, routeVerifier} from "./fixtures"
import {withVoterCredentials} from "../../../voting-portal/test/journeys/credential"

const test = votingTest.extend<{}, {verifierDist: Awaited<ReturnType<typeof serveDist>>}>({
    verifierDist: [
        // Playwright requires destructuring even without fixture dependencies.
        // eslint-disable-next-line no-empty-pattern
        async ({}, use, workerInfo) => {
            const dist = await serveVerifier(workerInfo)
            try {
                await use(dist)
            } finally {
                await dist.close()
            }
        },
        {scope: "worker"},
    ],
})

for (const policy of [
    EElectionEventContestEncryptionPolicy.SINGLE_CONTEST,
    EElectionEventContestEncryptionPolicy.MULTIPLE_CONTESTS,
]) {
    test(`voting portal ${policy} audit download verifies unchanged in the production verifier`, async ({
        page,
        context,
        portal,
        verifierDist,
    }) => {
        Object.assign(portal.data.event.presentation, {contest_encryption_policy: policy})
        portal.data.style.ballot_eml = JSON.stringify(portal.data.ballot)
        portal.publish()
        await page.goto(`${portal.origin}${votingEventPath}?lang=en`)
        await page.getByRole("button", {name: /click to vote/i}).click()
        await page.getByRole("button", {name: "Start Voting", exact: true}).click()
        await page.getByRole("checkbox", {name: /Alice Example/}).check()
        await page.getByRole("button", {name: "Next", exact: true}).click()
        const hash = (await page.getByText(/^Your Ballot ID:/).textContent())?.match(
            /[0-9a-f]{64}/
        )?.[0]
        expect(hash).toMatch(/^[0-9a-f]{64}$/)
        await page.getByRole("button", {name: "Audit ballot", exact: true}).click()
        await page.getByRole("button", {name: "Yes, discard my ballot to audit"}).click()
        const downloading = page.waitForEvent("download")
        await page.getByRole("button", {name: "Download", exact: true}).click()
        const download = await downloading
        const bytes = await readFile((await download.path())!)
        const core = await loadCore()
        const audit = JSON.parse(bytes.toString())
        expect(typeof audit.config.public_key.configuration_id).toBe("string")
        const multiple = policy === EElectionEventContestEncryptionPolicy.MULTIPLE_CONTESTS
        expect(typeof audit.contests === "string").toBe(multiple)
        const decoded = (
            multiple
                ? core.decode_auditable_multi_ballot_js(audit)
                : core.decode_auditable_ballot_js(audit)
        ) as IDecodedVoteContest[]
        expect(decoded[0].choices.filter(({selected}) => selected >= 0)).toEqual([
            {id: IDS.alice, selected: 0, write_in_text: null},
        ])
        expect(portal.graphql.callsTo("InsertCastVote")).toEqual([])

        // A second application origin in this context starts a separate OIDC session.
        const verifier = verifierServices(verifierDist.origin)
        const unroute = await routeVerifier(context, verifier)
        try {
            verifier.publishedStyles.push(portal.data.ballot)
            await page.goto(`${verifier.origin}${eventPath}`)
            await page.getByTestId("drop-input-file").setInputFiles({
                name: download.suggestedFilename(),
                mimeType: "application/json",
                buffer: bytes,
            })
            await page.getByRole("textbox", {name: "Ballot ID", exact: true}).fill(hash!)
            await page.getByRole("button", {name: "Next", exact: true}).click()
            await expect(
                page.getByRole("heading", {name: "Verify your ballot selections"})
            ).toBeVisible()
            await expect(page.getByText("Alice Example", {exact: true})).toBeVisible()
            await expect(page.getByText("Bob Example", {exact: true})).toHaveCount(0)
            await expect(page.getByText(hash!, {exact: true})).toHaveCount(2)
            expect(verifier.oidc.tokenRequests[0]).toMatchObject({status: 200, pkce: "valid"})
        } finally {
            await unroute()
            expect(verifier.violations.list(), "unexpected verifier requests").toEqual([])
        }
    })
}

test("with voter credentials, the audit download's signature and credential verify in the production verifier", async ({
    page,
    context,
    portal,
    verifierDist,
}) => {
    const credentials = withVoterCredentials(portal)
    await page.goto(`${portal.origin}${votingEventPath}?lang=en`)
    await page.getByRole("button", {name: /click to vote/i}).click()
    await page.getByRole("button", {name: "Start Voting", exact: true}).click()
    await page.getByRole("checkbox", {name: /Alice Example/}).check()
    await page.getByRole("button", {name: "Next", exact: true}).click()
    const hash = (await page.getByText(/^Your Ballot ID:/).textContent())?.match(
        /[0-9a-f]{64}/
    )?.[0]
    expect(hash).toMatch(/^[0-9a-f]{64}$/)
    const audit = page.getByRole("button", {name: "Audit ballot", exact: true})
    await expect(audit).toBeEnabled()
    await audit.click()
    await page.getByRole("button", {name: "Yes, discard my ballot to audit"}).click()
    const downloading = page.waitForEvent("download")
    await page.getByRole("button", {name: "Download", exact: true}).click()
    const download = await downloading
    const bytes = await readFile((await download.path())!)
    const ballot = JSON.parse(bytes.toString())
    expect(credentials.issued).toHaveLength(1)
    expect(ballot.voter_credential).toEqual(credentials.issued[0])
    const core = await loadCore()
    expect(core.verify_ballot_signature_js(hash, IDS.election, ballot)).toBe(true)
    expect(
        core.verify_voter_credential_js(
            ballot.voter_credential,
            credentials.issuer,
            IDS.tenant,
            IDS.event,
            ballot.voter_signing_pk
        )
    ).toBe(true)
    expect(portal.graphql.callsTo("InsertCastVote")).toEqual([])

    const verifier = verifierServices(verifierDist.origin)
    const unroute = await routeVerifier(context, verifier)
    try {
        verifier.publishedStyles.push(portal.data.ballot)
        await page.goto(`${verifier.origin}${eventPath}`)
        await page.getByTestId("drop-input-file").setInputFiles({
            name: download.suggestedFilename(),
            mimeType: "application/json",
            buffer: bytes,
        })
        await page.getByRole("textbox", {name: "Ballot ID", exact: true}).fill(hash!)
        await page.getByRole("button", {name: "Next", exact: true}).click()
        await expect(
            page.getByRole("heading", {name: "Verify your ballot selections"})
        ).toBeVisible()
        await expect(page.getByText("Alice Example", {exact: true})).toBeVisible()

        await page.getByRole("link", {name: "Back", exact: true}).click()
        const forged = structuredClone(ballot)
        const signature = Buffer.from(forged.voter_credential.signature, "base64")
        signature[signature.length - 1] ^= 1
        forged.voter_credential.signature = signature.toString("base64")
        // Only the credential check can refuse this copy.
        expect(core.verify_ballot_signature_js(hash, IDS.election, forged)).toBe(true)
        expect(() =>
            core.verify_voter_credential_js(
                forged.voter_credential,
                credentials.issuer,
                IDS.tenant,
                IDS.event,
                forged.voter_signing_pk
            )
        ).toThrow()
        await page.getByTestId("drop-input-file").setInputFiles({
            name: "forged.json",
            mimeType: "application/json",
            buffer: Buffer.from(JSON.stringify(forged)),
        })
        await expect(page.getByRole("alert")).toBeVisible()
        await expect(page.getByRole("button", {name: "Next", exact: true})).toBeDisabled()
        await expect(
            page.getByRole("heading", {name: "Verify your ballot selections"})
        ).toHaveCount(0)
    } finally {
        await unroute()
        expect(verifier.violations.list(), "unexpected verifier requests").toEqual([])
    }
})
