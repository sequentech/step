// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useContext} from "react"
import {useQuery} from "@apollo/client"
import {Box, CircularProgress} from "@mui/material"
import {ListUsers} from "@/resources/User/ListUsers"
import {Sequent_Backend_Election, Sequent_Backend_Election_Event} from "@/gql/graphql"
import {useRecordContext} from "react-admin"
import {AuthContext} from "@/providers/AuthContextProvider"
import {useTenantStore} from "@/providers/TenantContextProvider"
import {IPermissions} from "@/types/keycloak"
import {electionAuthorizationAlias} from "@/services/electionAuthorizationAlias"
import {GET_ELECTION_EVENT_VOTER_LIST_SCOPE} from "@/queries/GetElectionEventVoterListScope"
import {IVoterListScopeQuery, needsVoterListScope, showVoterList} from "./voterListAccess"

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

    const eventLevel = !authorizedElectionAlias
    const needsScope = showUsers && needsVoterListScope(eventLevel, authContext.permissionLabels)
    const {data, loading} = useQuery<IVoterListScopeQuery>(GET_ELECTION_EVENT_VOTER_LIST_SCOPE, {
        variables: {electionEventId},
        skip: !needsScope || !electionEventId,
        fetchPolicy: "network-only",
    })

    if (!showUsers) {
        return null
    }
    if (loading) {
        return (
            <Box>
                <CircularProgress />
            </Box>
        )
    }
    if (!showVoterList(eventLevel, authContext.permissionLabels, data?.voterListScope?.scope)) {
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
