// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {
    Accordion,
    AccordionSummary,
    Box,
    Button,
    CircularProgress,
    PaletteColor,
    TextField,
    Tooltip,
} from "@mui/material"
import React, {useCallback, useContext, useEffect, useMemo, useRef, useState} from "react"
import {WizardStyles} from "./styles/WizardStyles"
import {TallyStyles} from "./styles/TallyStyles"
import {MiruServers} from "./MiruServers"
import {directHsmApprovalBuild} from "@/lib/signing/operationalApprovalPolicy"
import {MiruSignatures, resolveAreaSbeiRoster} from "./MiruSignatures"
import {theme, DropFile, Dialog} from "@sequentech/ui-essentials"
import {Logs} from "./Logs"
import {MiruPackageDownload} from "./MiruPackageDownload"
import {IExpanded} from "@/resources/Tally/TallyCeremony"
import ExpandMoreIcon from "@mui/icons-material/ExpandMore"
import CellTowerIcon from "@mui/icons-material/CellTower"
import RestartAltIcon from "@mui/icons-material/RestartAlt"
import {
    CreateTransmissionPackageMutation,
    GetUploadUrlMutation,
    SendTransmissionPackageMutation,
    Sequent_Backend_Area,
    Sequent_Backend_Election,
    Sequent_Backend_Election_Event,
    Sequent_Backend_Results_Event,
    Sequent_Backend_Tally_Session,
    Sequent_Backend_Tally_Session_Execution,
    UploadSignatureMutation,
} from "@/gql/graphql"
import {
    IMiruTallySessionData,
    IMiruTransmissionPackageData,
    MIRU_TALLY_SESSION_ANNOTATION_KEY,
} from "@/types/miru"
import {IResultDocuments} from "@/types/results"
import {useTranslation} from "react-i18next"
import {useGetList, useGetOne, useNotify, useRecordContext} from "react-admin"
import {SettingsContext} from "@/providers/SettingsContextProvider"
import {useElectionEventTallyStore} from "@/providers/ElectionEventTallyProvider"
import {useTenantStore} from "@/providers/TenantContextProvider"
import {IPermissions} from "@/types/keycloak"
import {useApolloClient, useMutation} from "@apollo/client"
import {SEND_TRANSMISSION_PACKAGE} from "@/queries/SendTransmissionPackage"
import {UPLOAD_SIGNATURE} from "@/queries/UploadSignature"
import {AuthContext} from "@/providers/AuthContextProvider"
import {ElectionHeaderStyles} from "./styles/ElectionHeaderStyles"
import {useAtomValue} from "jotai"
import {tallyQueryData} from "@/atoms/tally-candidates"
import {CREATE_TRANSMISSION_PACKAGE} from "@/queries/CreateTransmissionPackage"
import {transmissionPackageStart} from "@/services/transmissionPackageStart"
import {GET_UPLOAD_URL} from "@/queries/GetUploadUrl"
import {translateFromPresentation} from "@sequentech/ui-core"
import {ETasksExecution} from "@/types/tasksExecution"
import {useWidgetStore} from "@/providers/WidgetsContextProvider"
import {WidgetProps} from "@/components/Widget"
import {CancelButton} from "@/resources/Tally/styles"
import ArrowBackIosIcon from "@mui/icons-material/ArrowBackIos"
import {useAliasRenderer} from "@/hooks/useAliasRenderer"
import {useSigningRequest} from "@/components/signing/SigningProvider"
import {SigningAction, SigningRequestStatus} from "@/lib/signing/types"
import {useActionNeedsSignatures} from "@/components/signing/useSigningRule"
import {createSigningApi} from "@/lib/signing/api"
import {
    ESignaturesState,
    groupHash,
    latestDocument,
    networkServers,
    onlyManualReceipt,
    signaturesNeeded,
    signaturesState,
} from "@/services/transmissionPackage"

/** A section's title and its status chip; on a phone the chip wraps below the title. */
const sectionSummary = {
    "& .MuiAccordionSummary-content": {
        flexDirection: {xs: "column", sm: "row"},
        flexWrap: "wrap",
        gap: 1,
        alignItems: {xs: "flex-start", sm: "center"},
    },
}
const sectionChip = {
    "marginLeft": {xs: 0, sm: "auto"},
    "height": "auto",
    "minHeight": 32,
    "& .MuiChip-label": {whiteSpace: {xs: "normal", sm: "nowrap"}},
}

interface IMiruExportWizardProps {}

