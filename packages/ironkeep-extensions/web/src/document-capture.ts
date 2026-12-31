// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {CameraFacing} from "../../../keycloak-ui/src/login/scanovate/camera"
import {
    askFaceVerdict,
    captureReducer,
    initialCaptureState,
    shownProblem,
    type CaptureEvent,
    type CaptureState,
} from "../../../keycloak-ui/src/login/scanovate/capture"
import {
    DesktopSite,
    IPadBrowser,
    desktopSiteFor,
    enrollmentStartUrl,
    faceCheckFor,
    iPadBrowserFor,
    isIPad,
    orientationOf,
    userAgentClass,
} from "../../../keycloak-ui/src/login/scanovate/device"
import {
    ACTION_PARAM,
    CAMERA_DETAIL_PARAM,
    CAMERA_FACING_PARAM,
    CAMERA_LABEL_PARAM,
    CAMERA_REQUESTED_PARAM,
    CAMERA_ZOOM_PARAM,
    CaptureAction,
    DEVICE_DESKTOP_SITE_PARAM,
    DEVICE_IPAD_BROWSER_PARAM,
    DEVICE_IPAD_PARAM,
    DEVICE_ORIENTATION_PARAM,
    DEVICE_TOUCH_PARAM,
    DEVICE_UA_PARAM,
    FACE_CAMERA_DETAIL_PARAM,
    FACE_CAMERA_LABEL_PARAM,
} from "../../../keycloak-ui/src/login/scanovate/form"
import {CaptureProblem, CaptureStage} from "../../../keycloak-ui/src/login/scanovate/types"
import base from "./base.css?inline"
import type {DocumentCaptureData, Say} from "./capture/data"
import {holdingView} from "./capture/holding"
import {firstFacing, serviceView, sharesFrame, type Seen, type ServiceView} from "./capture/service"
import css from "./document-capture.css?inline"
import {DataElement, define, h, sheetOf, textsOf, type Values} from "./element"

export type {DocumentCaptureData} from "./capture/data"

/** Texts of a card by the problem that it is about. */
const PROBLEMS: Record<CaptureProblem, string> = {
    [CaptureProblem.Camera]: "scanovateCameraProblem",
    [CaptureProblem.CameraDismissed]: "scanovateCameraDismissed",
    [CaptureProblem.FaceNotConfirmed]: "scanovateFaceRetry",
    [CaptureProblem.Expired]: "scanovateSessionExpired",
    [CaptureProblem.InvalidToken]: "scanovateStartAgain",
    [CaptureProblem.Closed]: "scanovateClosed",
    [CaptureProblem.Upload]: "scanovateUploadProblem",
    [CaptureProblem.Generic]: "scanovateProblem",
}

/** Settings of a browser with which faces cannot be checked. */
const DESKTOP_SITE = {
    name: "scanovateDesktopSite",
    steps: [
        "scanovateDesktopSiteMenu",
        "scanovateDesktopSiteSettings",
        "scanovateDesktopSitePortrait",
    ],
}
const IPAD_CHROME = {
    name: "scanovateIPadChrome",
    steps: ["scanovateIPadChromeMenu", "scanovateIPadChromeCheck"],
}

/**
 * Leads through the steps: the document, the face, a photo with both if the server asks for it.
 * What came out of them goes from the service to the server directly. The answer only says that
 * everything is done, and what the cameras were.
 */
export class DocumentCapture extends DataElement<DocumentCaptureData> {
    protected override readonly sheet = SHEET

    protected override covered(): string[] {
        return [ACTION_PARAM]
    }

    protected override show(data: DocumentCaptureData, signal: AbortSignal) {
        const capture = new Capture(this, data, signal, (values) => this.answer(values))
        capture.draw()
    }
}

class Capture {
    private state: CaptureState
    private desktopSite = desktopSiteFor()
    private iPadBrowser = iPadBrowserFor()
    /** While the server is asked whether the face was confirmed. */
    private confirming = false
    private readonly seen: Seen
    private readonly say: Say
    private readonly onIPad = isIPad()

    /** What is drawn, and what ends it. */
    private drawn = ""
    private step = new AbortController()
    private service: ServiceView | undefined

    constructor(
        private readonly host: HTMLElement,
        private readonly data: DocumentCaptureData,
        private readonly signal: AbortSignal,
        private readonly answer: (values: Values) => void
    ) {
        this.say = textsOf(data.texts)
        this.state = initialCaptureState(data.holding !== undefined, faceCheckFor())
        this.seen = {facing: firstFacing(data), document: null, face: null}
        signal.addEventListener("abort", () => this.step.abort())
    }

