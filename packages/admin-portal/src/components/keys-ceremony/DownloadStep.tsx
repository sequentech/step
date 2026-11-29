// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {IPermissions} from "@/types/keycloak"
import {useMutation} from "@apollo/client"
import {sealedTrusteeKeysFilename, trusteeFilename} from "@/services/trusteeFilename"
import React, {useContext, useEffect, useRef, useState} from "react"
import {Alert, FormControlLabel, FormGroup, Typography, Checkbox} from "@mui/material"
import ArrowForwardIosIcon from "@mui/icons-material/ArrowForwardIos"
import DownloadIcon from "@mui/icons-material/Download"
import ArrowBackIosIcon from "@mui/icons-material/ArrowBackIos"
import {Trans, useTranslation} from "react-i18next"

import {
    GetCustodyRequestMutation,
    Sequent_Backend_Election_Event,
    Sequent_Backend_Keys_Ceremony,
} from "@/gql/graphql"
import {AuthContext} from "@/providers/AuthContextProvider"
import {WizardStyles} from "@/components/styles/WizardStyles"
import {GET_CUSTODY_REQUEST} from "@/queries/GetCustodyRequest"
import {Dialog} from "@sequentech/ui-essentials"
import {useGetOne, useNotify} from "react-admin"
import {SettingsContext} from "@/providers/SettingsContextProvider"
import {
    hasGeneratedCeremonyKeys,
    IKeysCeremonyExecutionStatus as EStatus,
    IKeysCeremonyTrusteeStatus as TStatus,
    isTrusteeKeysSealed,
} from "@/services/KeyCeremony"
import {
    isCustodyRequestDownloadUnavailableError,
    isSealedKeysPendingError,
} from "@/services/custodyRequestDownloadError"
import {parseSealedTrusteeKeys} from "@/services/serverCustody"

/** While the trustee's keys are being sealed, the download is tried again
 * this often, for about two minutes. */
const SEALED_KEYS_RETRY_MS = 3000
const SEALED_KEYS_MAX_ATTEMPTS = 40

enum ESealingStatus {
    None = "NONE",
    /** The keys are being sealed: the download is tried again shortly. */
    Sealing = "SEALING",
    /** The keys were not sealed in time: the member tries again later. */
    TimedOut = "TIMED_OUT",
}

export interface DownloadStepProps {
    electionEvent: Sequent_Backend_Election_Event
    currentCeremony: Sequent_Backend_Keys_Ceremony
    goNext: () => void
    goBack: () => void
}

