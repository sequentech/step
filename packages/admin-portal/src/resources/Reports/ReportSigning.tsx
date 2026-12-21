// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// Reports whose action needs signatures: the list's Signatures column, the
// generate dialog that says the report waits for them, the report task's
// signing request, and what an executed request offers (download, print,
// transmit). The election returns and the initialization report are held by
// the tally, per Post (and country); the Reports tab holds the participation
// report of a Post.
import React, {useContext, useEffect, useMemo, useState} from "react"
import {useApolloClient, useMutation, useQuery} from "@apollo/client"
import {useTranslation} from "react-i18next"
import {Alert, Box, Button, Chip, IconButton, MenuItem, Tooltip, Typography} from "@mui/material"
import DownloadIcon from "@mui/icons-material/Download"
import ContentCopyIcon from "@mui/icons-material/ContentCopy"
import {Dialog} from "@sequentech/ui-essentials"
import {ETaskExecutionStatus} from "@sequentech/ui-core"
import {AuthContext} from "@/providers/AuthContextProvider"
import {SettingsContext} from "@/providers/SettingsContextProvider"
import {useTenantStore} from "@/providers/TenantContextProvider"
import {IPermissions} from "@/types/keycloak"
import {EReportType} from "@/types/reports"
import {GET_SIGNING_RULES} from "@/queries/SigningSettings"
import {GET_TASK_BY_ID} from "@/queries/GetTaskById"
import {FETCH_DOCUMENT} from "@/queries/FetchDocument"
import type {
    FetchDocumentQuery,
    GetTaskByIdQuery,
    SendTransmissionPackageMutation,
    CreateTransmissionPackageMutation,
} from "@/gql/graphql"
import type {ISigningPanelData} from "@/lib/signing/api"
import {
    SigningAction,
    SigningRequestStatus,
    SigningRequirement,
    type ISigningRuleRow,
} from "@/lib/signing/types"
import {useNotify} from "react-admin"
import {useNavigate} from "react-router-dom"
import {useElectionEventTallyStore} from "@/providers/ElectionEventTallyProvider"
import {useOptionalSigningRequest} from "@/hooks/useSignedAction"
import {useScopeNames} from "@/resources/ElectionEvent/Signatures/useSigningSettings"
import {CREATE_TRANSMISSION_PACKAGE} from "@/queries/CreateTransmissionPackage"
import {transmissionPackageStart} from "@/services/transmissionPackageStart"
import {useWidgetStore} from "@/providers/WidgetsContextProvider"
import {ETasksExecution} from "@/types/tasksExecution"
import type {IMiruTransmissionPackageData} from "@/types/miru"
import {SEND_TRANSMISSION_PACKAGE} from "@/queries/SendTransmissionPackage"
import {onlyManualReceipt} from "@/services/transmissionPackage"
import {signedView} from "@/lib/signing/request"
import {ruleOf} from "@/resources/ElectionEvent/Signatures/signingSettings"
import {DownloadDocument} from "@/resources/User/DownloadDocument"
import {
    GET_HELD_REPORT_REQUESTS,
    heldReportTitle,
    useHeldReportRequests,
    type IHeldReportRequest,
} from "./heldReportRequests"

/** The protected action of a report type, where it is signed: its rule says whether it needs signatures. */
export const reportSigningAction = (reportType: string): SigningAction | null => {
    switch (reportType) {
        case EReportType.ELECTORAL_RESULTS:
            return SigningAction.GenerateElectionReturns
        case EReportType.INITIALIZATION_REPORT:
        case EReportType.PARTICIPATION_REPORT:
            return SigningAction.GenerateReports
        default:
            return null
    }
}

/** Whether the Reports tab generates a report type to be signed (the others are signed by the tally). */
export const heldByReports = (reportType: string): boolean =>
    reportType === EReportType.PARTICIPATION_REPORT

/** How many signatures a report type needs: a number, 0 when off, null when it takes none or the rules can't be read. */
export type ReportSignatures = number | null

/**
 * The signatures each report type needs, read when the viewer may read the
 * signing rules; `known` is false otherwise (the report then generates as
 * before, and its task says whether it waits for signatures).
 */
