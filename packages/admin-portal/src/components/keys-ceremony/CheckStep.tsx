// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {IPermissions} from "@/types/keycloak"
import {AuthContext} from "@/providers/AuthContextProvider"
import {
    EServerCustodyFailure,
    EServerCustodyPhase,
    ETrusteeKeysUploadOrigin,
    isSilentFailure,
    serverCustodyFailureMessage,
    offersStepUp,
    ServerCustodyError,
} from "@/services/serverCustody"
import {sealedTrusteeKeysFilename} from "@/services/trusteeFilename"
import {useServerCustodyProof} from "./useServerCustodyProof"
import {useMutation} from "@apollo/client"
import React, {useCallback, useContext, useEffect, useState} from "react"
import {Alert, AlertTitle, Button, Typography} from "@mui/material"
import ArrowForwardIosIcon from "@mui/icons-material/ArrowForwardIos"
import ArrowBackIosIcon from "@mui/icons-material/ArrowBackIos"
import {Trans, useTranslation} from "react-i18next"

import {
    ConfirmKeyCustodyMutation,
    ConfirmKeyCustodyMutationVariables,
    Sequent_Backend_Election_Event,
    Sequent_Backend_Keys_Ceremony,
} from "@/gql/graphql"
import {WizardStyles} from "@/components/styles/WizardStyles"
import {CONFIRM_KEY_CUSTODY} from "@/queries/ConfirmKeyCustody"
import {DropFile} from "@sequentech/ui-essentials"
import {
    CustodyProofCheck,
    useCustodyProofSigning,
    type ICustodyProofAnswer,
    type ICustodyProofSubmission,
} from "./useCustodyProofSigning"
import {
    canTrusteeReconfirmCustody,
    IKeysCeremonyExecutionStatus,
    isTrusteeKeysSealed,
} from "@/services/KeyCeremony"
import {EElectionEventCeremoniesPolicy} from "@sequentech/ui-core"

export interface DownloadStepProps {
    electionEvent: Sequent_Backend_Election_Event
    currentCeremony: Sequent_Backend_Keys_Ceremony
    goNext: () => void
    goBack: () => void
}

