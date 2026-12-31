// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {
    CameraFacing,
    canChooseCamera,
    clearanceAround,
    deviceStorage,
    frameDevices,
    mostCameras,
    otherFacing,
    shownCamera,
    startingFacing,
    storeFacing,
    storedFacing,
    touchesFrameCamera,
    watchFrame,
    watchRearCamera,
    type CameraSeen,
    type CameraUsed,
} from "../../../../keycloak-ui/src/login/scanovate/camera"
import {
    acceptsMessage,
    captureEvent,
    parseScanovateMessage,
} from "../../../../keycloak-ui/src/login/scanovate/capture"
import {IPadBrowser, showsCenterStageTip} from "../../../../keycloak-ui/src/login/scanovate/device"
import {keepLaidOut} from "../../../../keycloak-ui/src/login/scanovate/layout"
import {CaptureStage, ScanovateMessageKind} from "../../../../keycloak-ui/src/login/scanovate/types"
import {h, icon} from "../element"
import type {Dispatch, DocumentCaptureData, Say} from "./data"

/** How often to look at what tells nobody that it changed. */
const LOOK_MS = 1000

export type ServiceStage = CaptureStage.Document | CaptureStage.Face

/** What the cameras of the service were, for the log of the server. */
export interface Seen {
    facing: CameraFacing
    document: CameraUsed | null
    face: CameraSeen | null
}

export interface ServiceView {
    element: HTMLElement
    show(stage: ServiceStage): void
}

/** Whether both pages of the service can follow each other in one frame. */
export function sharesFrame(data: DocumentCaptureData): boolean {
    const ours = (url: string) => canChooseCamera(url, location.href)
    return ours(data.ocr.url) && ours(data.liveness.url)
}

export function firstFacing(data: DocumentCaptureData): CameraFacing {
    return storedFacing(deviceStorage(), startingFacing(data.documentCamera))
}

/** The document that a frame shows, or nothing if it is of another origin. */
function documentOf(frame: HTMLIFrameElement): Document | null {
    try {
        return frame.contentDocument
    } catch {
        return null
    }
}

/**
 * The pages of the service, in a frame over the whole window.
 *
 * Safari keeps what somebody answered about the camera for the frame that asked, and a new frame
 * asks again. So the next page, and the same page with the other camera, open in the same frame.
 * That adds nothing to the browser's history either.
 */