export const DownloadStep: React.FC<DownloadStepProps> = ({
    electionEvent,
    currentCeremony,
    goNext,
    goBack,
}) => {
    const {t} = useTranslation()
    const authContext = useContext(AuthContext)
    const trustee = authContext.trustee || authContext.username
    const requestFilename = trusteeFilename(trustee, "custody.json")
    const {globalSettings} = useContext(SettingsContext)
    const [downloaded, setDownloaded] = useState<boolean>(false)
    const [downloading, setDownloading] = useState<boolean>(false)
    const [openConfirmationModal, setOpenConfirmationModal] = useState(false)
    const [errors, setErrors] = useState<string | null>(null)
    const [downloadUnavailable, setDownloadUnavailable] = useState(false)
    const [sealingStatus, setSealingStatus] = useState(ESealingStatus.None)
    const [downloadedSealed, setDownloadedSealed] = useState(false)
    const active = useRef(false)
    const retry = useRef<ReturnType<typeof setTimeout> | null>(null)
    const notify = useNotify()
    useEffect(() => {
        active.current = true
        return () => {
            active.current = false
            if (retry.current) clearTimeout(retry.current)
        }
    }, [])

    const [checkboxState, setCheckboxState] = React.useState({
        firstCheckbox: false,
        secondCheckbox: false,
    })
    const handleCheckboxChange = (event: React.ChangeEvent<HTMLInputElement>) => {
        setCheckboxState({
            ...checkboxState,
            [event.target.name]: event.target.checked,
        })
    }
    const {firstCheckbox, secondCheckbox} = checkboxState

    const {data: latestCeremony} = useGetOne<Sequent_Backend_Keys_Ceremony>(
        "sequent_backend_keys_ceremony",
        {id: currentCeremony.id},
        {refetchInterval: globalSettings.QUERY_FAST_POLL_INTERVAL_MS}
    )
    const trusteeStatus = (latestCeremony?.status ?? currentCeremony.status)?.trustees?.find(
        (trustee: {name: string}) => trustee.name === authContext.trustee
    )?.status
    const isDownloadUnavailable =
        downloadUnavailable ||
        trusteeStatus === TStatus.CUSTODY_CONFIRMED ||
        !hasGeneratedCeremonyKeys(latestCeremony?.status ?? currentCeremony.status) ||
        (latestCeremony?.execution_status ?? currentCeremony.execution_status) !==
            EStatus.IN_PROGRESS
    const keysSealed =
        downloadedSealed ||
        isTrusteeKeysSealed(latestCeremony?.status ?? currentCeremony.status, authContext.trustee)
    const downloadUnavailableMessage =
        trusteeStatus === TStatus.CUSTODY_CONFIRMED
            ? "keysGeneration.downloadStep.alreadyVerified"
            : "keysGeneration.downloadStep.unavailable"

    const [getCustodyRequestMutation] = useMutation<GetCustodyRequestMutation>(
        GET_CUSTODY_REQUEST,
        {
            context: {headers: {"x-hasura-role": IPermissions.TRUSTEE_CEREMONY}},
        }
    )
    const downloadFailed = (error: unknown, attempt: number) => {
        if (isCustodyRequestDownloadUnavailableError(error)) {
            setSealingStatus(ESealingStatus.None)
            setDownloadUnavailable(true)
        } else if (isSealedKeysPendingError(error)) {
            if (attempt + 1 >= SEALED_KEYS_MAX_ATTEMPTS) {
                setSealingStatus(ESealingStatus.TimedOut)
            } else if (active.current) {
                setSealingStatus(ESealingStatus.Sealing)
                retry.current = setTimeout(() => void download(attempt + 1), SEALED_KEYS_RETRY_MS)
            }
        } else {
            setSealingStatus(ESealingStatus.None)
            setErrors(t("keysGeneration.downloadStep.unexpectedError"))
        }
    }
    const download = async (attempt = 0) => {
        if (retry.current) clearTimeout(retry.current)
        retry.current = null
        setErrors(null)
        setDownloaded(false)
        if (isDownloadUnavailable) {
            setSealingStatus(ESealingStatus.None)
            return
        }
        setDownloading(true)
        try {
            const {data, errors} = await getCustodyRequestMutation({
                variables: {
                    electionEventId: electionEvent.id,
                    keysCeremonyId: currentCeremony.id,
                },
            })
            setDownloading(false)
            if (errors) {
                downloadFailed({graphQLErrors: errors}, attempt)
                return null
            } else {
                setSealingStatus(ESealingStatus.None)
                const custodyRequest = data?.get_custody_request?.custody_request_json
                if (!custodyRequest) {
                    setErrors(t("keysGeneration.downloadStep.errorEmptyKey"))
                    return
                }
                const sealedKeys = parseSealedTrusteeKeys(custodyRequest)
                const blob = new Blob([custodyRequest], {type: "application/json"})
                const blobUrl = window.URL.createObjectURL(blob)
                const tempLink = document.createElement("a")
                tempLink.href = blobUrl
                tempLink.setAttribute(
                    "download",
                    sealedKeys
                        ? sealedTrusteeKeysFilename(
                              sealedKeys.trustee || trustee,
                              sealedKeys.keys_ceremony_id || currentCeremony.id
                          )
                        : requestFilename
                )
                tempLink.click()
                window.URL.revokeObjectURL(blobUrl)
                setDownloadedSealed(!!sealedKeys)
                setDownloaded(true)
            }
        } catch (exception: unknown) {
            setDownloading(false)
            downloadFailed(exception, attempt)
            return null
        }
    }
    return (
        <>
            <WizardStyles.ContentBox>
                <WizardStyles.StepHeader variant="h4">
                    {t(
                        keysSealed
                            ? "keysGeneration.downloadStep.sealedTitle"
                            : "keysGeneration.downloadStep.title"
                    )}
                </WizardStyles.StepHeader>
                <WizardStyles.MainContent>
                    <Alert severity="info">
                        {t(
                            keysSealed
                                ? "keysGeneration.serverCustody.sealedDownloadInstructions"
                                : "keysGeneration.serverCustody.downloadInstructions"
                        )}
                    </Alert>
                    <Typography variant="body1">
                        <Trans
                            i18nKey={
                                keysSealed
                                    ? "keysGeneration.downloadStep.sealedSubtitle"
                                    : "keysGeneration.downloadStep.subtitle"
                            }
                            values={{name: authContext.username}}
                        ></Trans>
                    </Typography>
                    <WizardStyles.DownloadButton
                        color="primary"
                        onClick={() => download()}
                        disabled={downloading || isDownloadUnavailable}
                        className="keys-download-download-button"
                    >
                        <DownloadIcon />
                        {t(
                            keysSealed
                                ? "keysGeneration.downloadStep.sealedDownloadButton"
                                : "keysGeneration.downloadStep.downloadButton"
                        )}
                    </WizardStyles.DownloadButton>
                    <WizardStyles.StatusBox>
                        {downloading || sealingStatus === ESealingStatus.Sealing ? (
                            <WizardStyles.DownloadProgress />
                        ) : null}
                        {isDownloadUnavailable ? (
                            <Alert severity="info">{t(downloadUnavailableMessage)}</Alert>
                        ) : null}
                        {!isDownloadUnavailable && sealingStatus === ESealingStatus.Sealing ? (
                            <Typography role="status">
                                {t("keysGeneration.downloadStep.sealing")}
                            </Typography>
                        ) : null}
                        {!isDownloadUnavailable && sealingStatus === ESealingStatus.TimedOut ? (
                            <Alert severity="warning">
                                {t("keysGeneration.downloadStep.sealingTimeout")}
                            </Alert>
                        ) : null}
                        {downloaded ? (
                            <WizardStyles.SucessMessage
                                variant="body1"
                                className="keys-download-success"
                            >
                                {t(
                                    keysSealed
                                        ? "keysGeneration.downloadStep.sealedDownloaded"
                                        : "keysGeneration.downloadStep.downloaded"
                                )}
                            </WizardStyles.SucessMessage>
                        ) : null}
                        {errors ? (
                            <WizardStyles.ErrorMessage
                                variant="body2"
                                className="keys-download-error"
                            >
                                {errors}
                            </WizardStyles.ErrorMessage>
                        ) : null}
                    </WizardStyles.StatusBox>
                </WizardStyles.MainContent>
            </WizardStyles.ContentBox>

            <WizardStyles.Toolbar>
                <WizardStyles.BackButton
                    color="info"
                    onClick={goBack}
                    className="keys-download-back-button"
                >
                    <ArrowBackIosIcon />
                    {t("common.label.back")}
                </WizardStyles.BackButton>
                <WizardStyles.NextButton
                    disabled={!downloaded}
                    color="info"
                    onClick={() => setOpenConfirmationModal(true)}
                    className="keys-download-next-button"
                >
                    <ArrowForwardIosIcon />
                    {t("common.label.next")}
                </WizardStyles.NextButton>
            </WizardStyles.Toolbar>
            <Dialog
                variant="info"
                open={openConfirmationModal}
                ok={String(t("keysGeneration.downloadStep.confirmdDialog.ok"))}
                cancel={String(t("keysGeneration.downloadStep.confirmdDialog.cancel"))}
                title={String(
                    t(
                        keysSealed
                            ? "keysGeneration.downloadStep.confirmdDialog.sealedTitle"
                            : "keysGeneration.downloadStep.confirmdDialog.title"
                    )
                )}
                okEnabled={() => firstCheckbox && secondCheckbox}
                handleClose={(result: boolean) => {
                    if (result) {
                        if (firstCheckbox && secondCheckbox) {
                            goNext()
                            setOpenConfirmationModal(false)
                        } else {
                            notify(t("keysGeneration.downloadStep.confirmdDialog.confirmError"), {
                                type: "error",
                            })
                        }
                    } else {
                        setCheckboxState({
                            firstCheckbox: false,
                            secondCheckbox: false,
                        })
                        setOpenConfirmationModal(false)
                    }
                }}
            >
                <Typography variant="body1">
                    {t(
                        keysSealed
                            ? "keysGeneration.downloadStep.confirmdDialog.sealedDescription"
                            : "keysGeneration.downloadStep.confirmdDialog.description"
                    )}
                </Typography>
                <FormGroup>
                    <FormControlLabel
                        control={
                            <Checkbox
                                key="firstCheckbox"
                                checked={firstCheckbox}
                                onChange={handleCheckboxChange}
                                name="firstCheckbox"
                                className="keys-download-first-checkbox"
                            />
                        }
                        label={String(t("keysGeneration.downloadStep.confirmdDialog.firstCopy"))}
                    />
                    <FormControlLabel
                        control={
                            <Checkbox
                                key="secondCheckbox"
                                checked={secondCheckbox}
                                onChange={handleCheckboxChange}
                                name="secondCheckbox"
                                className="keys-download-second-checkbox"
                            />
                        }
                        label={String(t("keysGeneration.downloadStep.confirmdDialog.secondCopy"))}
                    />
                </FormGroup>
            </Dialog>
        </>
    )
}