    private readonly dispatch = (event: CaptureEvent) => {
        const verdict = this.data.holding?.livenessResult
        // Somebody whose face was not confirmed need not take the photo first: it would not change
        // anything.
        if (event.type === "done" && this.state.stage === CaptureStage.Face && verdict) {
            this.confirming = true
            // The token says enough: no cookies.
            const ask = (url: string, init: RequestInit) =>
                fetch(url, {...init, credentials: "omit"})
            this.draw()
            void askFaceVerdict(ask, verdict.url, verdict.token).then((passed) => {
                this.confirming = false
                this.change({type: passed === false ? "faceFailed" : "done"})
            })
            return
        }
        this.change(event)
    }

    private change(event: CaptureEvent) {
        // Something that took its time may end after the page has gone on.
        if (this.signal.aborted) return
        this.state = captureReducer(this.state, event)
        this.draw()
    }

    /**
     * Draws what is to be seen now. Parts that stay the same are left as they are, above all a
     * frame with a camera.
     */
    draw() {
        const {stage, problem, attempt} = this.state
        if (this.desktopSite === DesktopSite.Found) {
            return this.replace("desktop-site", () =>
                this.settings(DESKTOP_SITE, () => (this.desktopSite = DesktopSite.Continued))
            )
        }
        if (this.iPadBrowser === IPadBrowser.Found) {
            return this.replace("ipad-browser", () =>
                this.settings(IPAD_CHROME, () => (this.iPadBrowser = IPadBrowser.Continued))
            )
        }
        if (stage === CaptureStage.Checking || this.confirming) {
            this.replace("checking", () => this.checking())
            if (stage === CaptureStage.Checking) this.finish()
            return
        }
        if (problem !== null) {
            return this.replace(`problem ${attempt}`, () => this.problem(problem))
        }
        const {holding} = this.data
        if (stage === CaptureStage.Holding && holding !== undefined) {
            return this.replace(`holding ${attempt}`, (signal) =>
                this.window(holdingView(this.data, holding, this.say, this.dispatch, signal))
            )
        }
        if (stage !== CaptureStage.Document && stage !== CaptureStage.Face) return
        const part = sharesFrame(this.data) ? "service" : stage
        this.replace(`${part} ${attempt}`, (signal) => {
            const device = {onIPad: this.onIPad, browser: this.iPadBrowser}
            this.service = serviceView(
                this.data,
                this.say,
                this.seen,
                device,
                this.dispatch,
                signal
            )
            return this.window(this.service.element)
        })
        this.service?.show(stage)
    }

    private replace(name: string, make: (signal: AbortSignal) => HTMLElement) {
        if (name === this.drawn) return
        this.drawn = name
        this.step.abort()
        this.step = new AbortController()
        const view = make(this.step.signal)
        this.host.replaceChildren(view)
        if (view instanceof HTMLDialogElement) view.showModal()
        else view.querySelector<HTMLElement>("h2")?.focus()
    }

    /**
     * The camera covers the whole window: the service takes a frame much smaller than that for a
     * browser with open tools for developers, and refuses to check a face there. A modal dialog is
     * above everything, wherever this element is.
     */
    private window(content: HTMLElement): HTMLElement {
        const dialog = h(
            "dialog",
            {class: "sequent-capture", "aria-labelledby": "sequent-capture-title"},
            content
        )
        // The way out is the button for it, which leads to what one can do next.
        dialog.addEventListener("cancel", (event) => event.preventDefault())
        return dialog
    }

    private card(name: string, ...rest: (HTMLElement | false | undefined)[]): HTMLElement {
        const title = h(
            "h2",
            {class: "sequent-capture-title", tabindex: -1},
            this.say(`${name}Title`)
        )
        return h("div", {class: "sequent-stack"}, title, ...rest)
    }

    private button(key: string, onclick: () => void, kind = ""): HTMLElement {
        const name = `sequent-button ${kind}`.trim()
        return h("button", {type: "button", class: name, onclick}, this.say(key))
    }

