// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {ETaskExecutionStatus} from "@sequentech/ui-core"
import type {Sequent_Backend_Ballot_Publication} from "@/gql/graphql"

/** What Publish History says about a ballot publication. */
export enum EPublicationStatus {
    /** Retired by a later publication. */
    REPLACED = "REPLACED",
    PUBLISHED = "PUBLISHED",
    /** Its ballots are ready: it can still be published. */
    NOT_PUBLISHED = "NOT_PUBLISHED",
    GENERATING = "GENERATING",
    FAILED = "FAILED",
    /** It has no ballots, and no task is known to be making them. */
    NOT_GENERATED = "NOT_GENERATED",
}

type TPublication = Partial<
    Pick<
        Sequent_Backend_Ballot_Publication,
        "annotations" | "deleted_at" | "is_generated" | "published_at"
    >
>

/** The task that makes the ballots of this publication. */
export const getGenerationTaskId = (
    publication: Pick<TPublication, "annotations"> | undefined
): string | undefined => {
    const taskId: unknown = publication?.annotations?.task_execution_id

    return typeof taskId === "string" && taskId.length > 0 ? taskId : undefined
}

/** Whether there are ballots to preview. A replaced publication may have none. */
export const hasBallots = (publication: Pick<TPublication, "is_generated">): boolean =>
    publication.is_generated === true

/** `taskStatus` is the status of the generation task, if that task is known. */
export const getPublicationStatus = (
    publication: TPublication,
    taskStatus: string | null | undefined
): EPublicationStatus => {
    if (publication.deleted_at) {
        return EPublicationStatus.REPLACED
    }
    if (publication.published_at) {
        return EPublicationStatus.PUBLISHED
    }
    if (publication.is_generated) {
        return EPublicationStatus.NOT_PUBLISHED
    }

    switch (taskStatus) {
        // With SUCCESS the task just finished, and this publication was read a moment before
        case ETaskExecutionStatus.SUCCESS:
        case ETaskExecutionStatus.STARTED:
        case ETaskExecutionStatus.IN_PROGRESS:
            return EPublicationStatus.GENERATING
        case ETaskExecutionStatus.FAILED:
        case ETaskExecutionStatus.CANCELLED:
            return EPublicationStatus.FAILED
        default:
            return EPublicationStatus.NOT_GENERATED
    }
}
