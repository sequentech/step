// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useContext} from "react"
import {ListUsers} from "@/resources/User/ListUsers"
import {Sequent_Backend_Election, Sequent_Backend_Election_Event} from "@/gql/graphql"
import {useRecordContext} from "react-admin"
import {AuthContext} from "@/providers/AuthContextProvider"
import {useTenantStore} from "@/providers/TenantContextProvider"
import {IPermissions} from "@/types/keycloak"
import {electionAuthorizationAlias} from "@/services/electionAuthorizationAlias"

export interface EditElectionEventUsersProps {
    /** The username of the voter a link asked to show. */
    linkedVoter?: string | null
    /** Called once the list shows the linked voter. */
    onLinkedVoterHandled?: () => void
}

export const EditElectionEventUsers: React.FC<EditElectionEventUsersProps> = ({
    linkedVoter,
    onLinkedVoterHandled,
}) => {
    const record = useRecordContext<Sequent_Backend_Election>()
    const authContext = useContext(AuthContext)
    const [tenantId] = useTenantStore()
    const showUsers = authContext.isAuthorized(true, tenantId, IPermissions.VOTER_READ)
    const electionEventId = record?.election_event_id ?? record?.id
    const electionId = record?.election_event_id ? record?.id : undefined
    // In a Post's context, list exactly the voters the dashboard counts as
    // eligible: area linked to the Post AND (authorized-election-ids holds
    // the Post's external_id/id OR the voter has no such attribute).
    const authorizedElectionAlias = record?.election_event_id
        ? electionAuthorizationAlias(record)
        : undefined

    // The server lists a Post-limited user's voters per election only (meta#15728):
    // the event-level list has no election alias, so it would be refused.
    const eventLevelForLabelled =
        !authorizedElectionAlias && authContext.permissionLabels.length > 0

    if (!showUsers || eventLevelForLabelled) {
        return null
    }

    return (
        <ListUsers
            electionEventId={electionEventId}
            electionId={electionId}
            authorizedElectionAlias={authorizedElectionAlias}
            linkedVoter={linkedVoter}
            onLinkedVoterHandled={onLinkedVoterHandled}
        />
    )
}