export const MiruExportWizard: React.FC<IMiruExportWizardProps> = () => {
    const elementRef = useRef(null)
    const record = useRecordContext<Sequent_Backend_Election_Event>()
    const {globalSettings} = useContext(SettingsContext)
    const {
        tallyId,
        electionEventId,
        setElectionEventIdFlag,
        setMiruAreaId,
        selectedTallySessionData,
        setSelectedTallySessionData,
    } = useElectionEventTallyStore()
    const [tenantId] = useTenantStore()
    const notify = useNotify()
    const [transmissionLoading, setTransmissionLoading] = useState<boolean>(false)
    const [regenTransmissionLoading, setRegenTransmissionLoading] = useState<boolean>(false)
    const [uploading, setUploading] = useState<boolean>(false)
    const [errors, setErrors] = useState<String | null>(null)
    const [tally, setTally] = useState<Sequent_Backend_Tally_Session>()
    const [passwordState, setPasswordState] = useState<string>("")
    const [signatureId, setSignatureId] = useState<string>("")
    const authContext = useContext(AuthContext)
    const aliasRenderer = useAliasRenderer()
    const [addWidget, setWidgetTaskId, updateWidgetFail] = useWidgetStore()

    const {data: areaData, error: areaError} = useGetOne<Sequent_Backend_Area>(
        "sequent_backend_area",
        {id: selectedTallySessionData?.area_id || electionEventId},
        {enabled: !!selectedTallySessionData?.area_id}
    )

    const isTrustee = useMemo(() => {
        let sbeiUsersStr: string | undefined = record?.annotations?.["miru:sbei-users"]
        if (!sbeiUsersStr) {
            return false
        }

        let areaUsersStr: string | undefined = areaData?.annotations?.["miru:area-trustee-users"]
        if (!areaUsersStr) {
            return false
        }
        try {
            let username = authContext.username
            let sbeiUsers: Array<{username: string; miru_id: string}> = JSON.parse(sbeiUsersStr)

            let validSbeiUsers = sbeiUsers
                .filter((user) => user.username === username)
                .map((user) => user.miru_id)

            if (!validSbeiUsers) {
                return false
            }
            let areaUsers: Array<string> = JSON.parse(areaUsersStr)
            return areaUsers.some((areaUserId) => validSbeiUsers.includes(areaUserId))
        } catch (error) {
            console.log(error)
            return false
        }
    }, [
        record?.annotations?.["miru:sbei-users"],
        areaData?.annotations?.["miru:area-trustee-users"],
    ])

    const [getUploadUrl] = useMutation<GetUploadUrlMutation>(GET_UPLOAD_URL, {
        context: {
            headers: {
                "x-hasura-role": IPermissions.DOCUMENT_UPLOAD,
            },
        },
    })

    const [uploadSignature] = useMutation<UploadSignatureMutation>(UPLOAD_SIGNATURE, {
        context: {
            headers: {
                "x-hasura-role": IPermissions.MIRU_SIGN,
            },
        },
    })

    const handleUploadSignature = async ({
        documentId,
        password,
    }: {
        documentId: string
        password: string
    }) => {
        try {
            const {errors} = await uploadSignature({
                variables: {
                    electionId: selectedTallySessionData?.election_id,
                    tallySessionId: tally?.id,
                    areaId: selectedTallySessionData?.area_id,
                    documentId: documentId,
                    password: password,
                },
            })
            setUploading(false)
            setSignatureId("")
            setPasswordState("")

            if (errors) {
                setErrors(t("tally.errorUploadingSignature", {error: errors.toString()}))
            } else {
                notify(t("Signing Successful"), {type: "success"})
            }
        } catch (errors) {
            setErrors(t("tally.errorUploadingSignature", {error: String(errors)}))
            setPasswordState("")
            setUploading(false)
            setSignatureId("")
        }
    }

    const handleFiles = async (files: FileList | null) => {
        // https://fullstackdojo.medium.com/s3-upload-with-presigned-url-react-and-nodejs-b77f348d54cc

        const theFile = files?.[0]
        console.log({theFile, selectedTallySessionData})

        try {
            if (theFile) {
                let {data, errors} = await getUploadUrl({
                    variables: {
                        name: theFile.name,
                        media_type: theFile.type,
                        size: theFile.size,
                        is_public: false,
                        election_event_id: electionEventId,
                    },
                })
                console.log({data, errors})
                if (data?.get_upload_url?.document_id && data?.get_upload_url?.url) {
                    await fetch(data.get_upload_url.url, {
                        method: "PUT",
                        headers: {
                            "Content-Type": theFile.type,
                        },
                        body: theFile,
                    })

                    setSignatureId(data?.get_upload_url?.document_id)
                    // handleUploadSignature({doc_id: data?.get_upload_url?.document_id, password: '1234'})// for testing
                } else {
                    setUploading(false)
                    setErrors(t("keysGeneration.checkStep.errorUploading"))
                }
            }
        } catch (error) {
            console.log(error)
            setUploading(false)
            setErrors(t("keysGeneration.checkStep.errorUploading"))
        }
    }

    const [expandedExports, setExpandedDataExports] = useState<IExpanded>({
        "tally-miru-upload": true,
        "tally-miru-signatures": false,
        "tally-download-package": false,
        "tally-miru-servers": false,
    })

    const {t, i18n} = useTranslation()

    const {data} = useGetOne<Sequent_Backend_Tally_Session>(
        "sequent_backend_tally_session",
        {
            id: tallyId,
        },
        {
            refetchInterval: globalSettings.QUERY_FAST_POLL_INTERVAL_MS,
            refetchIntervalInBackground: true,
            refetchOnWindowFocus: false,
            refetchOnReconnect: false,
            refetchOnMount: false,
        }
    )

    const tallySessionData = useMemo(() => {
        try {
            let strData = data?.annotations?.[MIRU_TALLY_SESSION_ANNOTATION_KEY]
            if (!strData) {
                return []
            }
            let parsed = JSON.parse(strData) as IMiruTallySessionData
            return parsed
        } catch (e) {
            return []
        }
    }, [data?.annotations?.[MIRU_TALLY_SESSION_ANNOTATION_KEY]])

    useEffect(() => {
        if (data) {
            setTally(data)
        }
    }, [data])

    useEffect(() => {
        if (!selectedTallySessionData || !tallySessionData) {
            return
        }
        let found = tallySessionData.find(
            (el) =>
                el.area_id === selectedTallySessionData.area_id &&
                el.election_id === selectedTallySessionData.election_id
        )
        if (found && JSON.stringify(found) !== JSON.stringify(selectedTallySessionData)) {
            setSelectedTallySessionData(found ?? null)
        }
    }, [tallySessionData, selectedTallySessionData])

    const {data: tallySessionExecutions} = useGetList<Sequent_Backend_Tally_Session_Execution>(
        "sequent_backend_tally_session_execution",
        {
            pagination: {page: 1, perPage: 1},
            sort: {field: "created_at", order: "DESC"},
            filter: {
                tally_session_id: tallyId,
                tenant_id: tenantId,
            },
        },
        {
            refetchInterval: globalSettings.QUERY_FAST_POLL_INTERVAL_MS,
            refetchOnWindowFocus: false,
            refetchOnReconnect: false,
            refetchOnMount: false,
        }
    )

    const [SendTransmissionPackage] = useMutation<SendTransmissionPackageMutation>(
        SEND_TRANSMISSION_PACKAGE,
        {
            context: {
                headers: {
                    "x-hasura-role": IPermissions.MIRU_SEND,
                },
            },
        }
    )

    const handleSendTransmissionPackage = useCallback(async () => {
        try {
            setTransmissionLoading(true)

            const {data: nextStatus, errors} = await SendTransmissionPackage({
                variables: {
                    electionId: selectedTallySessionData?.election_id,
                    tallySessionId: tallyId,
                    areaId: selectedTallySessionData?.area_id,
                },
            })

            if (errors) {
                notify(t("miruExport.send.error"), {type: "error"})
                return
            }

            if (nextStatus) {
                notify(t("miruExport.send.success"), {type: "success"})
                // onSuccess?.()
            }
        } catch (error) {
            console.log(`Caught error: ${error}`)
            notify(t("miruExport.send.error"), {type: "error"})
        } finally {
            setTransmissionLoading(false)
        }
    }, [
        setTransmissionLoading,
        selectedTallySessionData?.election_id,
        tallyId,
        selectedTallySessionData?.area_id,
        t,
        notify,
    ])

    let tallySessionExecution = tallySessionExecutions?.[0] ?? null
    let resultsEventId = tallySessionExecution?.results_event_id ?? null
    const tallySessionDataRef = useRef(tallySessionData)

    const {data: resultsEvent, refetch} = useGetList<Sequent_Backend_Results_Event>(
        "sequent_backend_results_event",
        {
            pagination: {page: 1, perPage: 1},
            filter: {
                tenant_id: tenantId,
                election_event_id: record?.id,
                id: resultsEventId,
            },
        },
        {
            refetchOnWindowFocus: false,
            refetchOnReconnect: false,
            refetchOnMount: false,
        }
    )

    const signaturesStatus = (): ESignaturesState =>
        signaturesState(signedCount(), minimumSignatures())

    const signaturesStatusColor: () => string = () =>
        signaturesStatus() === ESignaturesState.REACHED
            ? theme.palette.brandSuccess
            : theme.palette.warning.main

    const signedCount: () => number = () => {
        let signatures =
            selectedTallySessionData?.documents[selectedTallySessionData?.documents.length - 1]
                .signatures ?? []

        return signatures.filter((signature) => !!signature.signature && !!signature.pub_key).length
    }

    const trusteeCount: () => number = () => {
        if (areaSbeiCount !== null) {
            return areaSbeiCount
        }
        let trustees = tallySessionExecution?.status?.trustees ?? []
        return trustees.length
    }

    const manualReceipt = onlyManualReceipt(selectedTallySessionData?.servers ?? [])

    const serversStatusColor: () => string = () => {
        let sentTo = serverSentToCount()
        let servers = serversTotalCount()

        return manualReceipt || sentTo < servers
            ? theme.palette.info.main
            : theme.palette.brandSuccess
    }

    const serverSentToCount: () => number = () => {
        let sentTo =
            selectedTallySessionData?.documents[selectedTallySessionData?.documents.length - 1]
                .servers_sent_to ?? []

        return sentTo.filter((server) => server.status == "SUCCESS").length
    }

    // Destinations that receive the package by hand are never sent to.
    const serversTotalCount: () => number = () =>
        networkServers(selectedTallySessionData?.servers ?? []).length

    let documents: IResultDocuments | null = useMemo(
        () =>
            (!!resultsEventId &&
                !!resultsEvent &&
                resultsEvent?.[0]?.id === resultsEventId &&
                (resultsEvent[0]?.documents as IResultDocuments | null)) ||
            null,
        [resultsEventId, resultsEvent, resultsEvent?.[0]?.id]
    )

    const [confirmSendMiruModal, setConfirmSendMiruModal] = useState(false)
    const [confirmRegenerateMiruModal, setConfirmRegenerateMiruModal] = useState(false)

    const tallyData = useAtomValue(tallyQueryData)

    const area: Sequent_Backend_Area | null = useMemo(
        () =>
            tallyData?.sequent_backend_area?.find(
                (area) => selectedTallySessionData?.area_id === area.id
            ) ?? null,
        [selectedTallySessionData?.area_id, tallyData?.sequent_backend_area]
    )

    // The SBEIs of the area sign the package: only the live area of the selected
    // package lists them, never the tally's snapshot of it, nor data cached from
    // before the area failed to load.
    const areaSbeiRoster = useMemo(
        () => resolveAreaSbeiRoster(selectedTallySessionData?.area_id, areaError ? null : areaData),
        [selectedTallySessionData?.area_id, areaData, areaError]
    )
    const areaSbeiCount: number | null = areaSbeiRoster?.length ?? null

    // The signatures table and the ER file's SHA-256 read the same, newest document.
    const currentDocument = latestDocument(selectedTallySessionData?.documents)
    const latestSignatures = currentDocument?.signatures ?? []
    const erFileSha256 = currentDocument?.sha256?.eml

    const election = useMemo(
        () =>
            tallyData?.sequent_backend_election?.find(
                (election) => selectedTallySessionData?.election_id === election.id
            ) ?? null,
        [selectedTallySessionData?.election_id, tallyData?.sequent_backend_election]
    )

    const canSendMiru = authContext.hasRole(IPermissions.MIRU_SEND)

    // With the transmit-results rule, the package waits for a signing
    // request: its signatures are the request's, made in the signing panel.
    const packageRequest = selectedTallySessionData?.signing_request ?? null
    const signing = useSigningRequest()
    // A request that ended without running (cancelled, expired, failed)
    // no longer signs the package: the 2025 flow is back while the rule is
    // off (the server refuses uploads otherwise).
    const apolloClient = useApolloClient()
    const [endedRequest, setEndedRequest] = useState<string | null>(null)
    useEffect(() => {
        if (!packageRequest) return
        let current = true
        createSigningApi(apolloClient)
            .getRequest(packageRequest.id)
            .then((panel) => {
                const ended = [
                    SigningRequestStatus.Cancelled,
                    SigningRequestStatus.Expired,
                    SigningRequestStatus.Failed,
                ].includes(panel.request.status)
                if (current) setEndedRequest(ended ? packageRequest.id : null)
            })
            .catch(() => {
                // Unreadable for this viewer: the package keeps its request.
            })
        return () => {
            current = false
        }
    }, [apolloClient, packageRequest?.id])
    const signingRequest =
        packageRequest && endedRequest !== packageRequest.id ? packageRequest : null
    // An ended request while signatures are still needed (or the rule
    // can't be read): the package is created again, no 2025 upload.
    const requestEnded = !!packageRequest && endedRequest === packageRequest.id
    const transmitNeedsSignatures = useActionNeedsSignatures(
        electionEventId,
        SigningAction.TransmitResults
    )
    const recreateToSign =
        !signingRequest &&
        (transmitNeedsSignatures === true || (requestEnded && transmitNeedsSignatures !== false))

    let minimumSignatures = () =>
        signaturesNeeded(signingRequest, selectedTallySessionData?.threshold)

    // The signed package is the document the executed request added.
    const packageSigned = !!signingRequest && signedCount() >= signingRequest.required

    const disableSendButton = useMemo(() => {
        return (
            recreateToSign ||
            serversTotalCount() === serverSentToCount() ||
            (signingRequest ? !packageSigned : signedCount() < minimumSignatures())
        )
    }, [
        serversTotalCount,
        serverSentToCount,
        signedCount,
        trusteeCount,
        minimumSignatures,
        signingRequest,
        packageSigned,
        recreateToSign,
    ])

    // The panel's actions read the wizard as it stands, not as it was when
    // the panel opened.
    const sendable = useRef(false)
    sendable.current = canSendMiru && !manualReceipt && !disableSendButton
    const openSigningRequest = () => {
        if (!signingRequest) return
        signing.open(signingRequest.id, {
            completionActions: (panel) =>
                panel.request.status === SigningRequestStatus.Executed && sendable.current ? (
                    <Button
                        variant="contained"
                        onClick={() => {
                            signing.close()
                            setConfirmSendMiruModal(true)
                        }}
                    >
                        {t("signing.results.sendTo", {count: serversTotalCount()})}
                    </Button>
                ) : null,
        })
    }

    const [CreateTransmissionPackage] = useMutation<CreateTransmissionPackageMutation>(
        CREATE_TRANSMISSION_PACKAGE,
        {
            context: {
                headers: {
                    "x-hasura-role": IPermissions.MIRU_CREATE,
                },
            },
        }
    )

    const handleMiruExportSuccess = (e: {
        election_id?: string
        area_id?: string
        existingPackage?: IMiruTransmissionPackageData
    }) => {
        //check for task completion and fetch data
        //set new page status(navigate to miru wizard)
        if (e.existingPackage) {
            setSelectedTallySessionData(e.existingPackage)
            setMiruAreaId(e.existingPackage.area_id)
        } else {
            let packageData: IMiruTransmissionPackageData | null = null
            let retry = 0

            let intervalId = setInterval(() => {
                if (!!packageData || retry >= 5) {
                    notify(t("miruExport.create.error"), {type: "error"})
                    clearInterval(intervalId)
                    return
                }
                const found =
                    tallySessionDataRef.current?.find(
                        (datum) =>
                            datum.area_id === e.area_id && datum.election_id === e.election_id
                    ) ?? null

                if (found) {
                    packageData = found
                    clearInterval(intervalId)
                    setSelectedTallySessionData(packageData)
                    // setMiruElectionId(packageData.election_id)
                    // setMiruAreaId(packageData.area_id)
                } else {
                    retry = retry + 1
                }
            }, globalSettings.QUERY_FAST_POLL_INTERVAL_MS)
        }
    }

    const handleCreateTransmissionPackage = useCallback(
        async ({
            area_id,
            election_id,
            force,
        }: {
            area_id: string
            election_id: string | null
            force: boolean
        }) => {
            setRegenTransmissionLoading(true)
            const found = tallySessionData.find(
                (datum) => datum.area_id === area_id && datum.election_id === election_id
            )

            if (!election_id) {
                setRegenTransmissionLoading(false)
                notify(t("miruExport.create.error"), {type: "error"})
                console.log("Unable to get election id.")
                return
            }

            if (found && !force) {
                setRegenTransmissionLoading(false)
                handleMiruExportSuccess?.({existingPackage: found})
                return
            }

            let currWidget: WidgetProps | undefined
            try {
                if (!isTrustee) {
                    currWidget = addWidget(ETasksExecution.CREATE_TRANSMISSION_PACKAGE, undefined)
                }
                const {data: nextStatus, errors} = await CreateTransmissionPackage({
                    variables: {
                        electionEventId: record?.id,
                        electionId: election_id,
                        tallySessionId: tallyId,
                        areaId: area_id,
                        force,
                    },
                })

                // No task means nothing to wait for: a refusal, with the
                // server's reason when the caller may see it.
                const start = transmissionPackageStart(nextStatus, errors)
                if (!start.started) {
                    currWidget && updateWidgetFail(currWidget.identifier)
                    notify(start.reason ?? t("miruExport.create.error"), {type: "error"})
                } else {
                    currWidget && setWidgetTaskId(currWidget.identifier, start.taskId)
                    !currWidget && notify(t("miruExport.create.success"), {type: "success"})
                    handleMiruExportSuccess?.({area_id, election_id})
                }
                setRegenTransmissionLoading(false)
            } catch (error) {
                setRegenTransmissionLoading(false)
                currWidget && updateWidgetFail(currWidget.identifier)
                console.log(`Caught error: ${error}`)
                !currWidget && notify(t("miruExport.create.error"), {type: "error"})
            }
        },
        [tallySessionData, tally]
    )

    const eventName = aliasRenderer(election)

    const canDownloadMiru = authContext.hasRole(IPermissions.MIRU_DOWNLOAD)
    const canCreateMiru = authContext.hasRole(IPermissions.MIRU_CREATE)
    const canSignMiru = authContext.hasRole(IPermissions.MIRU_SIGN)

    const goBack = () => {
        setSelectedTallySessionData(null)
    }

    return (
        <>
            <TallyStyles.MiruHeader>
                <ElectionHeaderStyles.ThinWrapper>
                    <ElectionHeaderStyles.Title ref={elementRef}>
                        {t("tally.transmissionPackage.title", {
                            name: area?.name,
                            eventName,
                        })}
                    </ElectionHeaderStyles.Title>
                    <ElectionHeaderStyles.SubTitle>
                        {t("tally.transmissionPackage.description")}
                    </ElectionHeaderStyles.SubTitle>
                    {erFileSha256 ? (
                        <TallyStyles.MiruHash data-testid="er-file-sha256">
                            {t("tally.transmissionPackage.erFileSha256")}{" "}
                            <code>{groupHash(erFileSha256)}</code>
                        </TallyStyles.MiruHash>
                    ) : null}
                </ElectionHeaderStyles.ThinWrapper>

                <TallyStyles.MiruToolbar>
                    {canSendMiru && !manualReceipt ? (
                        <Tooltip
                            title={
                                disableSendButton
                                    ? t("tally.transmissionPackage.actions.send.disabled")
                                    : ""
                            }
                        >
                            <span>
                                <TallyStyles.MiruToolbarButton
                                    aria-label="send transmission package"
                                    aria-haspopup="true"
                                    onClick={() => setConfirmSendMiruModal(true)}
                                    disabled={disableSendButton}
                                >
                                    <>
                                        {transmissionLoading ? (
                                            <CircularProgress size={16} />
                                        ) : (
                                            <CellTowerIcon />
                                        )}
                                        <span
                                            title={String(
                                                t("tally.transmissionPackage.actions.send.title")
                                            )}
                                        >
                                            {t("tally.transmissionPackage.actions.send.title")}
                                        </span>
                                    </>
                                </TallyStyles.MiruToolbarButton>
                            </span>
                        </Tooltip>
                    ) : null}
                    {canDownloadMiru ? (
                        <MiruPackageDownload
                            areaName={area?.name}
                            documents={selectedTallySessionData?.documents ?? []}
                            tenantId={tenantId ?? ""}
                            electionEventId={electionEventId ?? ""}
                            electionId={selectedTallySessionData?.election_id}
                            areaId={selectedTallySessionData?.area_id}
                            tallySessionId={tallyId || undefined}
                            eventName={eventName}
                            ovcsPublicKey={selectedTallySessionData?.ovcs_public_key}
                        />
                    ) : null}
                    {canCreateMiru ? (
                        <TallyStyles.MiruToolbarButton
                            aria-label="regenerate transmission package"
                            aria-haspopup="true"
                            onClick={() => setConfirmRegenerateMiruModal(true)}
                        >
                            <>
                                {regenTransmissionLoading ? (
                                    <CircularProgress size={16} />
                                ) : (
                                    <RestartAltIcon />
                                )}
                                <span
                                    title={String(
                                        t("tally.transmissionPackage.actions.regenerate.title")
                                    )}
                                >
                                    {t("tally.transmissionPackage.actions.regenerate.title")}
                                </span>
                            </>
                        </TallyStyles.MiruToolbarButton>
                    ) : null}
                </TallyStyles.MiruToolbar>
            </TallyStyles.MiruHeader>
            {signingRequest ? (
                <Accordion sx={{width: "100%"}} expanded>
                    <AccordionSummary
                        id="tally-miru-signing-request-header"
                        aria-controls="tally-miru-signing-request-content"
                    >
                        <Box className="flex flex-col items-start">
                            <WizardStyles.AccordionTitle>
                                {t("signing.results.transmission.title")}
                            </WizardStyles.AccordionTitle>
                            <WizardStyles.AccordionSubTitle>
                                {t("signing.results.transmission.description", {
                                    n: signingRequest.required,
                                })}
                            </WizardStyles.AccordionSubTitle>
                        </Box>
                    </AccordionSummary>
                    <WizardStyles.AccordionDetails style={{zIndex: 100}}>
                        <WizardStyles.AccordionSubTitle>
                            {packageSigned
                                ? t("signing.results.transmission.signed")
                                : t("signing.results.transmission.waiting")}
                        </WizardStyles.AccordionSubTitle>
                        <Box sx={{mt: 1}}>
                            <Button variant="outlined" onClick={openSigningRequest}>
                                {t("signing.results.openRequest")}
                            </Button>
                        </Box>
                    </WizardStyles.AccordionDetails>
                </Accordion>
            ) : null}
            {recreateToSign ? (
                <WizardStyles.AccordionSubTitle>
                    {t("signing.results.transmission.ended")}
                </WizardStyles.AccordionSubTitle>
            ) : null}
            {!directHsmApprovalBuild() &&
                !signingRequest &&
                !recreateToSign &&
                isTrustee &&
                canSignMiru && (
                    <Accordion
                        sx={{width: "100%"}}
                        expanded={expandedExports["tally-miru-upload"]}
                        onChange={() =>
                            setExpandedDataExports((prev: IExpanded) => ({
                                ...prev,
                                "tally-miru-upload": !prev["tally-miru-upload"],
                            }))
                        }
                    >
                        <AccordionSummary
                            id="tally-miru-upload-header"
                            aria-controls="tally-miru-upload-content"
                        >
                            <Box className="flex flex-col items-start">
                                <WizardStyles.AccordionTitle>
                                    {t("tally.uploadTransmissionPackage")}
                                </WizardStyles.AccordionTitle>
                                <WizardStyles.AccordionSubTitle>
                                    {t("tally.uploadTransmissionPackageDesc")}
                                </WizardStyles.AccordionSubTitle>
                            </Box>
                        </AccordionSummary>
                        <WizardStyles.AccordionDetails style={{zIndex: 100}}>
                            <DropFile handleFiles={handleFiles} />
                            <WizardStyles.StatusBox>
                                {uploading ? <WizardStyles.DownloadProgress /> : null}
                                {errors ? (
                                    <WizardStyles.ErrorMessage variant="body2">
                                        {errors}
                                    </WizardStyles.ErrorMessage>
                                ) : null}
                            </WizardStyles.StatusBox>
                        </WizardStyles.AccordionDetails>
                    </Accordion>
                )}
            <Accordion
                sx={{width: "100%"}}
                expanded={expandedExports["tally-miru-signatures"]}
                onChange={() =>
                    setExpandedDataExports((prev: IExpanded) => ({
                        ...prev,
                        "tally-miru-signatures": !prev["tally-miru-signatures"],
                    }))
                }
            >
                <AccordionSummary
                    id="tally-miru-signatures-header"
                    aria-controls="tally-miru-signatures-content"
                    expandIcon={<ExpandMoreIcon id="tally-miru-signatures" />}
                    sx={sectionSummary}
                >
                    <WizardStyles.AccordionTitle>
                        {t("tally.transmissionPackage.signatures.title")}
                    </WizardStyles.AccordionTitle>
                    <WizardStyles.CeremonyStatus
                        data-testid="signatures-status"
                        data-state={signaturesStatus()}
                        sx={{
                            ...sectionChip,
                            backgroundColor: signaturesStatusColor(),
                            color: theme.palette.common.black,
                            textTransform: "uppercase",
                        }}
                        label={String(
                            t(
                                minimumSignatures() > 0
                                    ? "tally.transmissionPackage.signatures.status"
                                    : "tally.transmissionPackage.signatures.statusNoMinimum",
                                {
                                    signed: signedCount(),
                                    total: trusteeCount(),
                                    minimum: minimumSignatures(),
                                }
                            )
                        )}
                    />
                </AccordionSummary>
                <WizardStyles.AccordionDetails style={{zIndex: 100}}>
                    <WizardStyles.AccordionSubTitle>
                        {t("tally.transmissionPackage.signatures.description")}
                    </WizardStyles.AccordionSubTitle>
                    <MiruSignatures signatures={latestSignatures} roster={areaSbeiRoster} />
                </WizardStyles.AccordionDetails>
            </Accordion>
            <Accordion
                sx={{width: "100%"}}
                expanded={expandedExports["tally-miru-servers"]}
                onChange={() =>
                    setExpandedDataExports((prev: IExpanded) => ({
                        ...prev,
                        "tally-miru-servers": !prev["tally-miru-servers"],
                    }))
                }
            >
                <AccordionSummary
                    id="tally-miru-servers-header"
                    aria-controls="tally-miru-servers-content"
                    expandIcon={<ExpandMoreIcon id="tally-miru-servers" />}
                    sx={sectionSummary}
                >
                    <WizardStyles.AccordionTitle>
                        {t("tally.transmissionPackage.destinationServers.title")}
                    </WizardStyles.AccordionTitle>
                    <WizardStyles.CeremonyStatus
                        sx={{
                            ...sectionChip,
                            backgroundColor: serversStatusColor(),
                            color: theme.palette.common.black,
                            textTransform: "uppercase",
                        }}
                        label={String(
                            manualReceipt
                                ? t("tally.transmissionPackage.destinationServers.manualReceipt")
                                : t("tally.transmissionPackage.destinationServers.status", {
                                      signed: serverSentToCount(),
                                      total: serversTotalCount(),
                                  })
                        )}
                    />
                </AccordionSummary>
                <WizardStyles.AccordionDetails style={{zIndex: 100}}>
                    <WizardStyles.AccordionSubTitle>
                        {t("tally.transmissionPackage.destinationServers.description")}
                    </WizardStyles.AccordionSubTitle>
                    <MiruServers
                        servers={selectedTallySessionData?.servers ?? []}
                        serversSentTo={
                            selectedTallySessionData?.documents[
                                selectedTallySessionData?.documents.length - 1
                            ].servers_sent_to ?? []
                        }
                    />
                </WizardStyles.AccordionDetails>
            </Accordion>

            <Logs logs={selectedTallySessionData?.logs} event={record} />

            <WizardStyles.FooterContainer>
                <WizardStyles.StyledFooter>
                    <CancelButton onClick={goBack} className="list-actions">
                        <ArrowBackIosIcon />
                        {t("common.label.back")}
                    </CancelButton>
                </WizardStyles.StyledFooter>
            </WizardStyles.FooterContainer>
            <Dialog
                variant="info"
                open={confirmSendMiruModal}
                ok={String(t("tally.transmissionPackage.actions.send.dialog.confirm"))}
                cancel={String(t("tally.transmissionPackage.actions.send.dialog.cancel"))}
                title={String(t("tally.transmissionPackage.actions.send.dialog.title"))}
                handleClose={(result: boolean) => {
                    setConfirmSendMiruModal(false)
                    if (result) {
                        handleSendTransmissionPackage()
                    }
                }}
            >
                {t("tally.transmissionPackage.actions.send.dialog.description", {
                    name: area?.name,
                })}
            </Dialog>
            <Dialog
                variant="info"
                open={confirmRegenerateMiruModal}
                ok={String(t("tally.transmissionPackage.actions.regenerate.dialog.confirm"))}
                cancel={String(t("tally.transmissionPackage.actions.regenerate.dialog.cancel"))}
                title={String(t("tally.transmissionPackage.actions.regenerate.dialog.title"))}
                handleClose={(result: boolean) => {
                    setConfirmRegenerateMiruModal(false)
                    if (
                        result &&
                        selectedTallySessionData?.area_id &&
                        selectedTallySessionData?.election_id
                    ) {
                        handleCreateTransmissionPackage({
                            area_id: selectedTallySessionData?.area_id,
                            election_id: selectedTallySessionData?.election_id,
                            force: true,
                        })
                    }
                }}
            >
                {t("tally.transmissionPackage.actions.regenerate.dialog.description", {
                    name: area?.name,
                })}
            </Dialog>
            <Dialog
                variant="info"
                open={!!signatureId}
                ok={String(t("tally.transmissionPackage.actions.sign.dialog.confirm"))}
                cancel={String(t("tally.transmissionPackage.actions.regenerate.dialog.cancel"))}
                title={String(t("tally.transmissionPackage.actions.sign.dialog.title"))}
                handleClose={(result: boolean) => {
                    if (!result || !signatureId || !passwordState) {
                        setSignatureId("")
                        setPasswordState("")
                        setUploading(false)
                        return
                    }
                    handleUploadSignature({documentId: signatureId, password: passwordState})
                }}
            >
                <Box>
                    <TextField
                        dir={i18n.dir(i18n.language)}
                        label={String(
                            t("tally.transmissionPackage.actions.sign.dialog.input.placeholder")
                        )}
                        size="small"
                        value={passwordState}
                        onChange={(e) => setPasswordState(e.target.value)}
                        type="password"
                    />
                </Box>
            </Dialog>
        </>
    )
}
