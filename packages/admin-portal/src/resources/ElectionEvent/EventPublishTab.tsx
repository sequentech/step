// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React, {Suspense, lazy, useMemo} from "react"
import {Box} from "@mui/material"
import {useRecordContext} from "react-admin"
import type {Sequent_Backend_Election_Event} from "@/gql/graphql"
import {FailedSealsBanner} from "@/components/dashboard/FailedSealsBanner"
import {EPublishType} from "../Publish/EPublishType"
import {LockdownNowButton} from "./LockdownNowButton"
import {EEventPublishTab} from "./publishTabAccess"

const Publish = lazy(() =>
    import("@/resources/Publish/Publish").then((m) => ({default: m.Publish}))
)

/** The ordinary Publish tab; mounted only while not locked down (meta#15804). */
export const PublishTab: React.FC<{showList?: string}> = ({showList}) => {
    const record = useRecordContext<Sequent_Backend_Election_Event>()
    const eventActions = useMemo(
        () => (record ? <LockdownNowButton event={record} locked={false} iconOnly /> : null),
        [record]
    )
    return (
        <Suspense fallback={<div>Loading Publish...</div>}>
            <FailedSealsBanner electionEventId={record?.id} presentation={record?.presentation} />
            <Publish
                electionEventId={record?.id}
                type={EPublishType.Event}
                showList={showList}
                eventActions={eventActions}
            />
        </Suspense>
    )
}

/** Lock down now alone: no publication is read or acted on here. */
export const LockdownOnlyPublishTab: React.FC = () => {
    const record = useRecordContext<Sequent_Backend_Election_Event>()
    if (!record) {
        return null
    }
    return (
        <Box
            className="publish-event-actions"
            sx={{display: "flex", justifyContent: "flex-end", gap: 0.5, m: 1}}
        >
            <LockdownNowButton event={record} locked={false} />
        </Box>
    )
}

/** The Publish tab's content for its mode; none without a tab. */
export const eventPublishTabComponent = (
    mode: EEventPublishTab
): React.FC<{showList?: string}> | null => {
    switch (mode) {
        case EEventPublishTab.PUBLISH:
            return PublishTab
        case EEventPublishTab.LOCKDOWN_ONLY:
            return LockdownOnlyPublishTab
        default:
            return null
    }
}