export function serviceView(
    data: DocumentCaptureData,
    say: Say,
    seen: Seen,
    device: {onIPad: boolean; browser: IPadBrowser},
    dispatch: Dispatch,
    signal: AbortSignal
): ServiceView {
    const frame = h("iframe", {allow: "camera *; microphone *"})
    const holder = h("div", {class: "sequent-capture-frame"}, frame)
    const title = h("h1", {id: "sequent-capture-title"})
    const lead = h("p")
    const element = h(
        "div",
        {class: "sequent-capture-window"},
        holder,
        // The pages of the service show a title of their own.
        h("div", {class: "sequent-hidden"}, title, lead)
    )
    frame.addEventListener("load", () => frame.contentWindow?.focus())

    let shown: ServiceStage | undefined
    let url = ""
    /** The page that is finished has nothing more to say while the next one loads. */
    let finished: Document | null = null
    let step = new AbortController()
    let camera = new AbortController()
    signal.addEventListener("abort", () => {
        step.abort()
        camera.abort()
    })

    const listen = (event: MessageEvent) => {
        if (!acceptsMessage(event, frame.contentWindow, location.origin, url)) return
        const message = parseScanovateMessage(event.data)
        if (message === null) return
        const speaking = documentOf(frame)
        if (speaking !== null && speaking === finished) return
        if (message.kind === ScanovateMessageKind.Done) finished = speaking
        dispatch(captureEvent(message))
    }
    window.addEventListener("message", listen, {signal})

    const open = () => {
        if (!frame.hasAttribute("src")) {
            frame.src = url
            return
        }
        finished = documentOf(frame)
        frame.contentWindow?.location.replace(new URL(url, location.href).href)
    }

    /** Tells the page which camera to open. Without a word it opens the rear one. */
    const chooseCamera = () => {
        camera.abort()
        camera = new AbortController()
        const clearance = () => {
            const over = element.querySelectorAll("[data-over]")
            const edges = Array.from(over, (part) => part.getBoundingClientRect())
            return clearanceAround(frame.getBoundingClientRect(), edges)
        }
        const report = (used: CameraUsed) => (seen.document = used)
        const stop =
            seen.facing === CameraFacing.Front
                ? watchFrame(frame, seen.facing, undefined, report, clearance)
                : watchRearCamera(frame, undefined, clearance)
        camera.signal.addEventListener("abort", stop)
    }

    const every = (look: () => void) => {
        look()
        const timer = setInterval(look, LOOK_MS)
        step.signal.addEventListener("abort", () => clearInterval(timer))
    }

    /**
     * Offers the other camera as soon as there is one: browsers tell only after somebody allowed
     * the first one.
     */
    const offerSwitch = () => {
        const text = () =>
            say(
                seen.facing === CameraFacing.Rear
                    ? "scanovateUseFrontCamera"
                    : "scanovateUseRearCamera"
            )
        const button = cameraSwitch(text(), () => {
            seen.facing = otherFacing(seen.facing)
            storeFacing(deviceStorage(), seen.facing)
            label(button, text())
            open()
            chooseCamera()
        })
        const mine = step.signal
        every(() => {
            if (button.isConnected) return
            void mostCameras([navigator.mediaDevices, frameDevices(frame)]).then((count) => {
                if (count > 1 && !mine.aborted) element.append(button)
            })
        })
        mine.addEventListener("abort", () => button.remove())
    }

    const note = (...lines: (HTMLElement | null)[]) => {
        const element_ = h("div", {class: "sequent-capture-note", "data-over": true}, ...lines)
        element.append(element_)
        step.signal.addEventListener("abort", () => element_.remove())
        return element_
    }

    const showDocument = () => {
        title.textContent = say("scanovateDocumentStepTitle")
        lead.textContent = say("scanovateDocumentStepLead", data.documentName)
        // Only of a page of ours, and never of the one that checks the face: see
        // `touchesFrameCamera`.
        const mayTouch = touchesFrameCamera(CaptureStage.Document, url, location.href)
        if (mayTouch) {
            chooseCamera()
            const stop = keepLaidOut(frame)
            step.signal.addEventListener("abort", stop)
            offerSwitch()
        }
        const {message, attemptsLeft, maxAttempts, brand} = data
        if (brand !== undefined) {
            const mark = h(
                "div",
                {class: "sequent-capture-brand", "data-over": true},
                brand.logo === undefined ? brand.name : h("img", {src: brand.logo, alt: brand.name})
            )
            element.append(mark)
            step.signal.addEventListener("abort", () => mark.remove())
        }
        if (message !== undefined || attemptsLeft < maxAttempts) {
            const role = message?.level === "error" ? "alert" : "status"
            note(
                message === undefined ? null : h("p", {role}, message.text),
                attemptsLeft < maxAttempts ? attemptsLine(say, attemptsLeft) : null
            )
        }
    }

    const showFace = () => {
        title.textContent = say("scanovateFaceStepTitle")
        lead.textContent = say("scanovateFaceStepLead", data.documentName)
        every(() => (seen.face = shownCamera(frame) ?? seen.face))
        if (!showsCenterStageTip(CaptureStage.Face, device.onIPad, false)) return
        const close = h(
            "button",
            {type: "button", class: "sequent-capture-link", onclick: () => tip.remove()},
            say("scanovateIPadTipClose")
        )
        const tip = note(
            h("p", {}, say("scanovateIPadTip")),
            device.browser === IPadBrowser.Continued
                ? h("p", {}, say("scanovateIPadChromeTip"))
                : null,
            close
        )
        tip.setAttribute("role", "note")
    }

    return {
        element,
        show(stage) {
            if (stage === shown) return
            step.abort()
            camera.abort()
            step = new AbortController()
            shown = stage
            const reading = stage === CaptureStage.Document
            element.dataset["stage"] = reading ? "document" : "face"
            url = reading ? data.ocr.url : data.liveness.url
            frame.title = say(reading ? "scanovateDocumentFrameTitle" : "scanovateFaceFrameTitle")
            open()
            if (reading) showDocument()
            else showFace()
        },
    }
}

export function attemptsLine(say: Say, left: number): HTMLElement {
    const text =
        left === 1 ? say("scanovateAttemptsLeftOne") : say("scanovateAttemptsLeft", String(left))
    return h("p", {}, text)
}

function label(button: HTMLElement, text: string) {
    button.setAttribute("aria-label", text)
    button.title = text
}

/** The other camera: one button, in the same corner of every step that has a choice. */
export function cameraSwitch(text: string, onclick: () => void): HTMLButtonElement {
    const button = h(
        "button",
        {type: "button", class: "sequent-capture-switch", "data-over": true, onclick},
        icon("switchCamera")
    )
    label(button, text)
    return button
}