export function useReportSignatures(electionEventId: string) {
    const auth = useContext(AuthContext)
    const [tenantId] = useTenantStore()
    const canRead = auth.isAuthorized(true, tenantId, IPermissions.SIGNING_RULES_READ)
    const {data} = useQuery<{sequent_backend_signing_rule: ISigningRuleRow[]}>(GET_SIGNING_RULES, {
        variables: {electionEventId},
        context: {headers: {"x-hasura-role": IPermissions.SIGNING_RULES_READ}},
        // The tenant's report list has no event, so no rules to read.
        skip: !canRead || !electionEventId,
    })
    const rules = data?.sequent_backend_signing_rule
    return useMemo(
        () => ({
            known: !!rules,
            needs: (reportType: string): ReportSignatures => {
                const action = reportSigningAction(reportType)
                if (!action || !rules) return null
                const rule = ruleOf(action, rules)
                return rule.requirement === SigningRequirement.Required ? rule.signatures : 0
            },
        }),
        [rules]
    )
}

/** The Signatures column: "Needs n", "Off", or a dash for a report that takes none. */
export const ReportSignaturesCell: React.FC<{needs: ReportSignatures; chip?: boolean}> = ({
    needs,
    chip = false,
}) => {
    const {t} = useTranslation()
    if (needs === null) return <>-</>
    const label = needs > 0 ? t("signing.results.needs", {n: needs}) : t("signing.results.off")
    return chip ? <Chip size="small" label={label} /> : <>{label}</>
}

export interface IGenerateSignedReportDialogProps {
    open: boolean
    title: string
    /** The Post the report is of. */
    post: string
    /** Signatures it needs. */
    needs: number
    onClose: (generate: boolean) => void
}

/** "{Post}: the document is generated now. It can be printed and transmitted once n people have signed it." */
export const GenerateSignedReportDialog: React.FC<IGenerateSignedReportDialogProps> = ({
    open,
    title,
    post,
    needs,
    onClose,
}) => {
    const {t} = useTranslation()
    return (
        <Dialog
            variant="info"
            open={open}
            title={title}
            ok={String(t("reportsScreen.actions.generate"))}
            cancel={String(t("common.label.cancel"))}
            handleClose={(generate: boolean) => onClose(generate)}
        >
            <Typography variant="body2">
                {t("signing.reports.generateNotice", {post, n: needs})}
            </Typography>
        </Dialog>
    )
}

/** The signing request a report task started, once the task says so. */
export function useReportTaskSigningRequest(taskId: string | null): string | null {
    const {globalSettings} = useContext(SettingsContext)
    const {data, startPolling, stopPolling} = useQuery<GetTaskByIdQuery>(GET_TASK_BY_ID, {
        variables: {task_id: taskId},
        skip: !taskId,
    })
    const task = data?.sequent_backend_tasks_execution?.find(({id}) => id === taskId)
    const annotations = task?.annotations as
        | {signing_request?: {id?: string} | null}
        | null
        | undefined
    const requestId = annotations?.signing_request?.id ?? null
    const finished =
        task?.execution_status === ETaskExecutionStatus.SUCCESS ||
        task?.execution_status === ETaskExecutionStatus.FAILED ||
        task?.execution_status === ETaskExecutionStatus.CANCELLED

    useEffect(() => {
        // Unsigned reports and previews finish without a signing annotation.
        if (taskId && !requestId && !finished) {
            startPolling(globalSettings.QUERY_FAST_POLL_INTERVAL_MS)
        } else {
            stopPolling()
        }
        return stopPolling
    }, [
        taskId,
        requestId,
        finished,
        globalSettings.QUERY_FAST_POLL_INTERVAL_MS,
        startPolling,
        stopPolling,
    ])

    return requestId
}

/** The report document an executed request released. */
export const releasedDocumentId = (data: ISigningPanelData): string | null => {
    if (data.request.status !== SigningRequestStatus.Executed) return null
    const id = data.request.execution_result?.document_id
    return typeof id === "string" ? id : null
}

