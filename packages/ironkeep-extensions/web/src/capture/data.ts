// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import type {CaptureEvent} from "../../../../keycloak-ui/src/login/scanovate/capture"
import type {Texts} from "../element"

/**
 * `sequent-document-capture`: an ID document, a face, and a photo of the person with the document.
 */
export interface DocumentCaptureData {
    /**
     * As the module names it, such as `philSysID`: it decides about the outline to hold the
     * document in.
     */
    documentType: string
    /** What it is called inside of a sentence, in the language of the page. */
    documentName: string
    attemptsLeft: number
    maxAttempts: number
    /** The pages of the service that reads documents and checks faces, with their tokens. */
    ocr: {url: string}
    liveness: {url: string}
    /**
     * The camera that a phone or tablet reads documents with first. It is the rear one if nothing
     * is said.
     */
    documentCamera?: "rear" | "front"
    /** If the module asks for a photo of the person with the document. */
    holding?: Holding
    /** Something to say above the camera, such as why the last attempt failed. */
    message?: {level: "error" | "warning" | "success" | "info"; text: string}
    /** Whose page this is, because the camera covers everything. */
    brand?: {name: string; logo?: string}
    /**
     * The address of the client: people who cannot check their face on an iPad start again on a
     * phone from there.
     */
    clientBaseUrl?: string
    /**
     * A picture, as a `data:` address, of a QR code with the address where the enrollment starts.
     */
    enrollmentCode?: string
    /** By the keys in `TEXT_KEYS`. Those that have places keep them: `{0}`. */
    texts: Texts
}

export interface Holding extends Upload {
    /** How long to hold still before the photo is taken. */
    seconds: number
    /** Where to ask whether the face was confirmed, before the photo is taken. */
    livenessResult?: Upload
    /**
     * Lets people without a camera that a browser can use choose a photo. The server has to want
     * that.
     */
    file?: boolean
}

/** Where to send something or to ask, and the token for it, which works once. */
export interface Upload {
    url: string
    token: string
}

export type Say = ReturnType<typeof import("../element").textsOf>
export type Dispatch = (event: CaptureEvent) => void

/** The header with the token of an `Upload`. */
export const TOKEN_HEADER = "X-Capture-Token"

/** All texts that the element may show. */
export const TEXT_KEYS = [
    "scanovateDocumentStepTitle",
    "scanovateDocumentStepLead",
    "scanovateDocumentFrameTitle",
    "scanovateUseFrontCamera",
    "scanovateUseRearCamera",
    "scanovateFaceStepTitle",
    "scanovateFaceStepLead",
    "scanovateFaceFrameTitle",
    "scanovateIPadTip",
    "scanovateIPadTipClose",
    "scanovateIPadChromeTip",
    "scanovateIPadOtherDevice",
    "scanovateIPadLead",
    "scanovateIPadQrLabel",
    "scanovateAttemptsLeft",
    "scanovateAttemptsLeftOne",
    "scanovateDesktopSiteTitle",
    "scanovateDesktopSiteText",
    "scanovateDesktopSiteMenu",
    "scanovateDesktopSiteSettings",
    "scanovateDesktopSitePortrait",
    "scanovateDesktopSiteCheck",
    "scanovateDesktopSiteContinue",
    "scanovateIPadChromeTitle",
    "scanovateIPadChromeText",
    "scanovateIPadChromeMenu",
    "scanovateIPadChromeCheck",
    "scanovateHoldingStepTitle",
    "scanovateHoldingStepLead",
    "scanovateHoldingCameraLabel",
    "scanovateHoldingPhotoLabel",
    "scanovateHoldingKeepStill",
    "scanovateHoldingCountdown",
    "scanovateHoldingProgress",
    "scanovateHoldingRetake",
    "scanovateHoldingUse",
    "scanovateHoldingClose",
    "scanovateHoldingSwitchCamera",
    "scanovateHoldingSwitchFailed",
    "scanovateHoldingSwitching",
    "scanovateHoldingFile",
    "scanovateCheckingTitle",
    "scanovateCheckingLead",
    "scanovateCheckingScanned",
    "scanovateCheckingVerifying",
    "scanovateCheckingReading",
    "scanovateTryAgain",
    "scanovateStartOver",
    "scanovateCameraProblemTitle",
    "scanovateCameraProblemText",
    "scanovateCameraDismissedTitle",
    "scanovateCameraDismissedText",
    "scanovateFaceRetryTitle",
    "scanovateFaceRetryText",
    "scanovateSessionExpiredTitle",
    "scanovateSessionExpiredText",
    "scanovateStartAgainTitle",
    "scanovateStartAgainText",
    "scanovateClosedTitle",
    "scanovateClosedText",
    "scanovateUploadProblemTitle",
    "scanovateUploadProblemText",
    "scanovateProblemTitle",
    "scanovateProblemText",
] as const
