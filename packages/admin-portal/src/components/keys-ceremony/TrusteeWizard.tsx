// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {BreadCrumbSteps, BreadCrumbStepsVariant} from "@sequentech/ui-essentials"
import {AuthContext, AuthContextValues} from "@/providers/AuthContextProvider"
import {
    canTrusteeReconfirmCustody,
    hasGeneratedCeremonyKeys,
    IKeysCeremonyExecutionStatus as EStatus,
    IKeysCeremonyTrusteeStatus as TStatus,
    IExecutionStatus,
    isKeysCeremonyTerminal,
} from "@/services/KeyCeremony"
import {Sequent_Backend_Election_Event, Sequent_Backend_Keys_Ceremony} from "@/gql/graphql"
import {Alert, CircularProgress} from "@mui/material"
import React, {useContext, useState, useEffect} from "react"
import {StartStep} from "@/components/keys-ceremony/StartStep"
import {CeremonyStep} from "@/components/keys-ceremony/CeremonyStep"
import {useTranslation} from "react-i18next"
import {DownloadStep} from "./DownloadStep"
import {WizardStyles} from "@/components/styles/WizardStyles"
import {CheckStep} from "./CheckStep"
import {EElectionEventCeremoniesPolicy} from "@sequentech/ui-core"
import {canTrusteeProceedToDownload} from "./trusteeWizardState"
import {
    ETrusteeKeysUploadScreen,
    savedTrusteeKeysUploadTarget,
    trusteeKeysUploadStorage,
} from "@/services/trusteeKeysStepUp"

const hasSavedCheckUpload = (ceremony: Sequent_Backend_Keys_Ceremony): boolean =>
    savedTrusteeKeysUploadTarget(
        trusteeKeysUploadStorage(),
        ETrusteeKeysUploadScreen.Check,
        ceremony.election_event_id,
        Date.now()
    ) === ceremony.id

export const isTrusteeParticipating = (
    ceremony: Sequent_Backend_Keys_Ceremony,
    authContext: AuthContextValues
) => {
    const status: IExecutionStatus = ceremony.status
    return (
        (ceremony.execution_status === EStatus.USER_CONFIGURATION ||
            ceremony.execution_status === EStatus.IN_PROGRESS) &&
        !!status.trustees.find((trustee) => trustee.name === authContext.trustee)
    )
}

const hasTrusteeCheckedKeys = (
    ceremony: Sequent_Backend_Keys_Ceremony,
    authContext: AuthContextValues
) => {
    const status: IExecutionStatus = ceremony.status
    return status.trustees.some(
        (trustee) =>
            trustee.name === authContext.trustee && trustee.status === TStatus.CUSTODY_CONFIRMED
    )
}

export const isTrusteeActionable = (
    ceremony: Sequent_Backend_Keys_Ceremony,
    authContext: AuthContextValues
) => isTrusteeParticipating(ceremony, authContext) && !hasTrusteeCheckedKeys(ceremony, authContext)

interface TrusteeWizardProps {
    electionEvent?: Sequent_Backend_Election_Event
    currentCeremony: Sequent_Backend_Keys_Ceremony
    setCurrentCeremony?: (keysCeremony: Sequent_Backend_Keys_Ceremony) => void
    goBack: () => void
}

export enum WizardStep {
    Not_Generated = -1,
    Start = 0,
    Download = 1,
    Check = 2,
    Success = 3,
    Status = 4,
}