export interface IReportCompletionActionsProps {
    data: ISigningPanelData
}

/**
 * What a released report offers in its panel: PDF download, Print,
 * and for the election returns Transmit results.
 */
export const ReportCompletionActions: React.FC<IReportCompletionActionsProps> = ({data}) => {
    const {t} = useTranslation()
    const client = useApolloClient()
    const [downloading, setDownloading] = useState<string | null>(null)
    const navigate = useNavigate()
    const signing = useOptionalSigningRequest()
    const tally = useElectionEventTallyStore()
    const auth = useContext(AuthContext)
    const [tenantId] = useTenantStore()
    const canTransmit = [IPermissions.MIRU_CREATE, IPermissions.MIRU_SEND].some((permission) =>
        auth.isAuthorized(true, tenantId, permission)
    )
    const {requests} = useHeldReportRequests(
        data.request.election_event_id,
        canTransmit &&
            data.request.action === SigningAction.GenerateElectionReturns &&
            data.request.status === SigningRequestStatus.Executed
    )
    const target = requests.find(
        (request) =>
            request.request_id === data.request.id &&
            request.election_id === data.request.election_id &&
            request.area_id === data.request.area_id
    )
    const notify = useNotify()
    const [openingTransmission, setOpeningTransmission] = useState(false)
    // A refusal's reason from the server (shown only to a caller it allows),
    // "" for the generic error, or false.
    const [transmissionError, setTransmissionError] = useState<string | false>(false)
    const [addWidget, setWidgetTaskId, updateWidgetFail] = useWidgetStore()
    const [createPackage] = useMutation<CreateTransmissionPackageMutation>(
        CREATE_TRANSMISSION_PACKAGE,
        {
            context: {headers: {"x-hasura-role": IPermissions.MIRU_CREATE}},
        }
    )
    const showTransmission = (packageData: IMiruTransmissionPackageData, tallyId: string) => {
        signing?.close()
        if (packageData.signing_request?.id && signing) {
            signing.open(packageData.signing_request.id, {eventId: data.request.election_event_id})
            return
        }
        tally.setCreatingFlag(null)
        tally.setSelectedTallySessionData(packageData)
        tally.setTallyId(tallyId)
        tally.setElectionEventIdFlag(data.request.election_event_id)
        navigate(`/sequent_backend_election_event/${data.request.election_event_id}?tabId=tally`)
    }
    const goToTransmission = async () => {
        if (!target?.tally_session_id || !target.election_id || !target.area_id) return
        const tallyId = target.tally_session_id
        setOpeningTransmission(true)
        setTransmissionError(false)
        try {
            if (target.transmission_package) {
                showTransmission(target.transmission_package, tallyId)
                return
            }
            if (!auth.isAuthorized(true, tenantId, IPermissions.MIRU_CREATE)) {
                setTransmissionError("")
                return
            }
            const widget = addWidget(ETasksExecution.CREATE_TRANSMISSION_PACKAGE, undefined)
            const response = await createPackage({
                variables: {
                    electionEventId: data.request.election_event_id,
                    electionId: target.election_id,
                    tallySessionId: tallyId,
                    areaId: target.area_id,
                    force: false,
                },
            })
            const start = transmissionPackageStart(response.data, response.errors)
            if (!start.started) {
                updateWidgetFail(widget.identifier)
                setTransmissionError(start.reason ?? "")
                return
            }
            setWidgetTaskId(widget.identifier, start.taskId, () => {
                client
                    .query<{signingHeldReportRequests: {requests: IHeldReportRequest[]}}>({
                        query: GET_HELD_REPORT_REQUESTS,
                        variables: {electionEventId: data.request.election_event_id},
                        context: {headers: {"x-hasura-role": IPermissions.MIRU_CREATE}},
                        fetchPolicy: "network-only",
                    })
                    .then(({data: refreshed}) => {
                        const packageData = refreshed.signingHeldReportRequests.requests.find(
                            (request) => request.request_id === target.request_id
                        )?.transmission_package
                        if (packageData) showTransmission(packageData, tallyId)
                        else setTransmissionError("")
                    })
                    .catch(() => setTransmissionError(""))
            })
            notify(t("miruExport.create.success"), {type: "success"})
        } catch {
            setTransmissionError("")
        } finally {
            setOpeningTransmission(false)
        }
    }
    const documentId = releasedDocumentId(data)
    const result = data.request.execution_result
    // Earlier PAdES releases recorded only the signed revision. Historical server-held
    // approvals recorded neither marker and released the PDF without embedded signatures.
    const hasEmbeddedSignatures =
        result?.pdf_signatures_embedded === true ||
        (result?.pdf_signatures_embedded === undefined &&
            typeof result?.revision === "number" &&
            Number.isSafeInteger(result.revision) &&
            result.revision > 0)
    if (!documentId) return null
    const electionEventId = data.request.election_event_id
    const print = async () => {
        const {data: fetched} = await client.query<FetchDocumentQuery>({
            query: FETCH_DOCUMENT,
            variables: {electionEventId, documentId},
            fetchPolicy: "network-only",
        })
        const url = fetched?.fetchDocument?.url
        // The browser's PDF viewer prints it.
        if (url) window.open(url, "_blank", "noopener")
    }
    return (
        <>
            <Button variant="contained" onClick={() => setDownloading(documentId)}>
                {t(
                    hasEmbeddedSignatures
                        ? "signing.results.downloadSigned"
                        : "signing.results.downloadReportPdf"
                )}
            </Button>
            {/* A password-protected report opens through its download's password flow. */}
            {data.request.execution_result?.protected === true ? null : (
                <Button variant="outlined" onClick={() => void print()}>
                    {t("signing.results.print")}
                </Button>
            )}
            {data.request.action === SigningAction.GenerateElectionReturns && canTransmit ? (
                <Button
                    variant="outlined"
                    disabled={!target?.tally_session_id || openingTransmission}
                    onClick={() => void goToTransmission()}
                >
                    {t("signing.results.transmit")}
                </Button>
            ) : null}
            {transmissionError !== false ? (
                <Alert severity="error" sx={{whiteSpace: "pre-line"}}>
                    {transmissionError || t("miruExport.create.error")}
                </Alert>
            ) : null}
            {downloading ? (
                <DownloadDocument
                    documentId={downloading}
                    electionEventId={electionEventId}
                    fileName={null}
                    showReportPasswordDialog
                    onDownload={() => setDownloading(null)}
                />
            ) : null}
        </>
    )
}