export const CheckStep: React.FC<DownloadStepProps> = ({
    electionEvent,
    currentCeremony,
    goNext,
    goBack,
}) => {
    const {t} = useTranslation()
    const authContext = useContext(AuthContext)
    const isReconfirmation = canTrusteeReconfirmCustody({
        executionStatus: currentCeremony.execution_status as IKeysCeremonyExecutionStatus,
        trusteeStatus: currentCeremony.status.trustees.find(
            (trustee: {name: string}) => trustee.name === authContext.trustee
        )?.status,
        isAutomaticCeremony:
            electionEvent.presentation?.ceremonies_policy ===
                EElectionEventCeremoniesPolicy.AUTOMATED_CEREMONIES &&
            currentCeremony.settings?.policy ===
                EElectionEventCeremoniesPolicy.AUTOMATED_CEREMONIES,
    })
    const serverCustody = useServerCustodyProof({
        election_event_id: electionEvent.id,
        keys_ceremony_id: currentCeremony.id,
    })
    const keysSealed = isTrusteeKeysSealed(currentCeremony.status, authContext.trustee)
    const [verified, setVerified] = useState<boolean>(false)
    const [uploading, setUploading] = useState<boolean>(false)
    const [errors, setErrors] = useState<String | null>(null)
    const [failure, setFailure] = useState<EServerCustodyFailure | null>(null)

    const [confirmKeyCustodyMutation] = useMutation<
        ConfirmKeyCustodyMutation,
        ConfirmKeyCustodyMutationVariables
    >(CONFIRM_KEY_CUSTODY, {context: {headers: {"x-hasura-role": IPermissions.TRUSTEE_CEREMONY}}})
    const submit = useCallback(
        async (submission: ICustodyProofSubmission): Promise<ICustodyProofAnswer> => {
            const {data, errors} = await confirmKeyCustodyMutation({
                variables: {
                    electionEventId: electionEvent.id,
                    keysCeremonyId: currentCeremony.id,
                    ...submission,
                },
            })
            if (errors) throw new Error(errors.toString())
            return data?.confirm_key_custody ?? {is_valid: false}
        },
        [confirmKeyCustodyMutation, electionEvent.id, currentCeremony.id]
    )
    const custodyProofSigning = useCustodyProofSigning({
        submit,
        onRecorded: useCallback(() => setVerified(true), []),
        onFailed: useCallback(
            (error: string) => setErrors(t("signing.custodyProof.failed", {error})),
            [t]
        ),
    })

    const showFailure = (exception: unknown) => {
        setUploading(false)
        setFailure(exception instanceof ServerCustodyError ? exception.reason : null)
        setErrors(
            exception instanceof ServerCustodyError
                ? serverCustodyFailureMessage(
                      exception,
                      t,
                      sealedTrusteeKeysFilename(authContext.trustee ?? "", currentCeremony.id)
                  )
                : t("keysGeneration.checkStep.errorUploading", {error: String(exception)})
        )
    }
    const submitCustodyFile = async (fileContent: string, origin: ETrusteeKeysUploadOrigin) => {
        try {
            setUploading(true)
            const checked = await custodyProofSigning.check(
                await serverCustody.resolve(fileContent, origin)
            )
            setUploading(false)
            if (checked === CustodyProofCheck.Invalid) {
                setErrors(t("keysGeneration.checkStep.errorUploading", {error: "empty"}))
            } else if (checked === CustodyProofCheck.Verified) {
                setVerified(true)
            }
        } catch (exception) {
            if (isSilentFailure(exception)) return
            showFailure(exception)
        }
    }
    const resetUpload = () => {
        setErrors(null)
        setFailure(null)
        setVerified(false)
        setUploading(false)
    }
    // The upload saved before the member signed in again continues on return.
    useEffect(() => {
        if (!serverCustody.savedUpload) return
        resetUpload()
        void submitCustodyFile(serverCustody.savedUpload, ETrusteeKeysUploadOrigin.Resumed)
    }, [serverCustody.savedUpload])
    const signInAgain = async () => {
        resetUpload()
        setUploading(true)
        try {
            await serverCustody.signInAgain()
        } catch (exception) {
            showFailure(exception)
        }
    }

    const uploadCustodyProof = async (files: FileList | null) => {
        resetUpload()
        if (!files || files.length === 0) {
            setErrors(t("keysGeneration.checkStep.noFileSelected"))
            return
        }
        const firstFile = files[0]
        const readFileContent = (file: File) => {
            return new Promise<string>((resolve, reject) => {
                const fileReader = new FileReader()
                fileReader.onload = () => resolve(fileReader.result as string)
                fileReader.onerror = (error) => reject(error)
                fileReader.readAsText(file)
            })
        }
        let fileContent: string
        try {
            fileContent = await readFileContent(firstFile)
        } catch (exception) {
            showFailure(exception)
            return
        }
        if (fileContent == null) {
            setErrors(t("keysGeneration.checkStep.noFileSelected"))
            return
        }
        await submitCustodyFile(fileContent, ETrusteeKeysUploadOrigin.Member)
    }
    return (
        <>
            <WizardStyles.ContentBox>
                <WizardStyles.StepHeader variant="h4">
                    {t(
                        isReconfirmation
                            ? "keysGeneration.checkStep.reconfirmButton"
                            : "keysGeneration.checkStep.title"
                    )}
                </WizardStyles.StepHeader>
                <WizardStyles.MainContent>
                    {!verified && (
                        <Alert severity="info">
                            <AlertTitle>
                                {t(
                                    isReconfirmation
                                        ? "keysGeneration.checkStep.reconfirmButton"
                                        : "keysGeneration.checkStep.required"
                                )}
                            </AlertTitle>
                            {isReconfirmation && (
                                <Typography variant="body2" sx={{mb: 1}}>
                                    {t("keysGeneration.checkStep.reconfirmDescription")}
                                </Typography>
                            )}
                            {t(
                                keysSealed
                                    ? "keysGeneration.serverCustody.sealedUploadInstructions"
                                    : "keysGeneration.serverCustody.uploadInstructions"
                            )}
                        </Alert>
                    )}
                    <Typography variant="body1">
                        <Trans
                            i18nKey={
                                keysSealed
                                    ? "keysGeneration.checkStep.sealedSubtitle"
                                    : "keysGeneration.checkStep.subtitle"
                            }
                            values={{name: authContext.username}}
                        ></Trans>
                    </Typography>

                    <DropFile
                        handleFiles={uploadCustodyProof}
                        formatLabel={t("keysGeneration.serverCustody.fileFormat")}
                    />
                    <WizardStyles.StatusBox>
                        {uploading ? <WizardStyles.DownloadProgress /> : null}
                        {errors ? (
                            <WizardStyles.ErrorMessage variant="body2">
                                {errors}
                            </WizardStyles.ErrorMessage>
                        ) : null}
                        {errors && offersStepUp(failure) ? (
                            <Button variant="outlined" onClick={signInAgain}>
                                {t("keysGeneration.serverCustody.signInAgainButton")}
                            </Button>
                        ) : null}
                        {serverCustody.phase === EServerCustodyPhase.Waiting && !errors ? (
                            <Typography role="status">
                                {t("keysGeneration.serverCustody.waiting")}
                            </Typography>
                        ) : null}
                        {serverCustody.phase === EServerCustodyPhase.SigningIn && !errors ? (
                            <Typography role="status">
                                {t("keysGeneration.serverCustody.stepUpRedirect")}
                            </Typography>
                        ) : null}
                        {custodyProofSigning.waiting && !errors ? (
                            <Typography variant="body1">
                                {t("signing.custodyProof.signing")}
                            </Typography>
                        ) : null}
                        {verified && (
                            <WizardStyles.SucessMessage variant="body1">
                                {t("keysGeneration.checkStep.verified")}
                            </WizardStyles.SucessMessage>
                        )}
                    </WizardStyles.StatusBox>
                </WizardStyles.MainContent>
            </WizardStyles.ContentBox>

            <WizardStyles.Toolbar>
                <WizardStyles.BackButton color="info" onClick={goBack}>
                    <ArrowBackIosIcon />
                    {t("common.label.back")}
                </WizardStyles.BackButton>
                <WizardStyles.NextButton disabled={!verified} color="info" onClick={goNext}>
                    <ArrowForwardIosIcon />
                    {t("common.label.next")}
                </WizardStyles.NextButton>
            </WizardStyles.Toolbar>
        </>
    )
}
