// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React, {PropsWithChildren, createContext, useContext} from "react"
import {useTranslation} from "react-i18next"
import {Sequent_Backend_Applications} from "@/gql/graphql"
import {
    applicantData,
    applicantName,
    applicantNameWithMiddle,
    foldMiddleName,
    matchedVoterId,
} from "./approvalReview"
import {CellTitle, Muted} from "./approvalStyles"
import {RegistryVoter} from "./registryLookup"
import {useMatchedVoters} from "./useRegistryLookup"

type MatchedApplication = Pick<
    Sequent_Backend_Applications,
    "applicant_id" | "applicant_data" | "permission_label"
>

/** Whether the Voter cell of an application shows its matched voter's middle name. */
export const needsRegistryMiddleName = (application: MatchedApplication): boolean =>
    !!matchedVoterId(application) && !foldMiddleName(applicantData(application).middleName ?? "")

const MatchedVoters = createContext<ReadonlyMap<string, RegistryVoter>>(new Map())

/** Looks the matched voters of a page of applications up together, for their Voter cells. */
export const MatchedVotersProvider: React.FC<
    PropsWithChildren<{electionEventId: string; applications: MatchedApplication[]}>
> = ({electionEventId, applications, children}) => {
    const voters = useMatchedVoters(electionEventId, applications.filter(needsRegistryMiddleName))
    return <MatchedVoters.Provider value={voters}>{children}</MatchedVoters.Provider>
}

/**
 * The applicant's name in the Voter column. Without a middle name of its own, the enrollment
 * shows the matched registry voter's, marked as coming from the voter list.
 */
export const VoterNameCell: React.FC<{record: Sequent_Backend_Applications}> = ({record}) => {
    const {t} = useTranslation()
    const voters = useContext(MatchedVoters)
    const voter = needsRegistryMiddleName(record) ? voters.get(matchedVoterId(record)) : undefined
    const {name, middleFromRegistry} = applicantNameWithMiddle(record, voter)
    return (
        <>
            <CellTitle>
                {name || applicantName(record) || t("approvalsScreen.list.unnamed")}
            </CellTitle>
            {middleFromRegistry && <Muted>{t("approvalsScreen.list.middleFromRegistry")}</Muted>}
        </>
    )
}