/** Completion action available when a transmission request is reopened. */
export const TransmissionCompletionActions: React.FC<IReportCompletionActionsProps> = ({data}) => {
    const {t} = useTranslation()
    const auth = useContext(AuthContext)
    const [tenantId] = useTenantStore()
    const notify = useNotify()
    const [confirm, setConfirm] = useState(false)
    const [sent, setSent] = useState(false)
    const [send, {loading}] = useMutation<SendTransmissionPackageMutation>(
        SEND_TRANSMISSION_PACKAGE,
        {
            context: {headers: {"x-hasura-role": IPermissions.MIRU_SEND}},
        }
    )
    const [sendError, setSendError] = useState<string | null>(null)
    const executedTransmit =
        data.request.action === SigningAction.TransmitResults &&
        data.request.status === SigningRequestStatus.Executed &&
        auth.isAuthorized(true, tenantId, IPermissions.MIRU_SEND)
    // The package this request signed: when every destination receives it
    // by hand there is nothing to send, only a file to download.
    const {requests: held} = useHeldReportRequests(data.request.election_event_id, executedTransmit)
    const signedPackage = held.find(
        (row) => row.transmission_package?.signing_request?.id === data.request.id
    )?.transmission_package
    const manualReceipt = onlyManualReceipt(signedPackage?.servers ?? [])
    useEffect(() => {
        setConfirm(false)
        setSent(false)
        setSendError(null)
    }, [data.request.id])
    const target = useMemo(() => {
        try {
            const {subject} = signedView(data)
            const tally = subject.tally_session_id
            const destinations = subject.destinations
            return typeof tally === "string" &&
                tally &&
                Array.isArray(destinations) &&
                destinations.length > 0 &&
                destinations.every((value) => typeof value === "string")
                ? {tally, count: destinations.length}
                : null
        } catch {
            return null
        }
    }, [data])
    const {request} = data
    if (
        request.action !== SigningAction.TransmitResults ||
        request.status !== SigningRequestStatus.Executed ||
        !auth.isAuthorized(true, tenantId, IPermissions.MIRU_SEND) ||
        !target ||
        !request.election_id ||
        !request.area_id
    )
        return null

    const transmit = async () => {
        try {
            const response = await send({
                variables: {
                    electionId: request.election_id,
                    areaId: request.area_id,
                    tallySessionId: target.tally,
                },
            })
            if (response.errors?.length || !response.data?.send_transmission_package?.id) {
                const message = response.errors?.[0]?.message || t("miruExport.send.error")
                setSendError(message)
                notify(message, {type: "error"})
                return
            }
            setSendError(null)
            setSent(true)
            notify(t("miruExport.send.success"), {type: "success"})
        } catch (error) {
            // The server's reason (e.g. a hand-delivery-only package's 409).
            const message =
                (error as {graphQLErrors?: Array<{message?: string}>})?.graphQLErrors?.[0]
                    ?.message ||
                (error instanceof Error && error.message) ||
                t("miruExport.send.error")
            setSendError(message)
            notify(message, {type: "error"})
        }
    }
    if (manualReceipt) {
        return (
            <Alert severity="info" data-testid="transmission-hand-over">
                {t("tally.transmissionPackage.destinationServers.handOver")}
            </Alert>
        )
    }
    return (
        <>
            {sendError ? (
                <Alert severity="error" data-testid="transmission-send-error">
                    {sendError}
                </Alert>
            ) : null}
            <Button variant="contained" disabled={loading || sent} onClick={() => setConfirm(true)}>
                {t("signing.results.sendTo", {count: target.count})}
            </Button>
            <Dialog
                variant="info"
                open={confirm}
                title={String(t("tally.transmissionPackage.actions.send.dialog.title"))}
                ok={String(t("tally.transmissionPackage.actions.send.dialog.confirm"))}
                cancel={String(t("tally.transmissionPackage.actions.send.dialog.cancel"))}
                handleClose={(confirmed: boolean) => {
                    setConfirm(false)
                    if (confirmed) void transmit()
                }}
            >
                {t("tally.transmissionPackage.actions.send.dialog.description", {
                    name: data.area_name ?? request.area_id,
                })}
            </Dialog>
        </>
    )
}

