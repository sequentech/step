// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {EElectionEventDelegatedVotingPolicy} from "@sequentech/ui-core"

import reducer, {IElectionEvent, seedElectionEvent, setElectionEvent} from "./electionEventsSlice"

describe("election event storage", () => {
    it("does not replace a full or preview event with a partial config seed", () => {
        const fullEvent: IElectionEvent = {
            id: "event-a",
            name: "Full event name",
            description: "Full event description",
            presentation: {
                delegated_voting_policy: EElectionEventDelegatedVotingPolicy.DISABLED,
                i18n: {en: {name: "Snapshot event name"}},
            },
        }
        const initialState = reducer(undefined, setElectionEvent(fullEvent))
        const seededState = reducer(
            initialState,
            seedElectionEvent({
                id: "event-a",
                presentation: {
                    delegated_voting_policy: EElectionEventDelegatedVotingPolicy.DISABLED,
                    i18n: {en: {name: "Live config name"}},
                },
            })
        )

        expect(seededState["event-a"]).toEqual(fullEvent)
    })

    it("keeps the stored presentation when a record arrives without one", () => {
        const seeded: IElectionEvent = {
            id: "event-b",
            presentation: {
                delegated_voting_policy: EElectionEventDelegatedVotingPolicy.DISABLED,
                language_conf: {enabled_language_codes: ["en", "tl"], default_language_code: "en"},
            },
        }
        const initialState = reducer(undefined, seedElectionEvent(seeded))
        const nextState = reducer(
            initialState,
            setElectionEvent({id: "event-b", name: "Event B", presentation: null})
        )

        expect(nextState["event-b"]?.name).toBe("Event B")
        expect(nextState["event-b"]?.presentation?.language_conf).toEqual({
            enabled_language_codes: ["en", "tl"],
            default_language_code: "en",
        })
    })

    it("seeds the presentation of a stored record that has none", () => {
        const presentation = {
            delegated_voting_policy: EElectionEventDelegatedVotingPolicy.DISABLED,
            language_conf: {enabled_language_codes: ["en", "tl"], default_language_code: "en"},
        }
        const initialState = reducer(
            undefined,
            setElectionEvent({id: "event-c", name: "Event C", presentation: null})
        )
        const nextState = reducer(initialState, seedElectionEvent({id: "event-c", presentation}))

        expect(nextState["event-c"]).toEqual({id: "event-c", name: "Event C", presentation})
    })
})
