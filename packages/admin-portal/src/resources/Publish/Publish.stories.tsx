// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import type {Meta, StoryObj} from "@storybook/react"
import {ETaskExecutionStatus} from "@sequentech/ui-core"
import {RecordContextProvider} from "react-admin"
import {AdminStoryProvider, EVENT_ID, TENANT_ID} from "@/__stories__/AdminStoryProvider"
import {task} from "@/__stories__/taskFixtures"
import {EPublishType} from "./EPublishType"
import {Publish} from "./Publish"
import {storePendingReview, takePendingReview} from "./publishReauth"

const GENERATING_ID = "5e0c91b7-2a4d-4f83-a6e9-71d3b85c0f24"
const READY_ID = "a83f6d10-97be-4c52-8d07-e5b2194c7a6f"
const PUBLISHED_ID = "0d72e4c5-61fa-49b8-b3c0-2f98a7d1e653"

const running = task()
const failed = task({
    id: "f4b8d027-6c1e-4a95-83d0-7e92c5a1b36d",
    execution_status: ETaskExecutionStatus.FAILED,
    logs: [
        {
            created_date: "2026-12-20T09:12:00Z",
            log_text: "Contest Mayor has fewer candidates than the votes it allows",
        },
    ],
})

const publication = (id: string, created_at: string, fields: object = {}) => ({
    id,
    tenant_id: TENANT_ID,
    election_event_id: EVENT_ID,
    created_at,
    published_at: null,
    deleted_at: null,
    is_generated: true,
    annotations: null,
    ...fields,
})

const publications = [
    publication(GENERATING_ID, "2026-12-23T10:02:11Z", {
        is_generated: false,
        annotations: {task_execution_id: running.id},
    }),
    publication(READY_ID, "2026-12-22T18:12:52Z"),
    publication(PUBLISHED_ID, "2026-12-21T15:04:37Z", {published_at: "2026-12-21T15:20:15Z"}),
    publication("c96b1a38-f05d-4e27-9a41-83e7d0b5f2c9", "2026-12-21T13:48:09Z", {
        deleted_at: "2026-12-21T15:20:15Z",
    }),
    publication("48e5d7f2-b13c-46a0-85de-0a6c39f7b18d", "2026-12-20T09:26:02Z", {
        published_at: "2026-12-20T09:41:30Z",
        deleted_at: "2026-12-21T15:20:15Z",
    }),
    publication("7c25be94-e08f-4d31-a5c6-1b9f37d8420a", "2026-12-20T09:11:43Z", {
        is_generated: false,
        annotations: {task_execution_id: failed.id},
    }),
    publication("b1d6f3a0-49c7-4e58-9b2e-d5a08c7146ef", "2026-12-19T16:33:20Z", {
        is_generated: false,
    }),
]

const ballot = (publicationId: string, styleId: string, name: string) => ({
    ballot_publication_id: publicationId,
    ballot_styles: [
        {
            id: styleId,
            election_id: "62b0e9d4-18c7-4a35-9f6e-c03d7a5b81e2",
            area_id: "f1974c3a-5e80-4db6-a2c9-6b8e0d17f345",
            ballot_eml: name,
        },
    ],
})

const event = {id: EVENT_ID, tenant_id: TENANT_ID, status: {}, presentation: {}}

/** The Publish tab. With `reviewId` it opens that review, as after signing in again. */
const PublishTab: React.FC<{reviewId?: string}> = ({reviewId}) => {
    const scope = {electionEventId: EVENT_ID}
    if (reviewId) {
        storePendingReview(scope, reviewId)
    } else {
        takePendingReview(scope)
    }

    return (
        <AdminStoryProvider
            dataProvider={{
                getList: async () => ({data: publications as any, total: publications.length}),
                getOne: async (_resource, {id}) => ({
                    data: publications.find((listed) => listed.id === id) as any,
                }),
            }}
            operations={{
                GetTaskById: () => ({sequent_backend_tasks_execution: [running]}),
                GetPublicationTasks: () => ({sequent_backend_tasks_execution: [running, failed]}),
                GetBallotPublicationChange: () => ({
                    get_ballot_publication_changes: {
                        previous: ballot(
                            PUBLISHED_ID,
                            "7bd3f8a1-40e6-4c9d-b725-19ea6c50d8f3",
                            "Council ballot"
                        ),
                        current: ballot(
                            READY_ID,
                            "d4a6209e-c57b-4183-8ef0-52b97ac31d6e",
                            "Revised council ballot"
                        ),
                    },
                }),
            }}
        >
            <RecordContextProvider value={event}>
                <Publish electionEventId={EVENT_ID} type={EPublishType.Event} />
            </RecordContextProvider>
        </AdminStoryProvider>
    )
}

const meta: Meta<typeof PublishTab> = {title: "Publish", component: PublishTab}
export default meta

export const History: StoryObj<typeof PublishTab> = {}

export const Generating: StoryObj<typeof PublishTab> = {args: {reviewId: GENERATING_ID}}

export const ReviewSavedChange: StoryObj<typeof PublishTab> = {args: {reviewId: READY_ID}}
