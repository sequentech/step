// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {useTranslation} from "react-i18next"
import {Link as RouterLink} from "react-router-dom"
import {useQuery} from "@tanstack/react-query"
import {Box, Link} from "@mui/material"
import {voterLinkTarget} from "../User/voterLink"
import {voterNameAndUsername} from "./approvalReview"
import {Muted, Overline} from "./approvalStyles"
import {ERegistryLookup, lookupStatus} from "./registryLookup"
import {usePostRegistry} from "./useRegistryLookup"

export interface AdmittedVoterLinkProps {
    electionEventId: string
    voterId: string
    /** The permission label of the enrollment's Post. */
    postLabel?: string | null
}

/** The voter an approved enrollment admitted, linked to the Voters tab filtered to them. */
export const AdmittedVoterLink: React.FC<AdmittedVoterLinkProps> = ({
    electionEventId,
    voterId,
    postLabel,
}) => {
    const {t} = useTranslation()
    const registry = usePostRegistry(electionEventId, postLabel)
    const lookup = useQuery({
        queryKey: ["approval-admitted-voter", electionEventId, voterId, registry.scopes],
        enabled: registry.status === ERegistryLookup.DONE,
        queryFn: () => registry.find([{user_ids: [voterId]}], 1),
    })
    const status = lookupStatus(registry.status, lookup)
    const voter = lookup.data?.find((candidate) => candidate.id === voterId)
    const notFound =
        status === ERegistryLookup.OUT_OF_REACH
            ? t("approvalsScreen.review.registryOutOfReach")
            : status === ERegistryLookup.FAILED
              ? t("approvalsScreen.review.registryError")
              : null
    if (!voter?.username && !notFound) {
        return null
    }
    return (
        <Box sx={{marginTop: "12px"}}>
            <Overline sx={{margin: "0 0 4px"}}>
                {t("approvalsScreen.review.enrolledVoter")}
            </Overline>
            {voter?.username ? (
                <Link
                    component={RouterLink}
                    to={voterLinkTarget(electionEventId, voter.username)}
                    title={String(t("approvalsScreen.review.openVoter"))}
                    color="inherit"
                    sx={{fontWeight: 600}}
                >
                    {voterNameAndUsername(voter)}
                </Link>
            ) : (
                <Muted>{notFound}</Muted>
            )}
        </Box>
    )
}
