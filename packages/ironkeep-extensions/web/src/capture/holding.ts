// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {
    CameraChoice,
    deviceStorage,
    storeFacing,
    storedFacing,
} from "../../../../keycloak-ui/src/login/scanovate/camera"
import {
    CameraSession,
    HOLDING_CAMERA,
    SwitchOutcome,
    canSwitch,
    holdingCamera,
    mirrorsPreview,
    type Camera,
    type OpenedCamera,
} from "../../../../keycloak-ui/src/login/scanovate/cameraSession"
import {documentShape, holdingGuide} from "../../../../keycloak-ui/src/login/scanovate/guide"
import {
    STILL,
    sampler,
    secondsLeft,
    trackStillness,
} from "../../../../keycloak-ui/src/login/scanovate/stillness"
import {CaptureProblem} from "../../../../keycloak-ui/src/login/scanovate/types"
import {h, icon, svg} from "../element"
import {
    TOKEN_HEADER,
    type Dispatch,
    type DocumentCaptureData,
    type Holding,
    type Say,
    type Upload,
} from "./data"
import {cameraSwitch} from "./service"

/** How often to look whether the picture moves. */
const SAMPLE_MS = 100
const JPEG = "image/jpeg"
const QUALITY = 0.92
/**
 * The longer side of a photo from a file. A camera of a phone makes far larger ones than anybody
 * needs.
 */
const LONGEST_SIDE = 2560

/**
 * The page's own camera: people hold the document next to the face, and the photo is taken by
 * itself once the picture has been still for some seconds. There is no button for it, so no photo
 * is ever blurred. They look at it, and it is sent before the login goes on.
 */
