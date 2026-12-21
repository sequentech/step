// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {
    IAreaPresentation,
    IElectionEventStatus,
    IElectionStatus,
    IVotingChannelsConfig,
} from "@sequentech/ui-core"
import {isElectionOpenForVoting} from "./VotingAvailability"

/**
 * The election annotation that makes an election an ERT test twin. It names
 * the election the twin copies by that election's external id, as the
 * configuration build writes it (or its id). A name never makes a twin.
 */
export const TEST_COPY_OF_ANNOTATION = "test_copy_of"

/** Whether an election's vote waits for the voter's test ballot. */
export enum ETestBallotGate {
    /** No test twin of it is listed and open: nothing to wait for. */
    NONE = "none",
    /** Its test twin is listed and open, and the test ballot isn't cast yet. */
    AWAITING_TEST_BALLOT = "awaiting-test-ballot",
    /** The voter has cast its test ballot. */
    TEST_BALLOT_CAST = "test-ballot-cast",
}

/** A listed election as the publication files carry it. */
export interface ITestBallotElection {
    id: string
    external_id?: string | null
    annotations?: unknown
    status?: Partial<IElectionStatus> | null
    voting_channels?: Partial<IVotingChannelsConfig> | null
}

/** What the twin copies, or nothing for an election that isn't a test twin. */
export const testCopyOf = (
    election: Pick<ITestBallotElection, "annotations">
): string | undefined => {
    const {annotations} = election
    if (!annotations || typeof annotations !== "object") return undefined
    const original: unknown = (annotations as Record<string, unknown>)[TEST_COPY_OF_ANNOTATION]
    return typeof original === "string" && original.trim() ? original : undefined
}

const isTwinOf = (twin: ITestBallotElection, election: ITestBallotElection): boolean => {
    const original = testCopyOf(twin)
    return (
        original !== undefined &&
        twin.id !== election.id &&
        (original === election.external_id || original === election.id)
    )
}

/** Each listed election's gate, by election id. */
export const testBallotGates = ({
    elections,
    eventStatus,
    areaPresentation,
    isKiosk,
    hasCastVote,
}: {
    elections: ITestBallotElection[]
    eventStatus?: Partial<IElectionEventStatus> | null
    areaPresentation: (electionId: string) => IAreaPresentation | null | undefined
    isKiosk: boolean
    hasCastVote: (electionId: string) => boolean
}): Record<string, ETestBallotGate> => {
    const isOpen = (election: ITestBallotElection) =>
        isElectionOpenForVoting({
            electionStatus: election.status,
            eventStatus,
            channels: election.voting_channels,
            areaPresentation: areaPresentation(election.id),
            isKiosk,
        })
    const gates: Record<string, ETestBallotGate> = {}
    for (const election of elections) {
        const twins = elections.filter((twin) => isTwinOf(twin, election))
        gates[election.id] = twins.some((twin) => hasCastVote(twin.id))
            ? ETestBallotGate.TEST_BALLOT_CAST
            : twins.some(isOpen)
              ? ETestBallotGate.AWAITING_TEST_BALLOT
              : ETestBallotGate.NONE
    }
    return gates
}
