// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {
    EPublicBallotLookupPolicy,
    EResultsWebsiteContestTypeFilter,
    EResultsWebsiteLayout,
    ESupportMaterialsPolicy,
    EVoteNotificationPolicy,
    EVoteNotificationRevotePolicy,
    IElectionEventPresentation,
    defaultResultsWebsitePolicy,
    getEffectiveSupportMaterialsPolicy,
    getPublicBallotLookupPolicy,
    getVoteNotificationPolicy,
    getVoteNotificationRevotePolicy,
    parseResultsWebsitePolicy,
} from "./ElectionEventPresentation"

describe("getEffectiveSupportMaterialsPolicy", () => {
    it("defaults to Off when materials is undefined", () => {
        expect(getEffectiveSupportMaterialsPolicy(undefined)).toBe(ESupportMaterialsPolicy.OFF)
    })

    it("defaults to Off when policy is not set", () => {
        expect(getEffectiveSupportMaterialsPolicy({})).toBe(ESupportMaterialsPolicy.OFF)
    })

    it("returns the explicit policy when set", () => {
        expect(
            getEffectiveSupportMaterialsPolicy({
                policy: ESupportMaterialsPolicy.MANDATORY_FOR_VOTING,
            })
        ).toBe(ESupportMaterialsPolicy.MANDATORY_FOR_VOTING)
    })
})

describe("getPublicBallotLookupPolicy", () => {
    const presentation = (code?: string | null) =>
        ({public_ballot_lookup_policy: code}) as IElectionEventPresentation

    it("is disabled without a presentation", () => {
        expect(getPublicBallotLookupPolicy(undefined)).toBe(EPublicBallotLookupPolicy.DISABLED)
        expect(getPublicBallotLookupPolicy(null)).toBe(EPublicBallotLookupPolicy.DISABLED)
    })

    it.each([undefined, null, "", "unknown", "ENABLED"])("is disabled for %p", (code) => {
        expect(getPublicBallotLookupPolicy(presentation(code))).toBe(
            EPublicBallotLookupPolicy.DISABLED
        )
    })

    it("is enabled only for the enabled code", () => {
        expect(getPublicBallotLookupPolicy(presentation("enabled"))).toBe(
            EPublicBallotLookupPolicy.ENABLED
        )
    })
})

describe("parseResultsWebsitePolicy", () => {
    const policy = defaultResultsWebsitePolicy()
    const parse = (layout?: unknown) =>
        parseResultsWebsitePolicy(JSON.stringify({...policy, layout}))

    it("keeps the layout by area, so that saving the policy again doesn't lose it", () => {
        expect(parse("by_area")).toEqual({...policy, layout: EResultsWebsiteLayout.BY_AREA})
    })

    it("keeps the annotation with the type of the contests", () => {
        const withTypes = {...policy, contest_type_annotation: "office"}
        expect(parseResultsWebsitePolicy(JSON.stringify(withTypes))).toEqual(withTypes)
    })

    it("keeps whether visitors have to choose a type of contest", () => {
        const required = {
            ...policy,
            contest_type_filter: EResultsWebsiteContestTypeFilter.REQUIRED,
        }
        expect(parseResultsWebsitePolicy(JSON.stringify(required))).toEqual(required)
        expect(
            parseResultsWebsitePolicy(JSON.stringify({...policy, contest_type_filter: "unknown"}))
        ).toEqual(policy)
    })

    it("keeps the last level of areas to publish", () => {
        const withLastLevel = {...policy, last_area_level: 3}
        expect(parseResultsWebsitePolicy(JSON.stringify(withLastLevel))).toEqual(withLastLevel)
    })

    it.each([undefined, null, "by_contest", "unknown"])("has the default layout for %p", (code) => {
        expect(parse(code)).toEqual(policy)
    })
})

describe("getVoteNotificationPolicy", () => {
    const presentation = (code?: string | null) =>
        ({vote_notification_policy: code}) as IElectionEventPresentation

    it("is disabled without a presentation", () => {
        expect(getVoteNotificationPolicy(undefined)).toBe(EVoteNotificationPolicy.DISABLED)
        expect(getVoteNotificationPolicy(null)).toBe(EVoteNotificationPolicy.DISABLED)
    })

    it.each([undefined, null, "", "unknown", "enabled", "ALL-BALLOTS-CAST", "each_election"])(
        "is disabled for %p",
        (code) => {
            expect(getVoteNotificationPolicy(presentation(code))).toBe(
                EVoteNotificationPolicy.DISABLED
            )
        }
    )

    it("is disabled for a code that is not a string", () => {
        const notAString = {vote_notification_policy: true} as unknown as IElectionEventPresentation
        expect(getVoteNotificationPolicy(notAString)).toBe(EVoteNotificationPolicy.DISABLED)
    })

    it.each(Object.values(EVoteNotificationPolicy))("keeps the known code %p", (code) => {
        expect(getVoteNotificationPolicy(presentation(code))).toBe(code)
    })
})

describe("getVoteNotificationRevotePolicy", () => {
    const presentation = (code?: string | null) =>
        ({vote_notification_revote_policy: code}) as IElectionEventPresentation

    it("is first-vote without a presentation", () => {
        expect(getVoteNotificationRevotePolicy(undefined)).toBe(
            EVoteNotificationRevotePolicy.FIRST_VOTE
        )
        expect(getVoteNotificationRevotePolicy(null)).toBe(EVoteNotificationRevotePolicy.FIRST_VOTE)
    })

    it.each([undefined, null, "", "unknown", "EVERY-VOTE", "every_vote"])(
        "is first-vote for %p",
        (code) => {
            expect(getVoteNotificationRevotePolicy(presentation(code))).toBe(
                EVoteNotificationRevotePolicy.FIRST_VOTE
            )
        }
    )

    it("is every-vote only for the every-vote code", () => {
        expect(getVoteNotificationRevotePolicy(presentation("every-vote"))).toBe(
            EVoteNotificationRevotePolicy.EVERY_VOTE
        )
        expect(getVoteNotificationRevotePolicy(presentation("first-vote"))).toBe(
            EVoteNotificationRevotePolicy.FIRST_VOTE
        )
    })
})