export function holdingView(
    data: DocumentCaptureData,
    holding: Holding,
    say: Say,
    dispatch: Dispatch,
    signal: AbortSignal
): HTMLElement {
    const fail = (problem: CaptureProblem) => {
        if (!signal.aborted) dispatch({type: "problem", problem})
    }

    // What is on the page

    const video = h("video", {
        "aria-label": say("scanovateHoldingCameraLabel"),
        autoplay: true,
        playsinline: true,
    })
    // As an attribute it counts only for a page that was parsed, and Safari plays nothing that has
    // sound by itself.
    video.muted = true
    const view = h("div", {class: "sequent-capture-view"}, video)
    const guide = outline(data.documentType)
    const status = h("p", {"aria-live": "polite"})
    const failed = h("p", {role: "alert", hidden: true}, say("scanovateHoldingSwitchFailed"))
    const bar = h("progress", {
        max: 100,
        value: 0,
        "aria-label": say("scanovateHoldingProgress"),
    })
    const wait = h("div", {class: "sequent-capture-status"}, failed, status, bar)
    const close = h(
        "button",
        {
            type: "button",
            class: "sequent-capture-close",
            "aria-label": say("scanovateHoldingClose"),
            onclick: () => fail(CaptureProblem.Closed),
        },
        icon("close")
    )
    const element = h(
        "div",
        {class: "sequent-capture-window"},
        view,
        h(
            "div",
            {class: "sequent-capture-heading"},
            h("h1", {id: "sequent-capture-title"}, say("scanovateHoldingStepTitle")),
            h("p", {}, say("scanovateHoldingStepLead", data.documentName))
        ),
        close,
        wait
    )

    // The camera

    let session: CameraSession | undefined
    let camera: Camera | null = null
    let cameras: Camera[] = []
    let sampling: ReturnType<typeof setInterval> | undefined
    let looking = false

    const tell = (progress: number) => {
        bar.value = Math.round(progress * 100)
        const text =
            progress > 0
                ? say("scanovateHoldingCountdown", String(secondsLeft(progress, holding.seconds)))
                : say("scanovateHoldingKeepStill")
        // Nothing is said again as long as the text is the same.
        if (status.textContent !== text) status.textContent = text
    }

    const pause = () => {
        clearInterval(sampling)
        guide.remove()
        tell(0)
    }

    /** Looks at the picture until it has been still for long enough. */
    const watch = () => {
        pause()
        const sample = sampler()
        if (sample === null) return fail(CaptureProblem.Camera)
        view.after(guide)
        let stillness = STILL
        sampling = setInterval(() => {
            if (video.readyState < HTMLMediaElement.HAVE_CURRENT_DATA || !isLive(video)) return
            const now = performance.now()
            const step = trackStillness(stillness, sample(video), now, holding.seconds * 1000)
            stillness = step.state
            tell(step.progress)
            if (step.captured) take()
        }, SAMPLE_MS)
    }

    const take = () => {
        const photo = drawn(video, video.videoWidth, video.videoHeight)
        if (photo === null) return fail(CaptureProblem.Camera)
        pause()
        review(photo)
    }

    const listCameras = () => {
        void session?.cameras().then((listed) => {
            cameras = listed
            const shown = !looking && canSwitch(HOLDING_CAMERA, cameras)
            if (shown && !signal.aborted) close.after(other)
            else other.remove()
        })
    }

    const display = (opened: OpenedCamera) => {
        if (session === undefined || signal.aborted) return
        const mine = session
        camera = opened.camera
        view.classList.toggle("mirrored", mirrorsPreview(camera))
        video.hidden = looking
        video.srcObject = opened.stream
        video.play().catch(() => undefined)
        listCameras()
        // Unplugged, or taken by another application. One that we stop ourselves does not end like
        // this.
        opened.stream.getVideoTracks()[0]?.addEventListener("ended", () => {
            if (mine.camera !== opened.camera) return
            void mine.reopen().then((again) => {
                if (again === null) fail(CaptureProblem.Camera)
                else display(again)
            })
        })
    }

    video.addEventListener("loadeddata", () => {
        if (isLive(video) && !looking) watch()
    })

    const change = async () => {
        if (session === undefined) return
        other.disabled = true
        other.setAttribute("aria-busy", "true")
        failed.hidden = true
        // The last picture of the camera would look as if it had stopped working.
        pause()
        video.hidden = true
        status.textContent = say("scanovateHoldingSwitching")
        const {outcome, opened} = await session.switch(cameras)
        if (signal.aborted) return
        other.disabled = false
        other.removeAttribute("aria-busy")
        if (outcome === SwitchOutcome.Lost) return fail(CaptureProblem.Camera)
        if (opened === null) {
            // There was nothing to change to, and the camera never stopped.
            video.hidden = false
            return watch()
        }
        failed.hidden = outcome === SwitchOutcome.Switched
        // For the next person at this device. The camera of a computer has no side to remember.
        const {facing} = opened.camera
        if (outcome === SwitchOutcome.Switched && facing !== null) {
            storeFacing(deviceStorage(), facing, CameraChoice.Holding)
        }
        display(opened)
    }
    const other = cameraSwitch(say("scanovateHoldingSwitchCamera"), () => void change())

    // The photo

    const review = (photo: HTMLCanvasElement) => {
        looking = true
        other.remove()
        wait.remove()
        video.hidden = true
        photo.setAttribute("role", "img")
        photo.setAttribute("aria-label", say("scanovateHoldingPhotoLabel"))
        view.after(photo)
        const sent = h("progress", {
            max: 100,
            value: 0,
            hidden: true,
            "aria-label": say("scanovateHoldingUse"),
        })
        const use = h(
            "button",
            {type: "button", class: "sequent-button primary"},
            say("scanovateHoldingUse")
        )
        const again = h(
            "button",
            {type: "button", class: "sequent-button"},
            say("scanovateHoldingRetake")
        )
        const actions = h("div", {class: "sequent-capture-actions"}, sent, use, again)
        element.append(actions)
        use.focus()
        again.addEventListener("click", () => {
            looking = false
            photo.remove()
            actions.remove()
            failed.hidden = true
            element.append(wait)
            if (session === undefined) return offerFile()
            // It went on all the time, so that it is there at once.
            video.hidden = false
            listCameras()
            watch()
        })
        use.addEventListener("click", async () => {
            for (const button of [use, again, close]) button.disabled = true
            sent.hidden = false
            const blob = await new Promise<Blob | null>((done) => photo.toBlob(done, JPEG, QUALITY))
            if (blob === null) return fail(CaptureProblem.Camera)
            const problem = await upload(holding, blob, signal, (share) => {
                sent.value = Math.round(share * 100)
            })
            if (signal.aborted) return
            if (problem === null) dispatch({type: "done"})
            else fail(problem)
        })
    }

    /** For a browser that has no camera, where the server allows it. */
    const offerFile = () => {
        const input = h("input", {type: "file", accept: "image/*", capture: "user"})
        input.addEventListener("change", async () => {
            const [file] = input.files ?? []
            const photo = file && (await drawnFrom(file))
            if (signal.aborted || file === undefined) return
            if (photo) review(photo)
            else status.textContent = say("scanovateProblemText")
        })
        const button = h(
            "label",
            {class: "sequent-capture-file"},
            say("scanovateHoldingFile"),
            input
        )
        status.textContent = ""
        wait.replaceChildren(status, button)
        video.hidden = true
    }

    // Now

    signal.addEventListener("abort", () => {
        clearInterval(sampling)
        session?.close()
        video.srcObject = null
    })
    tell(0)
    const devices = navigator.mediaDevices as MediaDevices | undefined
    const noCamera = () => {
        if (holding.file !== true) return fail(CaptureProblem.Camera)
        session?.close()
        session = undefined
        offerFile()
    }
    if (devices?.getUserMedia === undefined) {
        // Not before the caller has what this returns.
        queueMicrotask(noCamera)
        return element
    }
    const preferred = storedFacing(deviceStorage(), HOLDING_CAMERA.preferred, CameraChoice.Holding)
    session = new CameraSession(devices, holdingCamera(preferred))
    devices.addEventListener?.("devicechange", listCameras, {signal})
    void session.start().then((opened) => {
        if (signal.aborted) return
        if (opened === null) noCamera()
        else display(opened)
    })
    return element
}

