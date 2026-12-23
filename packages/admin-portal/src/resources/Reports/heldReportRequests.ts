// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// A report's held signing requests, as Reports, Tally and the request lists
// read them: kept light so the lists don't load the report panels.
import {useContext, useMemo} from "react"
import {gql, useQuery} from "@apollo/client"
import {useTranslation} from "react-i18next"
import {AuthContext} from "@/providers/AuthContextProvider"
import {SettingsContext} from "@/providers/SettingsContextProvider"
import {useTenantStore} from "@/providers/TenantContextProvider"
import {IPermissions} from "@/types/keycloak"
import type {IMiruTransmissionPackageData} from "@/types/miru"
import {SigningRequestStatus} from "@/lib/signing/types"
import {useScopeNames} from "@/resources/ElectionEvent/Signatures/useSigningSettings"

export const GET_HELD_REPORT_REQUESTS = gql`
    query GetHeldReportRequests($electionEventId: uuid!) {
        signingHeldReportRequests(election_event_id: $electionEventId) {
            requests
        }
    }
`

export interface IHeldReportRequest {
    request_id: string
    code: string
    report_type: string
    election_id: string | null
    area_id: string | null
    report_id: string | null
    results_event_id: string | null
    tally_session_id: string | null
    results_document_id?: string | null
    transmission_package?: IMiruTransmissionPackageData | null
    status: SigningRequestStatus
    /** Signatures given so far, of `required`. */
    signatures?: number | null
    required?: number | null
    /** The document its release stored: an executed request keeps its download. */
    released_document_id?: string | null
    released_name?: string | null
    released_at?: string | null
}

/**
 * What a held report is: "Election Results (Election Return) – BANGKOK PCG"
 * for a Post's, "Election Results – Area BANGKOK PE" for a country's.
 */
export const heldReportTitle = (
    t: (key: string, options?: Record<string, unknown>) => string,
    reportType: string,
    post?: string | null,
    area?: string | null
): string => {
    const key = `signing.results.reportTitle.${reportType}${area ? "_AREA" : ""}`
    const translated = t(key)
    const report =
        translated && translated !== key
            ? translated
            : area
              ? t(`signing.results.reportTitle.${reportType}`)
              : reportType
    if (area) return t("signing.results.reportTitle.area", {report, area})
    if (post) return t("signing.results.reportTitle.post", {report, post})
    return report
}

/** The title of each held report request by its id, for the request lists. */
export function useHeldReportTitles(electionEventId: string, enabled = true) {
    const {t} = useTranslation()
    const {requests} = useHeldReportRequests(electionEventId, enabled)
    const {postName, countryName} = useScopeNames(electionEventId, enabled && requests.length > 0)
    return useMemo(() => {
        const byId = new Map(requests.map((request) => [request.request_id, request]))
        return (requestId: string): string | null => {
            const request = byId.get(requestId)
            if (!request) return null
            return heldReportTitle(
                t as (key: string, options?: Record<string, unknown>) => string,
                request.report_type,
                request.election_id ? postName(request.election_id) : null,
                request.area_id ? countryName(request.area_id) : null
            )
        }
    }, [requests, postName, countryName, t])
}

/** Reads safe report references with a permission the viewer already holds. */
export function useHeldReportRequests(electionEventId: string, enabled = true) {
    const auth = useContext(AuthContext)
    const [tenantId] = useTenantStore()
    const {globalSettings} = useContext(SettingsContext)
    const role = [
        IPermissions.SIGNING_REQUESTS_READ,
        IPermissions.SIGN_GENERATE_ELECTION_RETURNS,
        IPermissions.SIGN_GENERATE_REPORTS,
        IPermissions.REPORT_READ,
        IPermissions.MIRU_CREATE,
        IPermissions.MIRU_SEND,
    ].find((permission) => auth.isAuthorized(true, tenantId, permission))
    const {data, error} = useQuery<{signingHeldReportRequests: {requests: IHeldReportRequest[]}}>(
        GET_HELD_REPORT_REQUESTS,
        {
            variables: {electionEventId},
            context: role ? {headers: {"x-hasura-role": role}} : undefined,
            skip: !enabled || !role || !electionEventId,
            fetchPolicy: "network-only",
            pollInterval: globalSettings.QUERY_POLL_INTERVAL_MS,
        }
    )
    return {requests: data?.signingHeldReportRequests?.requests ?? [], error}
}
