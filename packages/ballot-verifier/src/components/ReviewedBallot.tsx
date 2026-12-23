// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React, {useMemo} from "react"
import {
    BallotEngineProvider,
    BallotSelectionProvider,
    ReviewContests,
    type BallotEngine,
    type BallotSelectionPort,
    type IBallotStyleRow,
} from "@sequentech/ui-essentials"
import {
    checkIsBlank,
    getWriteInAvailableCharacters,
    IBallotStyle,
    IContest,
    IDecodedVoteContest,
    isEligibleAcclaimedCandidate,
    isPreferential,
    sortCandidatesInContest,
} from "@sequentech/ui-core"

// The verifier's build of sequent-core, as the voting portal passes its own.
const ENGINE: BallotEngine = {
    sortCandidatesInContest,
    isPreferential,
    checkIsBlank,
    getWriteInAvailableCharacters,
    isEligibleAcclaimedCandidate,
}

const readOnly = (): void => undefined

export interface ReviewedBallotProps {
    ballotStyle: IBallotStyle
    /** The published contests to draw, in the order the review screen draws them. */
    contests: IContest[]
    /** The decoded ballot: what the voter marked on each contest. */
    decodedContests: IDecodedVoteContest[]
    isDeclineToVote?: boolean
    isBlankBallot?: boolean
    imageBaseUrl: string
}

/**
 * The decoded ballot drawn with the voting portal's review screen (meta#15608): the same
 * ballot face, read-only, with the class names election Custom CSS styles.
 */
export const ReviewedBallot: React.FC<ReviewedBallotProps> = ({
    ballotStyle,
    contests,
    decodedContests,
    isDeclineToVote,
    isBlankBallot,
    imageBaseUrl,
}) => {
    const row = useMemo<IBallotStyleRow>(
        () => ({
            id: ballotStyle.id,
            election_id: ballotStyle.election_id,
            election_event_id: ballotStyle.election_event_id,
            tenant_id: ballotStyle.tenant_id,
            area_id: ballotStyle.area_id,
            ballot_eml: ballotStyle,
            created_at: "",
            last_updated_at: "",
        }),
        [ballotStyle]
    )
    const port = useMemo<BallotSelectionPort>(() => {
        const byContest = new Map(decodedContests.map((contest) => [contest.contest_id, contest]))
        return {
            contest: (_style, contestId) => byContest.get(contestId),
            choice: (_style, contestId, candidateId) =>
                byContest.get(contestId)?.choices.find(({id}) => id === candidateId),
            setChoice: readOnly,
            setBlank: readOnly,
            setInvalid: readOnly,
            reset: readOnly,
            isVoted: () => false,
            imageBaseUrl,
        }
    }, [decodedContests, imageBaseUrl])

    return (
        <BallotEngineProvider engine={ENGINE}>
            <BallotSelectionProvider port={port}>
                <div className="review-screen verifier-reviewed-ballot">
                    <ReviewContests
                        ballotStyle={row}
                        contests={contests}
                        errorSelectionState={decodedContests}
                        isDeclineToVote={isDeclineToVote}
                        isBlankBallot={isBlankBallot}
                    />
                </div>
            </BallotSelectionProvider>
        </BallotEngineProvider>
    )
}