/**
 * Whether a video shows a camera that is on. One that was stopped leaves its last picture, which is
 * perfectly still: it must never become the photo.
 */
function isLive(video: HTMLVideoElement): boolean {
    const stream = video.srcObject
    return (
        stream instanceof MediaStream &&
        stream.getVideoTracks().some((track) => track.readyState === "live")
    )
}

/**
 * What something shows, on a canvas: the page's policy allows no pictures from memory, and none is
 * needed.
 */
function drawn(source: CanvasImageSource, width: number, height: number): HTMLCanvasElement | null {
    const canvas = h("canvas", {width, height})
    const context = canvas.getContext("2d")
    if (context === null || width === 0 || height === 0) return null
    context.drawImage(source, 0, 0, width, height)
    return canvas
}

async function drawnFrom(file: File): Promise<HTMLCanvasElement | null> {
    try {
        const picture = await createImageBitmap(file)
        const scale = Math.min(LONGEST_SIDE / Math.max(picture.width, picture.height), 1)
        const canvas = drawn(
            picture,
            Math.round(picture.width * scale),
            Math.round(picture.height * scale)
        )
        picture.close()
        return canvas
    } catch {
        return null
    }
}

/** Sends the photo, and tells what went wrong. `fetch` cannot say how much of it is on its way. */
export function upload(
    {url, token}: Upload,
    photo: Blob,
    signal: AbortSignal,
    progress: (share: number) => void
): Promise<CaptureProblem | null> {
    return new Promise((resolve) => {
        const request = new XMLHttpRequest()
        request.open("PUT", url)
        request.setRequestHeader(TOKEN_HEADER, token)
        request.setRequestHeader("Content-Type", JPEG)
        request.upload.addEventListener("progress", ({loaded, total, lengthComputable}) => {
            if (lengthComputable) progress(loaded / total)
        })
        request.addEventListener("load", () => {
            if (request.status === 401) resolve(CaptureProblem.InvalidToken)
            else
                resolve(
                    request.status >= 200 && request.status < 300 ? null : CaptureProblem.Upload
                )
        })
        for (const event of ["error", "timeout", "abort"]) {
            request.addEventListener(event, () => resolve(CaptureProblem.Upload))
        }
        signal.addEventListener("abort", () => request.abort())
        request.send(photo)
    })
}

/**
 * Faint lines where the face and the document go. They lie over the camera only: neither the photo
 * nor what is looked at for movement has them.
 */
function outline(documentType: string): SVGSVGElement {
    const shape = documentShape(documentType)
    const {width, height, face, document: paper, photo, lines} = holdingGuide(shape)
    const shoulders = [
        `M ${photo.x + photo.width * 0.14} ${photo.y + photo.height}`,
        `A ${photo.width * 0.36} ${photo.height * 0.36} 0 0 1`,
        `${photo.x + photo.width * 0.86} ${photo.y + photo.height}`,
    ].join(" ")
    const {radius, ...edges} = paper
    return svg(
        "svg",
        {
            class: "sequent-capture-guide",
            "aria-hidden": "true",
            viewBox: `0 0 ${width} ${height}`,
            "data-shape": shape,
        },
        svg("ellipse", face),
        svg("rect", {...edges, rx: radius}),
        svg(
            "g",
            {class: "detail"},
            svg("rect", {...photo, rx: 1}),
            svg("circle", {
                cx: photo.x + photo.width / 2,
                cy: photo.y + photo.height * 0.42,
                r: photo.width * 0.22,
            }),
            svg("path", {d: shoulders}),
            ...lines.map(({x1, x2, y}) => svg("line", {x1, x2, y1: y, y2: y}))
        )
    )
}
