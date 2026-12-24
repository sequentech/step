// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {readFileSync} from "fs"
import {join} from "path"
import {EPublicBallotLookupPolicy, IElectionEventPresentation} from "@sequentech/ui-core"
import webpackConfig from "../../webpack.config.cjs"
import {
    buildBallotTrackerUrl,
    isPublicBallotLookupAvailable,
    parsePublicBallotLocatorPath,
} from "./ballotTrackerUrl"

const BALLOT_ID = "0123456789abcdef".repeat(4)
const ELECTION_URL = "https://voting.example/tenant/t1/event/e1/election/el1"

const presentation = (policy?: string | null) =>
    ({public_ballot_lookup_policy: policy}) as IElectionEventPresentation

const build = (
    overrides: Partial<{
        isKiosk: boolean
        votingPortalUrl: string
        presentation: IElectionEventPresentation | undefined
    }> = {}
) =>
    buildBallotTrackerUrl({
        origin: "https://voting.example",
        tenantId: "t1",
        eventId: "e1",
        electionId: "el1",
        ballotId: BALLOT_ID,
        isKiosk: false,
        presentation: presentation(EPublicBallotLookupPolicy.ENABLED),
        ...overrides,
    })

describe("buildBallotTrackerUrl", () => {
    it("points to the public locator with the Ballot ID in the fragment", () => {
        expect(build()).toBe(`${ELECTION_URL}/public-ballot-locator#${BALLOT_ID}`)
    })

    it("leaves out the kiosk flag on the public locator", () => {
        expect(build({isKiosk: true})).toBe(`${ELECTION_URL}/public-ballot-locator#${BALLOT_ID}`)
    })

    it.each(["https://portal.example", "https://portal.example/"])(
        "points a kiosk's public link to the portal any device can open: %s",
        (votingPortalUrl) => {
            expect(build({isKiosk: true, votingPortalUrl})).toBe(
                "https://portal.example/tenant/t1/event/e1/election/el1" +
                    `/public-ballot-locator#${BALLOT_ID}`
            )
        }
    )

    it("keeps the voter's own portal outside a kiosk and in the logged-in locator", () => {
        const votingPortalUrl = "https://portal.example"
        expect(build({votingPortalUrl})).toBe(`${ELECTION_URL}/public-ballot-locator#${BALLOT_ID}`)
        expect(
            build({
                isKiosk: true,
                votingPortalUrl,
                presentation: presentation(EPublicBallotLookupPolicy.DISABLED),
            })
        ).toBe(`${ELECTION_URL}/ballot-locator/${BALLOT_ID}?kiosk`)
    })

    it.each([
        [
            "the policy is disabled",
            {presentation: presentation(EPublicBallotLookupPolicy.DISABLED)},
        ],
        ["the policy is missing", {presentation: presentation(undefined)}],
        ["the policy is unknown", {presentation: presentation("sometimes")}],
        ["the presentation is unknown", {presentation: undefined}],
    ])("keeps the logged-in locator when %s", (_name, overrides) => {
        expect(build(overrides)).toBe(`${ELECTION_URL}/ballot-locator/${BALLOT_ID}`)
        expect(build({...overrides, isKiosk: true})).toBe(
            `${ELECTION_URL}/ballot-locator/${BALLOT_ID}?kiosk`
        )
    })
})

describe("isPublicBallotLookupAvailable", () => {
    it("follows the event's policy", () => {
        expect(isPublicBallotLookupAvailable(presentation(EPublicBallotLookupPolicy.ENABLED))).toBe(
            true
        )
        expect(
            isPublicBallotLookupAvailable(presentation(EPublicBallotLookupPolicy.DISABLED))
        ).toBe(false)
        expect(isPublicBallotLookupAvailable(presentation(null))).toBe(false)
        expect(isPublicBallotLookupAvailable(undefined)).toBe(false)
    })
})

const LOCATOR_PATHS: Array<[string, boolean]> = [
    ["/tenant/t/event/e/election/el/public-ballot-locator", true],
    ["/tenant/t/event/e/election/el/public-ballot-locator/", true],
    ["/tenant/t/event/e/election/el/ballot-locator", false],
    ["/tenant/t/event/e/election/el/ballot-locator/public-ballot-locator", false],
    ["/tenant/t/event/e/election-chooser", false],
    ["/tenant/t/event/e/election/el/public-ballot-locator/extra", false],
    ["/public-ballot-locator.html", false],
]

describe("parsePublicBallotLocatorPath", () => {
    it.each(LOCATOR_PATHS)("%s -> %p", (path, isLocator) => {
        expect(parsePublicBallotLocatorPath(path)).toEqual(
            isLocator ? {tenantId: "t", eventId: "e", electionId: "el"} : undefined
        )
    })

    it("reads the address that receipts carry", () => {
        expect(parsePublicBallotLocatorPath(new URL(build()).pathname)).toEqual({
            tenantId: "t1",
            eventId: "e1",
            electionId: "el1",
        })
    })
})

describe("the web servers", () => {
    it("send the locator's addresses to its own page", () => {
        const nginx = readFileSync(join(__dirname, "../../../default.conf"), "utf8")
        const [, pattern] =
            /location ~ (\S+) \{\s*try_files \/public-ballot-locator\.html \/index\.html;/.exec(
                nginx
            ) ?? []
        const [{from, to}] = webpackConfig({}, {mode: "development"}).flatMap((config) =>
            "devServer" in config ? config.devServer.historyApiFallback.rewrites : []
        )

        expect(to).toBe("/public-ballot-locator.html")
        LOCATOR_PATHS.forEach(([path, isLocator]) => {
            expect([path, new RegExp(pattern).test(path)]).toEqual([path, isLocator])
            expect([path, from.test(path)]).toEqual([path, isLocator])
        })
    })
})