export const TrusteeWizard: React.FC<TrusteeWizardProps> = ({
    electionEvent,
    currentCeremony,
    setCurrentCeremony,
    goBack,
}) => {
    const {t} = useTranslation()
    const authContext = useContext(AuthContext)
    const trusteeParticipating =
        currentCeremony && isTrusteeParticipating(currentCeremony, authContext)
    const trusteeCheckedKeys = hasTrusteeCheckedKeys(currentCeremony, authContext)
    const status: IExecutionStatus = currentCeremony.status
    const keysGenerated =
        currentCeremony.execution_status === EStatus.IN_PROGRESS && hasGeneratedCeremonyKeys(status)
    const ceremonyTerminal = isKeysCeremonyTerminal(currentCeremony.execution_status as EStatus)
    const isAutomaticCeremony =
        electionEvent?.presentation?.ceremonies_policy ===
            EElectionEventCeremoniesPolicy.AUTOMATED_CEREMONIES &&
        currentCeremony.settings?.policy === EElectionEventCeremoniesPolicy.AUTOMATED_CEREMONIES
    const trusteeStatus = status.trustees.find(
        (trustee) => trustee.name === authContext.trustee
    )?.status
    const canReconfirmCustody = canTrusteeReconfirmCustody({
        executionStatus: currentCeremony.execution_status as EStatus,
        trusteeStatus,
        isAutomaticCeremony,
    })
    // An upload saved before the member signed in again resumes on the Check
    // step, while the trustee's status stays as it was when they left.
    const [resumeFrom] = useState(() =>
        hasSavedCheckUpload(currentCeremony) ? {trusteeStatus} : null
    )
    const resumesUpload =
        !!resumeFrom &&
        resumeFrom.trusteeStatus === trusteeStatus &&
        !ceremonyTerminal &&
        (canReconfirmCustody || (!!trusteeParticipating && keysGenerated && !trusteeCheckedKeys))
    const [reconfirmingCustody, setReconfirmingCustody] = useState(
        resumesUpload && canReconfirmCustody
    )

    const calculateCurrentStep: () => WizardStep = () => {
        if (resumesUpload) {
            return WizardStep.Check
        }
        if (ceremonyTerminal) {
            return WizardStep.Status
        }
        // If trustee is not participating, show status step
        if (!trusteeParticipating) {
            return WizardStep.Status
        } else if (currentCeremony.execution_status === EStatus.USER_CONFIGURATION) {
            return WizardStep.Status
            // If the trustee has not checked the key, then show the start screen
        } else if (
            currentCeremony.execution_status === EStatus.IN_PROGRESS &&
            !trusteeCheckedKeys
        ) {
            return WizardStep.Start
            // In all other cases, just show the status
        } else {
            return WizardStep.Success
        }
    }
    const [currentStep, setCurrentStep] = useState<WizardStep>(calculateCurrentStep())

    useEffect(() => {
        if (resumesUpload) {
            setReconfirmingCustody(canReconfirmCustody)
            setCurrentStep(WizardStep.Check)
        } else if (ceremonyTerminal || canReconfirmCustody) {
            setCurrentStep(WizardStep.Status)
        } else if (!trusteeCheckedKeys && trusteeParticipating && keysGenerated) {
            setCurrentStep(WizardStep.Start)
        } else if (!keysGenerated) {
            setCurrentStep(WizardStep.Not_Generated)
        } else {
            setCurrentStep(WizardStep.Status)
        }
    }, [
        resumesUpload,
        ceremonyTerminal,
        canReconfirmCustody,
        trusteeCheckedKeys,
        trusteeParticipating,
        keysGenerated,
    ])

    const checkKeysGenerated = () => {
        return !trusteeCheckedKeys && trusteeParticipating && !keysGenerated
    }

    if (!electionEvent) {
        return <CircularProgress />
    }

    const startCustodyReconfirmation = () => {
        setReconfirmingCustody(true)
        setCurrentStep(WizardStep.Check)
    }

    const finishCustodyReconfirmation = () => {
        setReconfirmingCustody(false)
        setCurrentStep(WizardStep.Status)
    }

    const canProceedToDownload = canTrusteeProceedToDownload(trusteeParticipating, keysGenerated)
    return (
        <WizardStyles.WizardWrapper>
            <BreadCrumbSteps
                labels={
                    trusteeParticipating || reconfirmingCustody
                        ? [
                              "electionEventScreen.keys.breadCrumbs.start",
                              "electionEventScreen.keys.breadCrumbs.download",
                              "electionEventScreen.keys.breadCrumbs.check",
                              "electionEventScreen.keys.breadCrumbs.success",
                          ]
                        : ["electionEventScreen.keys.breadCrumbs.status"]
                }
                selected={currentStep}
                variant={BreadCrumbStepsVariant.Circle}
                colorPreviousSteps={true}
            />

            {currentStep === WizardStep.Start && (
                <StartStep
                    currentCeremony={currentCeremony}
                    goNext={() => setCurrentStep(WizardStep.Download)}
                    goBack={goBack}
                />
            )}
            {currentStep === WizardStep.Download && (
                <DownloadStep
                    currentCeremony={currentCeremony}
                    electionEvent={electionEvent}
                    goBack={() => setCurrentStep(WizardStep.Start)}
                    goNext={() => setCurrentStep(WizardStep.Check)}
                />
            )}
            {currentStep === WizardStep.Check && (
                <CheckStep
                    currentCeremony={currentCeremony}
                    electionEvent={electionEvent}
                    goBack={
                        reconfirmingCustody
                            ? finishCustodyReconfirmation
                            : () => setCurrentStep(WizardStep.Download)
                    }
                    goNext={
                        reconfirmingCustody
                            ? finishCustodyReconfirmation
                            : () => setCurrentStep(WizardStep.Success)
                    }
                />
            )}
            {currentStep === WizardStep.Success && (
                <CeremonyStep
                    currentCeremonyId={currentCeremony?.id}
                    setCurrentCeremony={setCurrentCeremony}
                    electionEvent={electionEvent}
                    goBack={goBack}
                    reconfirmCustody={canReconfirmCustody ? startCustodyReconfirmation : undefined}
                />
            )}
            {(currentStep === WizardStep.Status || currentStep === WizardStep.Not_Generated) && (
                <CeremonyStep
                    currentCeremonyId={currentCeremony?.id}
                    setCurrentCeremony={setCurrentCeremony}
                    electionEvent={electionEvent}
                    goBack={goBack}
                    goNext={
                        currentStep === WizardStep.Not_Generated && trusteeParticipating
                            ? () => setCurrentStep(WizardStep.Start)
                            : undefined
                    }
                    isNextDisabled={!canProceedToDownload || isAutomaticCeremony}
                    reconfirmCustody={canReconfirmCustody ? startCustodyReconfirmation : undefined}
                    message={
                        checkKeysGenerated() ? (
                            <>
                                <Alert severity="warning">
                                    {t("electionEventScreen.keys.waitingKeys")}
                                </Alert>
                            </>
                        ) : undefined
                    }
                />
            )}
        </WizardStyles.WizardWrapper>
    )
}