export {
    GET_HELD_REPORT_REQUESTS,
    heldReportTitle,
    useHeldReportRequests,
    useHeldReportTitles,
    type IHeldReportRequest,
} from "./heldReportRequests"

export const ReportRequestLinks: React.FC<{
    electionEventId: string
    reportType: string
    electionId?: string | null
    reportId?: string | null
    resultsEventId?: string | null
    resultsDocumentId?: string | null
    areaId?: string | null
    /** "compact": the Reports list's one-line Signatures cell (status chip + small actions). */
    variant?: "button" | "menu" | "compact"
    /** compact: the report's required signatures, shown when no request is open. */
    needs?: ReportSignatures
    onOpen?: () => void
    /** Shown when no request of the report can be read. */
    fallback?: React.ReactNode
}> = ({
    electionEventId,
    reportType,
    electionId,
    reportId,
    resultsEventId,
    resultsDocumentId,
    areaId,
    variant = "button",
    needs = null,
    onOpen,
    fallback = null,
}) => {
    const {t} = useTranslation()
    const signing = useOptionalSigningRequest()
    const [downloading, setDownloading] = useState<string | null>(null)
    const {requests, error} = useHeldReportRequests(
        electionEventId,
        !!signing && reportSigningAction(reportType) !== null
    )
    const {postName, countryName} = useScopeNames(electionEventId, !!signing && requests.length > 0)
    const compactFallback =
        variant === "compact" ? <ReportSignaturesCell needs={needs} chip /> : fallback
    if (!signing) return <>{compactFallback}</>
    if (error) return <Alert severity="error">{t("signing.waiting.loadError")}</Alert>
    const ofThisReport = requests.filter(
        (request) =>
            request.report_type === reportType &&
            (!electionId || request.election_id === electionId) &&
            (!reportId || !request.report_id || request.report_id === reportId) &&
            (!resultsEventId || request.results_event_id === resultsEventId) &&
            (!resultsDocumentId || request.results_document_id === resultsDocumentId) &&
            (areaId === undefined || request.area_id === areaId)
    )
    const live = ofThisReport.filter(
        (request) =>
            [
                SigningRequestStatus.Waiting,
                SigningRequestStatus.Completed,
                SigningRequestStatus.Executed,
            ].includes(request.status) &&
            (request.status !== SigningRequestStatus.Executed || !!request.released_document_id)
    )
    // A report whose request failed after its signatures shows that request,
    // which opens with its error, instead of "awaiting signatures".
    const held =
        live.length > 0 || variant === "compact"
            ? live
            : ofThisReport.filter((request) => request.status === SigningRequestStatus.Failed)
    if (held.length === 0) return <>{compactFallback}</>
    if (variant === "compact")
        return (
            <CompactRequestActions
                held={held}
                needs={needs}
                electionEventId={electionEventId}
                postName={postName}
                countryName={countryName}
                onOpenRequest={(requestId) => {
                    signing.open(requestId, {eventId: electionEventId})
                    onOpen?.()
                }}
                onDownload={setDownloading}
                downloading={downloading}
                onDownloaded={() => {
                    setDownloading(null)
                    onOpen?.()
                }}
            />
        )
    return (
        <>
            {held.map((request) => {
                const open = () => {
                    signing.open(request.request_id, {eventId: electionEventId})
                    onOpen?.()
                }
                const title = heldReportTitle(
                    t as (key: string, options?: Record<string, unknown>) => string,
                    request.report_type,
                    request.election_id ? postName(request.election_id) : null,
                    request.area_id ? countryName(request.area_id) : null
                )
                const released =
                    request.status === SigningRequestStatus.Executed
                        ? (request.released_document_id ?? null)
                        : null
                const download = () => {
                    if (released) setDownloading(released)
                }
                const progress = t("signing.results.awaitingProgress", {
                    item: title,
                    signatures: request.signatures ?? 0,
                    required: request.required ?? "?",
                })
                const failed = request.status === SigningRequestStatus.Failed
                const label = released
                    ? t("signing.results.downloadSignedItem", {item: title})
                    : failed
                      ? t("signing.results.failedItem", {item: title})
                      : progress
                return variant === "menu" ? (
                    <MenuItem
                        key={request.request_id}
                        className={`tally-document-item ${released ? "signed-pdf" : failed ? "failed" : "awaiting"}`}
                        onClick={released ? download : open}
                    >
                        {label} · {request.code}
                    </MenuItem>
                ) : (
                    <Box
                        key={request.request_id}
                        sx={{display: "flex", flexWrap: "wrap", alignItems: "center", gap: 1}}
                    >
                        <Button size="small" onClick={released ? download : open}>
                            {released
                                ? t("signing.results.downloadSigned")
                                : t("signing.results.openRequest")}
                        </Button>
                        <Typography variant="caption">
                            <span>{request.code}</span> · {label}
                        </Typography>
                    </Box>
                )
            })}
            {downloading ? (
                <DownloadDocument
                    documentId={downloading}
                    electionEventId={electionEventId}
                    fileName={null}
                    showReportPasswordDialog
                    onDownload={() => {
                        setDownloading(null)
                        onOpen?.()
                    }}
                />
            ) : null}
        </>
    )
}

