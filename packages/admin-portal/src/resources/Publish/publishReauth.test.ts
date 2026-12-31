/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {EPublishActions} from "@/types/publishActions"
import {EPublishType} from "./EPublishType"
import {getPublishTabUrl, storePendingReview, takePendingReview} from "./publishReauth"

beforeEach(() => {
    sessionStorage.clear()
    localStorage.clear()
})

describe("getPublishTabUrl", () => {
    it.each([
        [EPublishType.Event, "electionEventPublishTabIndex", "8"],
        [EPublishType.Election, "electionPublishTabIndex", "4"],
    ])("comes back to the Publish tab of %s", (publishType, storedIndex, defaultIndex) => {
        const tabIndex = () => new URL(getPublishTabUrl(publishType)).searchParams.get("tabIndex")
        expect(tabIndex()).toBe(defaultIndex)
        localStorage.setItem(storedIndex, "6")
        expect(tabIndex()).toBe("6")
    })
})

describe("the pending review", () => {
    const scope = {electionEventId: "event", electionId: "election"}

    it("is reopened once in the same place", () => {
        storePendingReview(scope, "publication")
        expect(takePendingReview(scope)).toBe("publication")
        expect(takePendingReview(scope)).toBeUndefined()
    })

    it("works for the whole election event", () => {
        storePendingReview({electionEventId: "event"}, "publication")
        expect(takePendingReview({electionEventId: "event", electionId: undefined})).toBe(
            "publication"
        )
    })

    it.each([
        {electionEventId: "other", electionId: "election"},
        {electionEventId: "event", electionId: "other"},
        {electionEventId: "event"},
    ])("isn't opened, now or later, from another place: %j", (other) => {
        storePendingReview(scope, "publication")
        expect(takePendingReview(other)).toBeUndefined()
        expect(takePendingReview(scope)).toBeUndefined()
    })

    it.each(["not json", "null", "true"])("ignores the malformed value %s", (stored) => {
        sessionStorage.setItem(EPublishActions.PENDING_PUBLISH_REVIEW, stored)
        expect(takePendingReview(scope)).toBeUndefined()
    })
})