    /** Asks to change a setting of the browser before any camera opens. */
    private settings({name, steps}: typeof DESKTOP_SITE, goOn: () => void): HTMLElement {
        return this.card(
            name,
            h("p", {}, this.say(`${name}Text`)),
            h(
                "ol",
                {class: "sequent-capture-steps"},
                ...steps.map((key) => h("li", {}, this.say(key)))
            ),
            // A new page, with whatever the browser says of itself now.
            this.button("scanovateDesktopSiteCheck", () => this.restart(), "primary"),
            // This may be wrong about the device, so it keeps nobody out.
            this.button(
                "scanovateDesktopSiteContinue",
                () => {
                    goOn()
                    this.draw()
                },
                "quiet"
            )
        )
    }

    private problem(kind: CaptureProblem): HTMLElement {
        const shown = shownProblem(kind, this.state.faceCheck)
        const canTryAgain =
            shown !== CaptureProblem.InvalidToken && shown !== CaptureProblem.CameraDismissed
        const canStartOver = shown !== CaptureProblem.FaceNotConfirmed
        const elsewhere = this.state.stage === CaptureStage.Face && this.onIPad
        return this.card(
            PROBLEMS[shown],
            h("p", {role: "alert"}, this.say(`${PROBLEMS[shown]}Text`)),
            elsewhere && this.elsewhere(),
            canTryAgain &&
                this.button("scanovateTryAgain", () => this.change({type: "tryAgain"}), "primary"),
            canStartOver &&
                this.button(
                    "scanovateStartOver",
                    () => this.restart(),
                    canTryAgain ? undefined : "primary"
                )
        )
    }

    /** Where to start again on a phone. This login cannot move there. */
    private elsewhere(): HTMLElement | undefined {
        const {clientBaseUrl, enrollmentCode} = this.data
        const address = enrollmentStartUrl({clientBaseUrl})
        if (address === null) return undefined
        return h(
            "details",
            {class: "sequent-capture-elsewhere"},
            h("summary", {}, this.say("scanovateIPadOtherDevice")),
            h("p", {}, this.say("scanovateIPadLead")),
            enrollmentCode !== undefined &&
                h("img", {
                    src: enrollmentCode,
                    alt: this.say("scanovateIPadQrLabel"),
                    width: 176,
                    height: 176,
                }),
            h("p", {class: "sequent-capture-address"}, address)
        )
    }

    private checking(): HTMLElement {
        const steps = [
            ["scanovateCheckingScanned", "done"],
            ["scanovateCheckingVerifying", "current"],
            ["scanovateCheckingReading", "next"],
        ] as const
        return this.card(
            "scanovateChecking",
            h("p", {role: "status"}, this.say("scanovateCheckingLead")),
            h(
                "ol",
                {class: "sequent-capture-checks"},
                ...steps.map(([key, state]) =>
                    h(
                        "li",
                        {class: state, "aria-current": state === "current" && "step"},
                        this.say(key)
                    )
                )
            )
        )
    }

    /** New tokens from the server. That uses up none of the attempts. */
    private restart() {
        this.answer({[ACTION_PARAM]: CaptureAction.Retry, ...this.device()})
    }

    private finish() {
        const {facing, document} = this.seen
        this.answer({
            [ACTION_PARAM]: CaptureAction.Capture,
            [CAMERA_REQUESTED_PARAM]: facing === CameraFacing.Front ? "front" : "back",
            [CAMERA_FACING_PARAM]: document?.facing ?? "unknown",
            [CAMERA_LABEL_PARAM]: document?.label ?? "",
            [CAMERA_ZOOM_PARAM]: String(document?.zoomed ?? false),
            [CAMERA_DETAIL_PARAM]: document?.detail ?? "",
            ...this.device(),
        })
    }

    /**
     * For the log of the server: a few known words about the device, and nothing about the person.
     */
    private device(): Values {
        return {
            [DEVICE_UA_PARAM]: userAgentClass(),
            [DEVICE_TOUCH_PARAM]: String(navigator.maxTouchPoints ?? 0),
            [DEVICE_IPAD_PARAM]: String(this.onIPad),
            [DEVICE_ORIENTATION_PARAM]: orientationOf(),
            [DEVICE_DESKTOP_SITE_PARAM]: this.desktopSite,
            [DEVICE_IPAD_BROWSER_PARAM]: this.iPadBrowser,
            [FACE_CAMERA_LABEL_PARAM]: this.seen.face?.label ?? "",
            [FACE_CAMERA_DETAIL_PARAM]: this.seen.face?.detail ?? "",
        }
    }
}

const SHEET = sheetOf(base + css)

define("sequent-document-capture", DocumentCapture)