/** A request's code and what it is, with a copy button: auditors look requests up by code. */
const RequestCodeTip: React.FC<{code: string; label: string}> = ({code, label}) => {
    const {t} = useTranslation()
    return (
        <Box sx={{display: "flex", alignItems: "center", gap: 0.5}}>
            <span>
                <strong>{code}</strong> · {label}
            </span>
            <IconButton
                size="small"
                color="inherit"
                aria-label={String(t("signing.results.copyCode"))}
                onClick={(event) => {
                    event.stopPropagation()
                    void navigator.clipboard?.writeText(code)
                }}
            >
                <ContentCopyIcon fontSize="inherit" />
            </IconButton>
        </Box>
    )
}

/**
 * One line: a status chip, "Sign" for the latest pending request and a download
 * icon for the latest signed PDF. Codes and descriptions live in the tooltips.
 */
const CompactRequestActions: React.FC<{
    held: IHeldReportRequest[]
    needs: ReportSignatures
    electionEventId: string
    postName: (id: string) => string | null | undefined
    countryName: (id: string) => string | null | undefined
    onOpenRequest: (requestId: string) => void
    onDownload: (documentId: string) => void
    downloading: string | null
    onDownloaded: () => void
}> = ({
    held,
    needs,
    electionEventId,
    postName,
    countryName,
    onOpenRequest,
    onDownload,
    downloading,
    onDownloaded,
}) => {
    const {t} = useTranslation()
    const titleOf = (request: IHeldReportRequest) =>
        heldReportTitle(
            t as (key: string, options?: Record<string, unknown>) => string,
            request.report_type,
            request.election_id ? (postName(request.election_id) ?? null) : null,
            request.area_id ? (countryName(request.area_id) ?? null) : null
        )
    const isReleased = (request: IHeldReportRequest) =>
        request.status === SigningRequestStatus.Executed && !!request.released_document_id
    const pending = [...held].reverse().find((request) => !isReleased(request)) ?? null
    const signed =
        held
            .filter(isReleased)
            .sort((a, b) => (a.released_at ?? "").localeCompare(b.released_at ?? ""))
            .pop() ?? null
    const chip = pending ? (
        <Tooltip
            title={
                <RequestCodeTip
                    code={pending.code}
                    label={t("signing.results.awaitingProgress", {
                        item: titleOf(pending),
                        signatures: pending.signatures ?? 0,
                        required: pending.required ?? "?",
                    })}
                />
            }
        >
            <Chip
                size="small"
                color="warning"
                variant="outlined"
                // White on the warning fill fails contrast; the border carries it,
                // as the request panel's waiting status does.
                sx={{color: "text.primary"}}
                label={t("signing.results.awaitingChip", {
                    signatures: pending.signatures ?? 0,
                    required: pending.required ?? needs ?? "?",
                })}
            />
        </Tooltip>
    ) : signed ? (
        <Chip size="small" color="success" label={t("signing.results.signed")} />
    ) : (
        <ReportSignaturesCell needs={needs} chip />
    )
    return (
        <Box
            className="report-signatures-cell"
            sx={{display: "inline-flex", flexWrap: "nowrap", alignItems: "center", gap: 0.5}}
        >
            {chip}
            {pending ? (
                <Button
                    size="small"
                    variant="outlined"
                    // One line, as tall as the other rows: not the theme's 44px minimum.
                    sx={{minWidth: 0, minHeight: 0, py: 0, whiteSpace: "nowrap"}}
                    onClick={() => onOpenRequest(pending.request_id)}
                >
                    {t("signing.results.sign")}
                </Button>
            ) : null}
            {signed ? (
                <Tooltip
                    title={
                        <Box>
                            <div>{t("signing.results.downloadSigned")}</div>
                            <RequestCodeTip
                                code={signed.code}
                                label={t("signing.results.downloadSignedItem", {
                                    item: titleOf(signed),
                                })}
                            />
                        </Box>
                    }
                >
                    <IconButton
                        size="small"
                        aria-label={String(t("signing.results.downloadSigned"))}
                        onClick={() => onDownload(signed.released_document_id as string)}
                    >
                        <DownloadIcon fontSize="small" />
                    </IconButton>
                </Tooltip>
            ) : null}
            {downloading ? (
                <DownloadDocument
                    documentId={downloading}
                    electionEventId={electionEventId}
                    fileName={null}
                    showReportPasswordDialog
                    onDownload={onDownloaded}
                />
            ) : null}
        </Box>
    )
}
