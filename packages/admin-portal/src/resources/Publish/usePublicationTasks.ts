// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {useContext, useEffect, useMemo, useRef} from "react"
import {useQuery} from "@apollo/client"
import {ETaskExecutionStatus} from "@sequentech/ui-core"
import {GetPublicationTasksQuery, Sequent_Backend_Ballot_Publication} from "@/gql/graphql"
import {SettingsContext} from "@/providers/SettingsContextProvider"
import {GET_PUBLICATION_TASKS} from "@/queries/GetPublicationTasks"
import {
    EPublicationStatus,
    getGenerationTaskId,
    getPublicationStatus,
} from "@/services/publicationStatus"
import {isTaskRunning} from "@/services/taskProgress"

export type TPublicationTask = GetPublicationTasksQuery["sequent_backend_tasks_execution"][number]

interface IPublicationTasks {
    /** The task that makes the ballots of a publication, if it's known. */
    getTask: (publication: Sequent_Backend_Ballot_Publication) => TPublicationTask | undefined
    /** Undefined until the tasks of the listed publications arrive. */
    getStatus: (publication: Sequent_Backend_Ballot_Publication) => EPublicationStatus | undefined
}

/**
 * The status of the listed publications. While the ballots of any of them are being
 * generated it asks for news, and once a task finishes it calls `onGenerated`.
 */
export const usePublicationTasks = (
    electionEventId: string | number | undefined,
    publications: Array<Sequent_Backend_Ballot_Publication> | undefined,
    onGenerated: () => void
): IPublicationTasks => {
    const {globalSettings} = useContext(SettingsContext)
    const finished = useRef(new Set<string>())

    const taskIds = useMemo(
        () =>
            (publications ?? [])
                .filter(
                    (publication) =>
                        getPublicationStatus(publication, undefined) ===
                        EPublicationStatus.NOT_GENERATED
                )
                .map(getGenerationTaskId)
                .filter((taskId) => taskId !== undefined),
        [publications]
    )

    const {data, previousData, loading, startPolling, stopPolling} =
        useQuery<GetPublicationTasksQuery>(GET_PUBLICATION_TASKS, {
            variables: {election_event_id: electionEventId, task_ids: taskIds},
            skip: !electionEventId || taskIds.length === 0,
            fetchPolicy: "cache-and-network",
        })
    const isAnyRunning = Boolean(
        data?.sequent_backend_tasks_execution.some((task) => isTaskRunning(task.execution_status))
    )
    // The list of tasks changes when one of them finishes: the others keep their progress
    const tasks = (data ?? previousData)?.sequent_backend_tasks_execution

    useEffect(() => {
        if (!isAnyRunning) {
            return
        }
        startPolling(globalSettings.QUERY_FAST_POLL_INTERVAL_MS)

        return () => stopPolling()
    }, [isAnyRunning, startPolling, stopPolling, globalSettings.QUERY_FAST_POLL_INTERVAL_MS])

    useEffect(() => {
        const justFinished = (tasks ?? []).filter(
            (task) =>
                task.execution_status === ETaskExecutionStatus.SUCCESS &&
                !finished.current.has(task.id)
        )
        if (justFinished.length > 0) {
            justFinished.forEach((task) => finished.current.add(task.id))
            onGenerated()
        }
    }, [tasks, onGenerated])

    const getTask: IPublicationTasks["getTask"] = (publication) => {
        const taskId = getGenerationTaskId(publication)

        return taskId ? tasks?.find((task) => task.id === taskId) : undefined
    }

    const getStatus: IPublicationTasks["getStatus"] = (publication) => {
        const task = getTask(publication)
        const status = getPublicationStatus(publication, task?.execution_status)
        const isTaskComing =
            status === EPublicationStatus.NOT_GENERATED &&
            Boolean(getGenerationTaskId(publication)) &&
            loading

        return isTaskComing ? undefined : status
    }

    return {getTask, getStatus}
}
