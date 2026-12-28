// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import type {Meta, StoryObj} from "@storybook/react-vite"
import {expect, userEvent, waitFor, within} from "storybook/test"
import type {DeepPartial} from "keycloakify/tools/DeepPartial"
import {createKcPageStory} from "../KcPageStory"
import type {KcContext} from "../KcContext"
import {CameraChoice} from "../scanovate/camera"
import {orientationOf, userAgentClass} from "../scanovate/device"
import {ScanovateErrorCode} from "../scanovate/types"

const {KcPageStory} = createKcPageStory({pageId: "scanovate-capture.ftl"})

type CaptureContext = DeepPartial<Extract<KcContext, {pageId: "scanovate-capture.ftl"}>>

// Stand-ins for Scanovate's OCR and Liveness Plus pages: they post the same
// messages to the parent window as the real ones, when a button is pressed.
const FAKE_ERRORS = [
    ScanovateErrorCode.CameraPermissionBlocked,
    ScanovateErrorCode.SessionExpired,
    ScanovateErrorCode.ServerError,
    ScanovateErrorCode.UserPressedClose,
    ScanovateErrorCode.InvalidToken,
]

// Where Scanovate's pages draw their own text. OCR: the title centred at the
// top (20px; 60px only for a mobile user agent, and iPadOS Safari sends a
// desktop one), the close button across from it and the tips at the bottom.
// Liveness Plus: the title at 10% of the height and the instruction at
// calc(77.5% + 20px).
const FAKE_LAYOUT = {
    OCR: {
        title: "top: 60px; padding: 10px; border-radius: 5px; background: rgba(23, 52, 73, 0.88)",
        instruction: "",
        instructionText: "Place Card Here",
    },
    "Liveness Plus": {
        title: "top: 10%",
        instruction: "top: calc(77.5% + 20px)",
        instructionText: "Move your face closer",
    },
}
const FAKE_TITLES = {OCR: "Scan Your Passport", "Liveness Plus": "Center Your Face"}

/** What the fake camera of the document scan sees: a light picture or a dark one. */
enum Picture {
    Dark = "dark",
    Bright = "bright",
}
const PICTURE_SHADES = {
    [Picture.Dark]: ["#4a5d6e", "#1f2b36", "rgba(255, 255, 255, 0.18)"],
    [Picture.Bright]: ["#ffffff", "#d7dee3", "rgba(23, 52, 73, 0.12)"],
}

// OCR's page shows its camera as Scanovate's bundle does: a screenshot
// container with a full-window, flex-centred, black video container; in it,
// in this order, the video at 100vw x 100vh contained, the capture canvas
// (hidden), the close button, the overlay canvas, the sweeping line, the
// hidden card animation, the title and the instruction. The overlay canvas
// is as big as the picture shown (plus a pixel), centred on the window; it is
// shaded 0.7 black with a rounded hole cut out and stroked white, 0.9 of it
// across in the mobile profile and 0.75 in the desktop one, and drawn again
// 50 ms after each resize. The profile is the page's `profile` URL parameter
// (a fragment one: a blob URL with a query does not load). The picture is a
// plain pattern, 1280 x 720, upright on a window higher than wide.
const fakeCamera = (picture: Picture) => {
    const [from, to, lines] = PICTURE_SHADES[picture]
    return `<div class="screenshot-container" style="position: fixed; left: 0; top: 0; width: 100vw; height: 100vh">
<div class="video-container" style="position: relative; width: 100%; height: 100%; display: flex; align-items: center; justify-content: center; background: #000000">
<video class="video-element" autoplay muted playsinline style="width: 100vw; height: 100vh; object-fit: contain"></video>
<canvas class="capture-canvas" style="display: none"></canvas>
<button type="button" class="close-button" aria-label="Close" style="position: absolute; top: 10px; right: 0; width: 60px; padding: 1em; z-index: 10">X</button>
<canvas class="overlay-canvas" style="position: absolute"></canvas>
<div><div class="vertical-line" style="position: absolute; left: 50%; top: 0; width: 3px; height: 100%; background: rgba(255, 255, 255, 0.4); display: none"></div></div>
<img class="flip-card-gif" alt="" style="display: none">
<div class="title" style="position: absolute; padding: 10px; border-radius: 5px; background: rgba(23, 52, 73, 0.88); color: #ffffff; font: 700 clamp(1rem, 3vw, 2.5rem)/1.3 sans-serif; text-align: center; max-width: calc(100% - 120px)"></div>
<div class="instruction_and_checkmark_holder" style="position: absolute"><div class="instruction" style="width: max-content; max-width: 90vw; padding: 10px; border-radius: 5px; background: rgba(13, 121, 106, 0.95); color: #ffffff; font: 400 18px/1.3 sans-serif; text-align: center">${FAKE_LAYOUT.OCR.instructionText}</div></div>
</div>
</div>
<script>
    const profile = new URLSearchParams(location.hash.slice(1)).get("profile") === "desktop" ? "desktop" : "mobile"
    const cameraBox = document.querySelector(".video-container")
    const overlay = cameraBox.querySelector(".overlay-canvas")
    cameraBox.querySelector(".title").style.top = profile === "mobile" ? "60px" : "20px"
    const picture = document.createElement("canvas")
    cameraBox.querySelector("video").srcObject = picture.captureStream()
    function drawCamera() {
        const [across, down] = innerHeight > innerWidth ? [720, 1280] : [1280, 720]
        picture.width = across
        picture.height = down
        const paint = picture.getContext("2d")
        const shade = paint.createLinearGradient(0, 0, across, down)
        shade.addColorStop(0, "${from}")
        shade.addColorStop(1, "${to}")
        paint.fillStyle = shade
        paint.fillRect(0, 0, across, down)
        paint.strokeStyle = "${lines}"
        for (let at = 0; at <= Math.max(across, down); at += 80) {
            paint.strokeRect(at, -1, 0, down + 2)
            paint.strokeRect(-1, at, across + 2, 0)
        }
        const fit = Math.min(innerWidth / across, innerHeight / down)
        const cw = Math.floor(Math.min(across * fit, innerWidth) + 1)
        const ch = Math.floor(Math.min(down * fit, innerHeight) + 1)
        overlay.width = cw
        overlay.height = ch
        Object.assign(overlay.style, {
            left: (innerWidth - cw) / 2 + "px",
            top: (innerHeight - ch) / 2 + "px",
            width: cw + "px",
            height: ch + "px",
        })
        const k = profile === "mobile" ? 0.9 : 0.75
        const fw = cw * k
        const fh = Math.min(cw / ${PASSPORT}, ch) * k
        const context = overlay.getContext("2d")
        context.clearRect(0, 0, cw, ch)
        context.fillStyle = "rgba(0, 0, 0, 0.7)"
        context.fillRect(0, 0, cw, ch)
        context.beginPath()
        context.roundRect((cw - fw) / 2, (ch - fh) / 2, fw, fh, 20)
        context.globalCompositeOperation = "destination-out"
        context.fill()
        context.globalCompositeOperation = "source-over"
        context.strokeStyle = "#ffffff"
        context.lineWidth = 3
        context.stroke()
    }
    drawCamera()
    addEventListener("resize", () => setTimeout(drawCamera, 50))
</script>`
}

// A passport's page (ID-3), across by down.
const PASSPORT = 1.42

function fakeScanovatePage(
    service: keyof typeof FAKE_LAYOUT,
    title: string = FAKE_TITLES[service],
    picture: Picture = Picture.Dark
): string {
    const layout = FAKE_LAYOUT[service]
    const html = `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<title>Fake Scanovate ${service}</title>
<style>body > h1, body > button, .title, .instruction { position: relative; z-index: 1 } .title, .instruction { color: #ffffff; text-shadow: 0 1px 2px #000000 }</style>
</head>
<body style="font-family: sans-serif; margin: 16px">
${service === "OCR" ? fakeCamera(picture) : ""}
<h1>Fake Scanovate ${service}</h1>
${
    service === "OCR"
        ? ""
        : `<div class="title" style="position: absolute; ${layout.title}; left: 50%; transform: translateX(-50%); width: max-content; max-width: calc(100% - 120px); font: 700 22px/1.3 sans-serif; text-align: center">${title}</div>
<button type="button" class="close" aria-label="Close" style="position: absolute; top: 20px; right: 20px; width: 32px; height: 32px">X</button>`
}
${service === "OCR" ? "" : `<div class="instruction" style="position: absolute; ${layout.instruction}; left: 50%; transform: translateX(-50%); width: max-content; max-width: calc(100% - 32px); font: 400 16px/1.3 sans-serif; text-align: center">${layout.instructionText}</div>`}
<button type="button" data-message="done">Finish</button>
<button type="button" data-message="hide-iframe">Hide</button>
${FAKE_ERRORS.map((code) => `<button type="button" data-code="${code}">Fail ${code}</button>`).join("\n")}
<script>
    for (const title of document.querySelectorAll(".video-container .title")) title.textContent = ${JSON.stringify(title)}
    const session = "fake-${service}-session"
    // Like Scanovate's pages, this one lays itself out on a resize of its window.
    window.layouts = 0
    window.addEventListener("resize", () => { window.layouts += 1 })
    for (const message of ["js-load-success", "css-load-success", "iframe-loaded", "ui-loaded"]) {
        window.parent.postMessage(message, "*")
    }
    window.parent.postMessage({type: "init", service_session_id: session, message: "init"}, "*")
    for (const button of document.querySelectorAll("button")) {
        button.addEventListener("click", () => {
            const code = button.dataset.code
            if (code !== undefined) {
                window.parent.postMessage({
                    type: "error",
                    service_session_id: session,
                    message: "error",
                    error_code: Number(code),
                    error_message: "fake error",
                    result_path: "/result",
                }, "*")
            } else if (button.dataset.message === "done") {
                window.parent.postMessage({
                    type: "done",
                    service_session_id: session,
                    message: "process completed successfully",
                    result_path: "/result",
                    session_data: {},
                }, "*")
            } else {
                window.parent.postMessage(button.dataset.message, "*")
            }
        })
    }
</script>
</body>
</html>`
    // A blob URL keeps the page's origin, as Scanovate's pages under /biometric/ do.
    return URL.createObjectURL(new Blob([html], {type: "text/html"}))
}

const FAKE_OCR = fakeScanovatePage("OCR")
const FAKE_LIVENESS = fakeScanovatePage("Liveness Plus")
// Tagalog's title is longer than English's.
const FAKE_OCR_TAGALOG = fakeScanovatePage("OCR", "I-scan ang Pasaporte")
const FAKE_OCR_BRIGHT = fakeScanovatePage("OCR", FAKE_TITLES.OCR, Picture.Bright)
// Scanovate's desktop profile (sequent_video.json desktop), chosen by its user agent.
const FAKE_OCR_DESKTOP = `${FAKE_OCR}#profile=desktop`

type Args = {
    locale?: "en" | "es"
    kcContext?: CaptureContext
}

function CaptureStory({locale, kcContext = {}}: Args) {
    return (
        <KcPageStory
            locale={locale}
            kcContext={{
                ...kcContext,
                scanovate: {
                    ocr: {url: FAKE_OCR},
                    liveness: {url: FAKE_LIVENESS},
                    ...kcContext.scanovate,
                },
            }}
        />
    )
}

const meta = {
    title: "Keycloak/Scanovate capture",
    component: CaptureStory,
} satisfies Meta<typeof CaptureStory>

export default meta

type Story = StoryObj<typeof meta>

// Form submissions are kept in the page so the cards stay visible.
const submissions: FormData[] = []
function keepSubmissions() {
    submissions.length = 0
    const keep = (event: SubmitEvent) => {
        event.preventDefault()
        if (event.target instanceof HTMLFormElement) {
            submissions.push(new FormData(event.target, event.submitter))
        }
    }
    document.addEventListener("submit", keep, true)
    return () => document.removeEventListener("submit", keep, true)
}

// The form that moves a finished capture on: the action, and which camera the
// document scan used, for Keycloak's log. With no camera chosen on the device
// and none set by the realm the scan asks for the back one, and the page can't
// see the camera it opened, so no label or detail of the device is sent. Then
// the device as this browser tells it, what the checks of its settings found
// (nothing, on a desktop), and the camera the face check's page showed: here
// a canvas stream, which Chrome names at random.
const captured = () => [
    ["action", "capture"],
    ["camera_requested", "back"],
    ["camera_facing", "unknown"],
    ["camera_label", ""],
    ["camera_zoom", "false"],
    ["camera_detail", ""],
    ["device_ua", userAgentClass()],
    ["device_touch", String(navigator.maxTouchPoints)],
    ["device_ipad", "false"],
    ["device_orientation", orientationOf()],
    ["device_desktop_site", "no"],
    ["device_ipad_browser", "no"],
    ["face_camera_label", expect.any(String)],
    ["face_camera_detail", "1280x720"],
]

// Starts as a device where no camera was chosen for the document scan.
function noDocumentCameraChosen() {
    localStorage.removeItem(CameraChoice.Document)
}

async function scanovateFrame(canvasElement: HTMLElement, url: string) {
    let frame: HTMLIFrameElement | null = null
    await waitFor(
        () => {
            frame = canvasElement.querySelector<HTMLIFrameElement>(".scanovate-frame iframe")
            // The page it shows: one frame goes from the document scan to the face check.
            expect(frame?.contentWindow?.location.href).toBe(url)
            expect(frame?.contentDocument?.querySelector("button")).not.toBeNull()
        },
        {timeout: 5000}
    )
    return frame as unknown as HTMLIFrameElement
}

/** Presses a button of the fake Scanovate page, which posts its message to the page. */
async function press(canvasElement: HTMLElement, url: string, name: string) {
    const frame = await scanovateFrame(canvasElement, url)
    const button = within(frame.contentDocument!.body).getByRole("button", {name})
    button.click()
    return frame
}

/**
 * The switch is in the window, with nothing over it: neither the camera page
 * nor the mark of whose page it is.
 */
async function expectSwitchInReach(button: HTMLElement) {
    await waitFor(() => {
        const box = button.getBoundingClientRect()
        expect(box.width).toBeGreaterThanOrEqual(44)
        expect(box.height).toBeGreaterThanOrEqual(44)
        expect(box.left).toBeGreaterThanOrEqual(0)
        expect(box.top).toBeGreaterThanOrEqual(0)
        expect(box.right).toBeLessThanOrEqual(window.innerWidth)
        expect(box.bottom).toBeLessThanOrEqual(window.innerHeight)
        const onTop = document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2)
        expect(button.contains(onTop)).toBe(true)
    })
}

/** The window of a device held one way: a turn gives it the other shape. */
function held(width: number, height: number) {
    const name = `held-${width}x${height}`
    return {
        globals: {viewport: {value: name, isRotated: false}},
        parameters: {
            viewport: {
                options: {
                    [name]: {
                        name: `${width} × ${height}`,
                        styles: {width: `${width}px`, height: `${height}px`},
                    },
                },
            },
        },
    }
}

async function heading(canvasElement: HTMLElement, name: string) {
    return within(canvasElement).findByRole("heading", {level: 1, name}, {timeout: 5000})
}

/** Where a part of the page in `frame` is drawn in the window. */
function inWindow(frame: HTMLIFrameElement, selector: string): DOMRect {
    const offset = frame.getBoundingClientRect()
    const box = frame.contentDocument!.querySelector(selector)!.getBoundingClientRect()
    return new DOMRect(box.left + offset.left, box.top + offset.top, box.width, box.height)
}

/**
 * Where the frame the document goes in is drawn in the page in `frame`: the
 * white line round the hole Scanovate cuts in its overlay canvas, read along
 * the canvas's middle row and column. In the window if `inWindow`.
 */
function drawnFrame(frame: HTMLIFrameElement, inWindow = false): DOMRect {
    const canvas = frame.contentDocument!.querySelector<HTMLCanvasElement>(".overlay-canvas")!
    const context = canvas.getContext("2d")!
    const ends = (data: Uint8ClampedArray) => {
        const white: number[] = []
        for (let at = 0; at < data.length / 4; at++) {
            if (data[at * 4 + 3] > 200 && data[at * 4] > 200) white.push(at)
        }
        expect(white.length, "the frame drawn").toBeGreaterThan(1)
        return [white[0], white[white.length - 1] + 1]
    }
    const [left, right] = ends(
        context.getImageData(0, Math.floor(canvas.height / 2), canvas.width, 1).data
    )
    const [top, bottom] = ends(
        context.getImageData(Math.floor(canvas.width / 2), 0, 1, canvas.height).data
    )
    const rect = canvas.getBoundingClientRect()
    const offset = inWindow ? frame.getBoundingClientRect() : new DOMRect()
    const x = (at: number) => offset.left + rect.left + (at / canvas.width) * rect.width
    const y = (at: number) => offset.top + rect.top + (at / canvas.height) * rect.height
    return new DOMRect(
        Math.min(x(left), x(right)),
        y(top),
        Math.abs(x(right) - x(left)),
        y(bottom) - y(top)
    )
}

/** Whether the camera's box in the page in `frame` covers that page's window. */
function cameraCovers(frame: HTMLIFrameElement): boolean {
    const shown = frame.contentDocument!
    const box = shown.querySelector(".video-container")!.getBoundingClientRect()
    const view = shown.documentElement
    return (
        box.left <= 0.5 &&
        box.top <= 0.5 &&
        box.right >= view.clientWidth - 0.5 &&
        box.bottom >= view.clientHeight - 0.5
    )
}

/**
 * The document scan's frame covers the window, but for a note's strip under
 * it. Scanovate's title and close button are across its top, with the mark at
 * the top left and the switch (when there is one) beside the close button:
 * both above the frame the document goes in, and on a phone above the title
 * too. A note (when there is one) is under the camera, which reaches down to
 * it, or over the camera under the frame when the window is low. All in the
 * window and clear of Scanovate's text and of each other.
 */
async function expectFrameClearOfOverlays(canvasElement: HTMLElement, knownConflict = false) {
    await waitFor(() => {
        const document = canvasElement.ownerDocument
        const frame = document.querySelector<HTMLIFrameElement>(".scanovate-window iframe")!
        const view = frame.getBoundingClientRect()
        expect([view.left, view.top, view.width]).toEqual([0, 0, window.innerWidth])
        const card = drawnFrame(frame, true)
        const theirs = [".title", ".close-button"].map((selector) => inWindow(frame, selector))
        const [title] = theirs
        const phone = Math.min(window.innerWidth, window.innerHeight) < TABLET
        const mark = document.querySelector(".auth-fullscreen-brand")
        const cameraSwitch = document.querySelector(".scanovate-camera-switch")
        const note = document.querySelector(".scanovate-window-note")
        const laidOver = [mark, cameraSwitch, note].filter(
            (element): element is Element => element !== null
        )
        for (const element of laidOver) {
            const ours = element.getBoundingClientRect()
            const name = element.className
            expect(ours.bottom, `${name} in the window`).toBeLessThanOrEqual(window.innerHeight)
            expect(ours.left, `${name} in the window`).toBeGreaterThanOrEqual(0)
            expect(ours.right, `${name} in the window`).toBeLessThanOrEqual(window.innerWidth)
            if (!knownConflict) {
                expect(overlaps(ours, card), `${name} clear of the frame`).toBe(false)
                for (const text of theirs) {
                    expect(overlaps(ours, text), `${name} clear of Scanovate's text`).toBe(false)
                }
            }
            for (const other of laidOver) {
                if (other === element) continue
                expect(overlaps(ours, other.getBoundingClientRect()), `${name} clear`).toBe(false)
            }
        }
        for (const [name, element] of [
            ["the mark", mark],
            ["the switch", cameraSwitch],
        ] as const) {
            if (element === null) continue
            const shown = element.getBoundingClientRect()
            if (!knownConflict) {
                expect(shown.bottom, `${name} above the frame`).toBeLessThanOrEqual(card.top)
            }
            expect(shown.top, `${name} in the window`).toBeGreaterThanOrEqual(0)
            if (phone) {
                expect(shown.bottom, `${name} above Scanovate's title`).toBeLessThanOrEqual(
                    title.top
                )
            }
        }
        if (note === null) {
            expect(view.height).toBe(window.innerHeight)
        } else if (window.innerHeight > 500) {
            const strip = note.getBoundingClientRect()
            expect(strip.top, "the note under the camera").toBeGreaterThanOrEqual(view.bottom)
            expect(strip.top - view.bottom, "the camera down to the note").toBeCloseTo(
                parseFloat(window.getComputedStyle(note).marginTop),
                0
            )
        } else {
            expect(view.height).toBe(window.innerHeight)
            expect(
                note.getBoundingClientRect().top,
                "the note under the frame"
            ).toBeGreaterThanOrEqual(card.bottom)
        }
    })
}

/**
 * The camera of Scanovate's page grows as far as the frame the document goes
 * in keeps clear of the window's top and of what is laid over the camera,
 * the frame with it: it marks the same part of the camera's picture as
 * Scanovate drew it, so the document is taken as many pixels big. The frame
 * is whole in the window, with the tip in it. A camera that covers the window
 * is never moved in from its edges, so there the frame stays where Scanovate
 * draws it, which may be under its own title.
 */
async function expectCameraAsFarAsTheFrameAllows(frame: HTMLIFrameElement, knownConflict = false) {
    await waitFor(() => {
        const shown = frame.contentDocument!
        const canvas = shown.querySelector<HTMLCanvasElement>(".overlay-canvas")!
        const video = shown.querySelector("video")!.getBoundingClientRect()
        const drawn = drawnFrame(frame)
        const view = shown.documentElement
        // The video is laid out as wide as the window, the canvas a canvas pixel to a CSS pixel.
        const laid = drawn.width / (canvas.getBoundingClientRect().width / canvas.width)
        expect(drawn.width / video.width).toBeCloseTo(laid / view.clientWidth, 2)
        expect(drawn.left).toBeGreaterThanOrEqual(0)
        expect(drawn.top).toBeGreaterThanOrEqual(0)
        expect(drawn.right).toBeLessThanOrEqual(view.clientWidth)
        expect(drawn.bottom).toBeLessThanOrEqual(view.clientHeight)
        expect(contains(drawn, shown.querySelector(".instruction")!.getBoundingClientRect())).toBe(
            true
        )
        // Not of its title: in a window held sideways Scanovate draws the
        // frame under its own title (at 1366 x 768 the frame's top is 38 px
        // down, the title's 60 px), and a camera that covers the window is
        // not moved off it.
        if (knownConflict) return
        const close = shown.querySelector(".close-button")!.getBoundingClientRect()
        expect(overlaps(drawn, close), "the document's frame clear of .close-button").toBe(false)
    })
}

function contains(outer: DOMRect, inner: DOMRect) {
    return (
        inner.left >= outer.left &&
        inner.top >= outer.top &&
        inner.right <= outer.right &&
        inner.bottom <= outer.bottom
    )
}

/**
 * Every camera step covers the whole window, so that the camera is what the
 * voter sees from the start and the steps don't change layout between them.
 * ID R&D's face capture also needs it: it takes a frame much smaller than the
 * window for open DevTools and refuses to start.
 */
async function expectFillsWindow(canvasElement: HTMLElement, selector: string) {
    await waitFor(() => {
        const element = canvasElement.querySelector(selector)
        expect(element).not.toBeNull()
        const box = element!.getBoundingClientRect()
        expect([box.left, box.top, box.width, box.height]).toEqual([
            0,
            0,
            window.innerWidth,
            window.innerHeight,
        ])
    })
}

export const DocumentStep: Story = {
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(await heading(canvasElement, "Scan your ID")).toBeInTheDocument()
        await expect(
            canvas.getByText(
                "Follow the instructions on the screen to scan your Driver’s License. Then we will check your face."
            )
        ).toBeInTheDocument()
        await expect(canvas.queryByText(/more time/)).not.toBeInTheDocument()
        const frame = await scanovateFrame(canvasElement, FAKE_OCR)
        await expectFillsWindow(canvasElement, ".scanovate-window")
        await expectFrameClearOfOverlays(canvasElement)
        // The theme's logo alone, in its chip at the top left.
        const mark = canvasElement.ownerDocument.querySelector(".auth-fullscreen-brand")!
        await waitFor(() => {
            const chip = mark.querySelector("img")!.getBoundingClientRect()
            expect([chip.left, chip.top, chip.height]).toEqual([16, 8, 48])
            const text = mark.querySelector(".auth-fullscreen-brand-context")!
            expect(getComputedStyle(text).display).toBe("none")
        })
        // Nothing of the card is left around the camera.
        await expect(canvasElement.querySelector(".auth-card")).toBeNull()
        await expect(frame).toHaveAttribute("allow", "camera *; microphone *")
        await expect(frame).toHaveAccessibleName("ID scan")
        await waitFor(() => expect(frame.ownerDocument.activeElement).toBe(frame))
    },
}

/**
 * A device with two cameras offers the other one for the document scan:
 * Scanovate's page opens the rear camera by itself, which is the wrong side
 * on a tablet standing in front of the voter. The choice opens Scanovate's
 * page again, told which camera to open, and stays on the device.
 */
export const DocumentStepOtherCamera: Story = {
    beforeEach: () => {
        const CHOICE = "sequent.scanovate.documentCamera"
        window.localStorage.removeItem(CHOICE)
        const devices = navigator.mediaDevices
        const listed = devices.enumerateDevices
        devices.enumerateDevices = async () =>
            [{kind: "videoinput"}, {kind: "audioinput"}, {kind: "videoinput"}] as MediaDeviceInfo[]
        return () => {
            devices.enumerateDevices = listed
            window.localStorage.removeItem(CHOICE)
        }
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        const opensCamera = (frame: HTMLIFrameElement) =>
            String(frame.contentWindow!.navigator.mediaDevices.getUserMedia)
        const rear = await scanovateFrame(canvasElement, FAKE_OCR)
        const toFront = await canvas.findByRole("button", {name: "Use the front camera"})
        // The rear camera is the page's own choice: its camera access is untouched.
        await expect(opensCamera(rear)).toContain("[native code]")

        const rearPage = rear.contentDocument
        await userEvent.click(toFront)
        await expect(await canvas.findByRole("button", {name: "Use the rear camera"})).toBeVisible()
        // The page opens again in the same frame: Safari keeps the voter's
        // answer about the camera for the frame, and a new frame asks again.
        await waitFor(() => expect(rear.contentDocument).not.toBe(rearPage))
        const front = await scanovateFrame(canvasElement, FAKE_OCR)
        await expect(front).toBe(rear)
        await waitFor(() => expect(opensCamera(front)).not.toContain("[native code]"))
        // The switch is the one of the photo holding the ID, in the same place.
        await expect(toFront).toHaveClass("scanovate-camera-switch")
        await expect(window.localStorage.getItem("sequent.scanovate.documentCamera")).toBe("front")

        const frontPage = front.contentDocument
        await userEvent.click(canvas.getByRole("button", {name: "Use the rear camera"}))
        await canvas.findByRole("button", {name: "Use the front camera"})
        await waitFor(() => expect(front.contentDocument).not.toBe(frontPage))
        const rearAgain = await scanovateFrame(canvasElement, FAKE_OCR)
        await expect(rearAgain).toBe(rear)
        await expect(opensCamera(rearAgain)).toContain("[native code]")
        await expect(window.localStorage.getItem("sequent.scanovate.documentCamera")).toBe("rear")
    },
}

/**
 * Safari shows every camera only to the frame that was allowed one, which is
 * Scanovate's page: the page itself is shown a single camera, and still
 * offers the other one.
 */
export const DocumentStepCamerasOfTheFrame: Story = {
    beforeEach: () => {
        const devices = navigator.mediaDevices
        const listed = devices.enumerateDevices
        devices.enumerateDevices = async () => [{kind: "videoinput"}] as MediaDeviceInfo[]
        return () => {
            devices.enumerateDevices = listed
        }
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        const frame = await scanovateFrame(canvasElement, FAKE_OCR)
        await expect(canvas.queryByRole("button", {name: "Use the front camera"})).toBeNull()
        frame.contentWindow!.navigator.mediaDevices.enumerateDevices = async () =>
            [{kind: "videoinput"}, {kind: "videoinput"}] as MediaDeviceInfo[]
        await expect(
            await canvas.findByRole("button", {name: "Use the front camera"}, {timeout: 5000})
        ).toBeVisible()
    },
}

/**
 * The switch stays in reach however the device is held: a turn changes the
 * window's shape, and with it where the mark of whose page it is goes, and
 * the switch is never under it nor out of the window.
 */
function documentSwitchHeld(width: number, height: number): Story {
    return {
        ...held(width, height),
        beforeEach: DocumentStepOtherCamera.beforeEach,
        play: async ({canvasElement}) => {
            await expect([window.innerWidth, window.innerHeight]).toEqual([width, height])
            await scanovateFrame(canvasElement, FAKE_OCR)
            await expectSwitchInReach(
                await within(canvasElement).findByRole("button", {name: "Use the front camera"})
            )
        },
    }
}
export const DocumentStepSwitchTabletLandscape = documentSwitchHeld(1180, 820)
export const DocumentStepSwitchTabletPortrait = documentSwitchHeld(820, 1180)
export const DocumentStepSwitchPhoneLandscape = documentSwitchHeld(844, 390)
export const DocumentStepSwitchPhonePortrait = documentSwitchHeld(390, 844)

/**
 * A Samsung Tab S12 Ultra kiosk held sideways, full-screen (meta#15888), in
 * Scanovate's mobile profile and its desktop one: the camera covers the
 * window, with no band above it, and the frame the document goes in is
 * where Scanovate draws it, whole, in the middle across.
 */
function documentKioskTablet(url: string): Story {
    const [width, height] = [1480, 924]
    return {
        ...held(width, height),
        args: {kcContext: {scanovate: {ocr: {url}}}},
        beforeEach: DocumentStepOtherCamera.beforeEach,
        play: async ({canvasElement}) => {
            await expect([window.innerWidth, window.innerHeight]).toEqual([width, height])
            const frame = await scanovateFrame(canvasElement, url)
            await expectFillsWindow(canvasElement, ".scanovate-window")
            await waitFor(() => {
                expect(cameraCovers(frame)).toBe(true)
                const drawn = drawnFrame(frame, true)
                expect(Math.abs(drawn.left + drawn.width / 2 - width / 2)).toBeLessThanOrEqual(1.5)
                expect(drawn.top).toBeGreaterThanOrEqual(0)
                expect(drawn.bottom).toBeLessThanOrEqual(height)
            })
            await expectFrameClearOfOverlays(canvasElement)
            await expectCameraAsFarAsTheFrameAllows(frame)
        },
    }
}
export const DocumentStepKioskTabletLandscape = documentKioskTablet(FAKE_OCR)
export const DocumentStepKioskTabletLandscapeDesktop = documentKioskTablet(FAKE_OCR_DESKTOP)

/**
 * Scanovate's document page fits its camera to the window right after a
 * resize, before a turned tablet's camera has its new shape: it is asked to
 * lay itself out again once the turn has settled. The face check's page is
 * left to itself.
 */
export const DocumentStepLaidOutAfterTurn: Story = {
    play: async ({canvasElement}) => {
        const layouts = (frame: HTMLIFrameElement) =>
            (frame.contentWindow as Window & {layouts: number}).layouts
        const scan = await scanovateFrame(canvasElement, FAKE_OCR)
        // The window may have been given its size just now: count from here.
        const before = layouts(scan)
        window.dispatchEvent(new Event("orientationchange"))
        await waitFor(() => expect(layouts(scan)).toBe(before + 2), {timeout: 3000})

        await press(canvasElement, FAKE_OCR, "Finish")
        const face = await scanovateFrame(canvasElement, FAKE_LIVENESS)
        const faceBefore = layouts(face)
        window.dispatchEvent(new Event("orientationchange"))
        await new Promise((resolve) => setTimeout(resolve, 1300))
        await expect(layouts(face)).toBe(faceBefore)
    },
}

export const DocumentStepAfterRetry: Story = {
    args: {
        kcContext: {
            message: {
                type: "error",
                summary: "We couldn’t use the photos or the video. Please take them again.",
            },
            scanovate: {attemptsLeft: 2},
        },
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await heading(canvasElement, "Scan your ID")
        await expect(canvas.getByRole("alert")).toHaveTextContent(
            "We couldn’t use the photos or the video."
        )
        await expect(canvas.getByText("You can try 2 more times.")).toBeVisible()
    },
}

export const DocumentStepGenericDocument: Story = {
    args: {kcContext: {scanovate: {documentType: "default"}}},
    play: async ({canvasElement}) => {
        await heading(canvasElement, "Scan your ID")
        await expect(within(canvasElement).getByText(/to scan your ID\./)).toBeVisible()
    },
}

export const DocumentStepSpanish: Story = {
    args: {locale: "es"},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(await heading(canvasElement, "Escanee su documento")).toBeInTheDocument()
        await expect(canvas.getByText(/para escanear su permiso de conducir/)).toBeInTheDocument()
    },
}

export const WithStepBack: Story = {
    args: {kcContext: {stepBack: true}},
    beforeEach: keepSubmissions,
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        // The camera covers the window: closing it gives the way back.
        await press(canvasElement, FAKE_OCR, `Fail ${ScanovateErrorCode.UserPressedClose}`)
        await heading(canvasElement, "The scan was closed")
        await userEvent.click(canvas.getByRole("button", {name: "Back"}))
        await waitFor(() => expect(submissions).toHaveLength(1))
        await expect(submissions[0].get("back")).toBe("true")
    },
}

/** The OCR page finished: the Liveness Plus page takes its place. */
export const FaceStep: Story = {
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await heading(canvasElement, "Scan your ID")
        await press(canvasElement, FAKE_OCR, "Finish")
        await expect(await heading(canvasElement, "Check your face")).toBeInTheDocument()
        await expect(
            canvas.getByText(
                "Your ID is scanned. Follow the instructions on the screen so we can confirm it is you in front of the camera."
            )
        ).toBeInTheDocument()
        const frame = await scanovateFrame(canvasElement, FAKE_LIVENESS)
        await expect(frame).toHaveAccessibleName("Face check")
        await expectFillsWindow(canvasElement, ".scanovate-window")
        await expectFillsWindow(canvasElement, ".scanovate-window iframe")
        // Nothing of ours over Liveness Plus's text, which takes the whole window.
        await expect(
            canvasElement.ownerDocument.querySelector(".auth-fullscreen-brand")
        ).not.toBeVisible()
        await expect(canvasElement.ownerDocument.querySelector(".scanovate-window-note")).toBeNull()
    },
}

/**
 * The face check opens in the frame of the document scan. Safari remembers
 * that the voter allowed the camera for the frame that asked: a new frame
 * for each step asks the voter again at each step.
 */
export const FaceStepInTheSameFrame: Story = {
    play: async ({canvasElement}) => {
        const scan = await scanovateFrame(canvasElement, FAKE_OCR)
        const entries = window.history.length
        const finish = within(scan.contentDocument!.body).getByRole("button", {name: "Finish"})
        // A page that says twice that it finished moves one step on, not two.
        finish.click()
        finish.click()
        const face = await scanovateFrame(canvasElement, FAKE_LIVENESS)
        await expect(face).toBe(scan)
        await expect(await heading(canvasElement, "Check your face")).toBeInTheDocument()
        // The browser's Back still leaves the page: the frame added no step to go back to.
        await expect(window.history.length).toBe(entries)
        // The face check's own camera access is as the browser gives it.
        await expect(String(face.contentWindow!.navigator.mediaDevices.getUserMedia)).toContain(
            "[native code]"
        )
    },
}

// An iPad in Chrome with Request Desktop Site on, where the face check works:
// Desktop Safari's user agent with CriOS added, touch, and WebKit's `standalone`.
const IPAD_CHROME_DESKTOP = {
    userAgent:
        "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) CriOS/131 Version/18.2 Safari/605.1.15",
    platform: "MacIntel",
    maxTouchPoints: 5,
    standalone: false,
}

// An iPad in Safari, which shows itself as a Mac with touch.
const IPAD_SAFARI = {
    userAgent:
        "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.2 Safari/605.1.15",
    platform: "MacIntel",
    maxTouchPoints: 5,
    standalone: false,
}

// An iPad in Chrome without Request Desktop Site: an iPad's user agent with CriOS.
const IPAD_CHROME = {
    userAgent:
        "Mozilla/5.0 (iPad; CPU OS 18_2 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) CriOS/131.0.6778.73 Mobile/15E148 Safari/604.1",
    platform: "iPad",
    maxTouchPoints: 5,
    standalone: false,
}

/** The page sees the browser as `shown` until the story ends. */
function seenAs(shown: Record<string, unknown>) {
    for (const [name, value] of Object.entries(shown)) {
        Object.defineProperty(navigator, name, {configurable: true, get: () => value})
    }
    return () => {
        for (const name of Object.keys(shown)) Reflect.deleteProperty(navigator, name)
    }
}

/**
 * On an iPad, the face check carries a tip about Center Stage; the voter can
 * tap its close button, which nothing covers or lets taps through.
 */
export const FaceStepCenterStageTip: Story = {
    beforeEach: () => seenAs(IPAD_CHROME_DESKTOP),
    play: async ({canvasElement}) => {
        // Chrome with Request Desktop Site on is asked nothing.
        await heading(canvasElement, "Scan your ID")
        await press(canvasElement, FAKE_OCR, "Finish")
        await heading(canvasElement, "Check your face")
        const page = within(canvasElement.ownerDocument.body)
        const tip = await page.findByTestId("center-stage-tip")
        await expect(tip).toHaveTextContent("turn off Center Stage in Control Center")
        await expect(tip).not.toHaveTextContent("Chrome")
        await expect(tip).not.toHaveTextContent("Request Desktop Site")
        const close = within(tip).getByRole("button", {name: "Close tip"})
        await waitFor(() => {
            const box = close.getBoundingClientRect()
            const onTop = document.elementFromPoint(
                box.left + box.width / 2,
                box.top + box.height / 2
            )
            expect(close.contains(onTop)).toBe(true)
        })
        await userEvent.click(close)
        await waitFor(() => expect(page.queryByTestId("center-stage-tip")).toBeNull())
    },
}

/** iPadOS Safari goes straight to the scan and the face check: no card, no word of Chrome. */
export const IPadSafariStraightToTheFaceCheck: Story = {
    beforeEach: () => seenAs(IPAD_SAFARI),
    play: async ({canvasElement}) => {
        const body = canvasElement.ownerDocument.body
        await heading(canvasElement, "Scan your ID")
        await expect(body).not.toHaveTextContent("Chrome")
        await press(canvasElement, FAKE_OCR, "Finish")
        await heading(canvasElement, "Check your face")
        const tip = await within(body).findByTestId("center-stage-tip")
        await expect(tip).toHaveTextContent("turn off Center Stage in Control Center")
        await expect(body).not.toHaveTextContent("Chrome")
        await expect(body).not.toHaveTextContent("Request Desktop Site")
    },
}

/**
 * Chrome on an iPad without Request Desktop Site is asked to turn it on before
 * any camera opens. Check again starts over with what the browser now sends,
 * using no attempt.
 */
export const IPadChromeAskedForDesktopSite: Story = {
    beforeEach: () => {
        const seen = seenAs(IPAD_CHROME)
        const kept = keepSubmissions()
        return () => {
            kept()
            seen()
        }
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await heading(canvasElement, "Turn on Request Desktop Site in Chrome")
        await expect(
            canvas.getByText("For the face check, Chrome on iPad needs Request Desktop Site on.")
        ).toBeVisible()
        const steps = canvas.getAllByRole("listitem").map((step) => step.textContent)
        await expect(steps).toEqual([
            "Tap ⋯ at the top right and choose Request Desktop Site.",
            "Then tap Check again.",
        ])
        await expect(canvasElement).not.toHaveTextContent("Safari")
        await expect(canvasElement.textContent).not.toMatch(/\bopen\b|start again/i)
        await expect(canvasElement.querySelector(".scanovate-frame iframe")).toBeNull()

        await userEvent.click(canvas.getByRole("button", {name: "Check again"}))
        await waitFor(() => expect(submissions).toHaveLength(1))
        const sent = Object.fromEntries(submissions[0].entries())
        await expect(sent.action).toBe("retry")
        await expect(sent.device_ipad).toBe("true")
        await expect(sent.device_ipad_browser).toBe("found")
    },
}

/**
 * Chrome without Request Desktop Site can go on anyway, to the scan and the
 * face check, whose tip then also says how to turn it on.
 */
export const IPadChromeContinuedFaceStepTip: Story = {
    beforeEach: () => seenAs(IPAD_CHROME),
    play: async ({canvasElement}) => {
        await heading(canvasElement, "Turn on Request Desktop Site in Chrome")
        await userEvent.click(within(canvasElement).getByRole("button", {name: "Continue anyway"}))
        await heading(canvasElement, "Scan your ID")
        await press(canvasElement, FAKE_OCR, "Finish")
        await heading(canvasElement, "Check your face")
        const tip = await within(canvasElement.ownerDocument.body).findByTestId("center-stage-tip")
        await expect(tip).toHaveTextContent("turn off Center Stage in Control Center")
        await expect(tip).toHaveTextContent(
            "If the face check fails, turn on Request Desktop Site in Chrome (⋯ menu)."
        )
    },
}

/** Both pages finished: the page only moves the flow on, Keycloak has the results. */
export const Checking: Story = {
    beforeEach: () => {
        noDocumentCameraChosen()
        return keepSubmissions()
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await press(canvasElement, FAKE_OCR, "Finish")
        await heading(canvasElement, "Check your face")
        await press(canvasElement, FAKE_LIVENESS, "Finish")
        await expect(await heading(canvasElement, "Checking your identity")).toBeVisible()
        await expect(canvas.getByText("ID scan and face check finished")).toBeVisible()
        await expect(canvas.getByText("Checking your ID and your face")).toBeVisible()
        await waitFor(() => expect(submissions).toHaveLength(1))
        await expect([...submissions[0].entries()]).toEqual(captured())
    },
}

/** Only the embedded page that is showing moves the capture on. */
export const IgnoresOtherMessages: Story = {
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await heading(canvasElement, "Scan your ID")
        window.postMessage(
            {type: "done", service_session_id: "forged", message: "process completed"},
            "*"
        )
        await press(canvasElement, FAKE_OCR, "Hide")
        await new Promise((resolve) => setTimeout(resolve, 300))
        await expect(canvas.getByRole("heading", {level: 1})).toHaveTextContent("Scan your ID")
    },
}

export const CameraProblem: Story = {
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        const first = await press(
            canvasElement,
            FAKE_OCR,
            `Fail ${ScanovateErrorCode.CameraPermissionBlocked}`
        )
        await expect(await heading(canvasElement, "We couldn’t use your camera")).toBeVisible()
        await expect(canvas.getByText(/Allow camera access for this site/)).toBeVisible()
        await userEvent.click(canvas.getByRole("button", {name: "Try again"}))
        await heading(canvasElement, "Scan your ID")
        const again = await scanovateFrame(canvasElement, FAKE_OCR)
        await expect(again).not.toBe(first)
    },
}

/** Closing the Liveness Plus page offers to open it again, on the same step. */
export const ClosedOnFaceStep: Story = {
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await press(canvasElement, FAKE_OCR, "Finish")
        await heading(canvasElement, "Check your face")
        await press(canvasElement, FAKE_LIVENESS, `Fail ${ScanovateErrorCode.UserPressedClose}`)
        await expect(await heading(canvasElement, "The scan was closed")).toBeVisible()
        await userEvent.click(canvas.getByRole("button", {name: "Try again"}))
        await expect(await heading(canvasElement, "Check your face")).toBeVisible()
        await scanovateFrame(canvasElement, FAKE_LIVENESS)
    },
}

export const SessionExpired: Story = {
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await press(canvasElement, FAKE_OCR, `Fail ${ScanovateErrorCode.SessionExpired}`)
        await expect(await heading(canvasElement, "The scan timed out")).toBeVisible()
        await expect(canvas.getByRole("button", {name: "Try again"})).toBeVisible()
        await expect(canvas.getByRole("button", {name: "Start over"})).toBeVisible()
    },
}

export const GenericProblem: Story = {
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await press(canvasElement, FAKE_OCR, `Fail ${ScanovateErrorCode.ServerError}`)
        await expect(await heading(canvasElement, "The scan didn’t finish")).toBeVisible()
        await expect(
            canvas.getByText("Check your internet connection and try again.")
        ).toBeVisible()
    },
}

/** An invalid token can only be replaced by Keycloak: start over, without using an attempt. */
export const InvalidToken: Story = {
    beforeEach: keepSubmissions,
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await press(canvasElement, FAKE_OCR, `Fail ${ScanovateErrorCode.InvalidToken}`)
        await expect(await heading(canvasElement, "Start the verification again")).toBeVisible()
        await expect(canvas.queryByRole("button", {name: "Try again"})).not.toBeInTheDocument()
        await userEvent.click(canvas.getByRole("button", {name: "Start over"}))
        await waitFor(() => expect(submissions).toHaveLength(1))
        await expect([...submissions[0].entries()]).toEqual([["action", "retry"]])
    },
}

/** A voter stuck in a Scanovate page closes it, and can ask for new tokens. */
export const StartOverDuringStep: Story = {
    beforeEach: keepSubmissions,
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await press(canvasElement, FAKE_OCR, `Fail ${ScanovateErrorCode.UserPressedClose}`)
        await heading(canvasElement, "The scan was closed")
        await userEvent.click(canvas.getByRole("button", {name: "Start over"}))
        await waitFor(() => expect(submissions).toHaveLength(1))
        await expect([...submissions[0].entries()]).toEqual([["action", "retry"]])
    },
}

// The holding photo: Keycloak's page takes it with its own camera and uploads
// it with the page's one-time token before submitting the capture.
const HOLDING = {
    url: "/realms/r/identity-verification/capture/holding",
    token: "page-token",
    seconds: 1,
}
const withHolding = {scanovate: {holding: HOLDING}}

/**
 * Cameras that film a test card, still unless `moving`, and the uploads the
 * page makes. Each camera paints its own background, so a photo tells which
 * camera took it; like a phone, a second camera won't open while one is live.
 * `capabilities` lists each camera's side, as Chrome does; without it only
 * the open camera tells its side, as iOS Safari does.
 */
type FakeCamera = {
    deviceId: string
    facing?: "user" | "environment"
    color: string
    fails?: boolean
    // How long it takes to open, as a phone's camera can.
    delayMs?: number
}
const FRONT_CAMERA: FakeCamera = {deviceId: "front", facing: "user", color: "#0d796a"}
const BACK_CAMERA: FakeCamera = {deviceId: "back", facing: "environment", color: "#1f3a93"}
type Uploads = {url: string; init: RequestInit}[]
const uploads: Uploads = []
// Every camera stream the page opened, to check none is left on.
const openedStreams: MediaStream[] = []
// Whether the voter moves: a test that switches cameras keeps moving, so that
// no photo is taken before it holds still.
const motion = {moving: false}
// The cameras plugged in, which a test can change.
const rig: {cameras: FakeCamera[]} = {cameras: []}
function fakeCameraAndUploads(
    status = 200,
    camera = true,
    moving = false,
    cameras: FakeCamera[] = [FRONT_CAMERA],
    capabilities = true
) {
    // Each story starts as a device where no camera was chosen for the holding photo.
    localStorage.removeItem(CameraChoice.Holding)
    uploads.length = 0
    openedStreams.length = 0
    motion.moving = moving
    rig.cameras = [...cameras]
    const devices = navigator.mediaDevices
    const realGetUserMedia = devices.getUserMedia
    const realEnumerateDevices = devices.enumerateDevices
    const realFetch = window.fetch
    const timers: ReturnType<typeof setInterval>[] = []
    const live = () =>
        openedStreams.filter((stream) =>
            stream.getTracks().some((track) => track.readyState === "live")
        )
    const film = (filmed: FakeCamera) => {
        const canvas = document.createElement("canvas")
        canvas.width = 640
        canvas.height = 480
        const paint = canvas.getContext("2d")!
        let tick = 0
        // Repainted all the time, as a camera delivers frames; only `moving` changes them.
        timers.push(
            setInterval(() => {
                tick++
                const x = motion.moving ? (tick * 97) % 460 : 380
                paint.fillStyle = filmed.color
                paint.fillRect(0, 0, canvas.width, canvas.height)
                paint.fillStyle = "#ffffff"
                paint.fillRect(x, 160, 180, 240)
            }, 50)
        )
        const stream = canvas.captureStream(20)
        const [track] = stream.getVideoTracks()
        const settings = track.getSettings()
        track.getSettings = () => ({
            ...settings,
            deviceId: filmed.deviceId,
            ...(filmed.facing === undefined ? {} : {facingMode: filmed.facing}),
        })
        return stream
    }
    devices.getUserMedia = async (constraints) => {
        if (!camera) throw new DOMException("Permission denied", "NotAllowedError")
        if (live().length > 0) {
            throw new DOMException("Could not start video source", "NotReadableError")
        }
        const video = (constraints?.video ?? {}) as MediaTrackConstraints
        const id = (video.deviceId as ConstrainDOMStringParameters | undefined)?.exact
        const facing = video.facingMode as ConstrainDOMStringParameters | undefined
        const side = facing?.exact ?? facing?.ideal
        const chosen =
            id !== undefined
                ? rig.cameras.find((c) => c.deviceId === id)
                : (rig.cameras.find((c) => c.facing === side) ??
                  (facing?.exact === undefined ? rig.cameras[0] : undefined))
        if (chosen === undefined) throw new DOMException("No camera", "OverconstrainedError")
        if (chosen.fails) throw new DOMException("Could not start", "NotReadableError")
        if (chosen.delayMs !== undefined) {
            await new Promise((resolve) => setTimeout(resolve, chosen.delayMs))
        }
        const stream = film(chosen)
        openedStreams.push(stream)
        return stream
    }
    devices.enumerateDevices = async () =>
        rig.cameras.map(
            (c) =>
                ({
                    kind: "videoinput",
                    deviceId: c.deviceId,
                    groupId: "",
                    label: "",
                    ...(capabilities && c.facing !== undefined
                        ? {getCapabilities: () => ({facingMode: [c.facing]})}
                        : {}),
                }) as unknown as MediaDeviceInfo
        )
    window.fetch = async (input, init) => {
        const url = typeof input === "string" ? input : input.toString()
        if (url === HOLDING.url) {
            uploads.push({url, init: init ?? {}})
            return new Response("{}", {status})
        }
        return realFetch(input, init)
    }
    const cleanSubmissions = keepSubmissions()
    return () => {
        for (const timer of timers) clearInterval(timer)
        for (const stream of openedStreams) stream.getTracks().forEach((track) => track.stop())
        devices.getUserMedia = realGetUserMedia
        devices.enumerateDevices = realEnumerateDevices
        window.fetch = realFetch
        cleanSubmissions()
    }
}

/** How many camera streams are still on: never more than the one shown. */
function liveCameras() {
    return openedStreams.filter((stream) =>
        stream.getTracks().some((track) => track.readyState === "live")
    ).length
}

/**
 * Whether the live camera shows as a mirror, by the transforms on the video
 * and on every box around it, whichever rule sets them.
 */
function shownMirrored(canvasElement: HTMLElement): boolean {
    let flipped = false
    let element = canvasElement.querySelector(".scanovate-window video")
    while (element !== null && element !== canvasElement) {
        const transform = getComputedStyle(element).transform
        if (transform !== "none" && new DOMMatrixReadOnly(transform).a < 0) flipped = !flipped
        element = element.parentElement
    }
    return flipped
}

/** The background colour of a photo, which tells the camera that took it. */
async function photoColor(blob: Blob): Promise<string> {
    const bitmap = await createImageBitmap(blob)
    const canvas = document.createElement("canvas")
    canvas.width = bitmap.width
    canvas.height = bitmap.height
    const context = canvas.getContext("2d")!
    context.drawImage(bitmap, 0, 0)
    const [r, g, b] = context.getImageData(10, 10, 1, 1).data
    return [r, g, b].map((v) => v.toString(16).padStart(2, "0")).join("")
}

/** Whether a colour read back from a JPEG is close to the one painted. */
function near(actual: string, expected: string) {
    const channels = (hex: string) =>
        [0, 2, 4].map((i) => parseInt(hex.replace("#", "").slice(i, i + 2), 16))
    const a = channels(actual)
    return channels(expected).every((v, i) => Math.abs(v - a[i]) <= 12)
}

async function throughScanovate(canvasElement: HTMLElement) {
    await press(canvasElement, FAKE_OCR, "Finish")
    await heading(canvasElement, "Check your face")
    await press(canvasElement, FAKE_LIVENESS, "Finish")
    return heading(canvasElement, "Take a photo holding your ID")
}

/** The photo the page takes by itself once the image held still. */
async function autoPhoto(canvasElement: HTMLElement) {
    return within(canvasElement).findByRole(
        "img",
        {name: "Your photo holding your ID"},
        {timeout: 8000}
    )
}

/**
 * After the face check, the voter holds still with their ID: the page counts
 * down, takes the photo by itself, and the voter checks it and sends it.
 */
export const HoldingStep: Story = {
    args: {kcContext: withHolding},
    beforeEach: () => {
        noDocumentCameraChosen()
        return fakeCameraAndUploads()
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(await throughScanovate(canvasElement)).toBeVisible()
        await expect(
            canvas.getByText(
                "Hold your Driver’s License open next to your face, with both your face and its photo in view, and keep still: the photo is taken by itself."
            )
        ).toBeVisible()
        await expect(canvas.getByLabelText("Camera")).toBeVisible()
        // The same layout as Scanovate's two steps: the camera over the whole window.
        await expectFillsWindow(canvasElement, ".scanovate-window")
        await expectFillsWindow(canvasElement, ".scanovate-window video")
        await expect(canvasElement.querySelector(".auth-card")).toBeNull()
        await expect(canvas.queryByRole("button", {name: "Take photo"})).toBeNull()
        await expect(await canvas.findByText(/^Hold still: \d$/, {}, {timeout: 5000})).toBeVisible()
        await expect(canvas.getByRole("progressbar", {name: "Holding still"})).toBeVisible()
        await expect(await autoPhoto(canvasElement)).toBeVisible()
        await userEvent.click(canvas.getByRole("button", {name: "Use this photo"}))

        await waitFor(() => expect(submissions).toHaveLength(1))
        await expect([...submissions[0].entries()]).toEqual(captured())
        await expect(uploads).toHaveLength(1)
        const {init} = uploads[0]
        await expect(init.method).toBe("PUT")
        await expect(init.headers).toEqual({
            "X-Capture-Token": "page-token",
            "Content-Type": "image/jpeg",
        })
        const body = init.body as Blob
        await expect(body.type).toBe("image/jpeg")
        await expect(body.size).toBeGreaterThan(0)
    },
}

/** Closing the holding photo, as Scanovate's pages allow, offers to open it again. */
export const HoldingClosed: Story = {
    args: {kcContext: withHolding},
    beforeEach: () => fakeCameraAndUploads(200, true, true),
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await throughScanovate(canvasElement)
        await userEvent.click(canvas.getByRole("button", {name: "Close"}))
        await expect(await heading(canvasElement, "The scan was closed")).toBeVisible()
        await expect(canvas.getByRole("button", {name: "Start over"})).toBeVisible()
        await userEvent.click(canvas.getByRole("button", {name: "Try again"}))
        await expect(await heading(canvasElement, "Take a photo holding your ID")).toBeVisible()
        await expect(uploads).toHaveLength(0)
    },
}

/** The photo to check keeps the layout: the photo over the whole window. */
export const HoldingReview: Story = {
    args: {kcContext: withHolding},
    beforeEach: () => fakeCameraAndUploads(),
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await throughScanovate(canvasElement)
        await expect(await autoPhoto(canvasElement)).toBeVisible()
        await expectFillsWindow(canvasElement, ".scanovate-window")
        await expectFillsWindow(canvasElement, ".scanovate-window img")
        await expect(canvas.getByRole("button", {name: "Use this photo"})).toBeVisible()
        await expect(canvas.getByRole("button", {name: "Take it again"})).toBeVisible()
    },
}

/** While the image moves, the page waits and no photo is taken. */
export const HoldingWhileMoving: Story = {
    args: {kcContext: withHolding},
    beforeEach: () => fakeCameraAndUploads(200, true, true),
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await throughScanovate(canvasElement)
        await expect(
            await canvas.findByText("Hold your ID next to your face and keep still.")
        ).toBeVisible()
        await new Promise((resolve) => setTimeout(resolve, 2500))
        await expect(canvas.queryByRole("img", {name: "Your photo holding your ID"})).toBeNull()
        await expect(canvas.getByRole("progressbar", {name: "Holding still"})).toHaveAttribute(
            "aria-valuenow",
            "0"
        )
        await expect(uploads).toHaveLength(0)
    },
}

/** A photo the voter doesn't like is taken again, without uploading it. */
export const HoldingRetake: Story = {
    args: {kcContext: withHolding},
    beforeEach: () => fakeCameraAndUploads(),
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await throughScanovate(canvasElement)
        await autoPhoto(canvasElement)
        await userEvent.click(canvas.getByRole("button", {name: "Take it again"}))
        await expect(canvas.getByLabelText("Camera")).toBeVisible()
        await expect(canvas.queryByRole("img", {name: "Your photo holding your ID"})).toBeNull()
        await expect(await autoPhoto(canvasElement)).toBeVisible()
        await expect(uploads).toHaveLength(0)
        await expect(submissions).toHaveLength(0)
    },
}

/** A failed upload is said plainly, and the voter takes the photo again. */
export const HoldingUploadFails: Story = {
    args: {kcContext: withHolding},
    beforeEach: () => fakeCameraAndUploads(500),
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await throughScanovate(canvasElement)
        await autoPhoto(canvasElement)
        await userEvent.click(canvas.getByRole("button", {name: "Use this photo"}))
        await expect(await heading(canvasElement, "We couldn’t send your photo")).toBeVisible()
        await expect(submissions).toHaveLength(0)
        await userEvent.click(canvas.getByRole("button", {name: "Try again"}))
        await expect(await heading(canvasElement, "Take a photo holding your ID")).toBeVisible()
    },
}

/** An expired page token needs a new page from Keycloak. */
export const HoldingTokenExpired: Story = {
    args: {kcContext: withHolding},
    beforeEach: () => fakeCameraAndUploads(401),
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await throughScanovate(canvasElement)
        await autoPhoto(canvasElement)
        await userEvent.click(canvas.getByRole("button", {name: "Use this photo"}))
        await expect(await heading(canvasElement, "Start the verification again")).toBeVisible()
        await expect(canvas.queryByRole("button", {name: "Try again"})).toBeNull()
    },
}

const withPassport = {scanovate: {holding: HOLDING, documentType: "philippinePassport"}}

/** The outlines of where the face and the document go, once the camera shows. */
async function holdingGuide(canvasElement: HTMLElement) {
    let guide: SVGSVGElement | null = null
    await waitFor(
        () => {
            guide = canvasElement.querySelector<SVGSVGElement>(".scanovate-holding-guide")
            expect(guide).not.toBeNull()
        },
        {timeout: 5000}
    )
    return guide as unknown as SVGSVGElement
}

function outline(guide: SVGSVGElement, part: "face" | "document") {
    const shape = guide.querySelector(`.scanovate-holding-guide-${part}`)
    if (shape === null) throw new Error(`No ${part} outline`)
    return shape.getBoundingClientRect()
}

/** The colours of a photo shown over the whole window, at points of the window. */
async function photoColorsAt(blob: Blob, shown: DOMRect, points: [number, number][]) {
    const bitmap = await createImageBitmap(blob)
    const canvas = document.createElement("canvas")
    canvas.width = bitmap.width
    canvas.height = bitmap.height
    const context = canvas.getContext("2d")!
    context.drawImage(bitmap, 0, 0)
    const scale = Math.min(shown.width / bitmap.width, shown.height / bitmap.height)
    const left = shown.left + (shown.width - bitmap.width * scale) / 2
    const top = shown.top + (shown.height - bitmap.height * scale) / 2
    return points.flatMap(([x, y]) => {
        const photoX = Math.round((x - left) / scale)
        const photoY = Math.round((y - top) / scale)
        // The point, and the same point of the photo seen in a mirror.
        return [photoX, bitmap.width - 1 - photoX].map((column) => {
            const [r, g, b] = context.getImageData(column, photoY, 1, 1).data
            return [r, g, b].map((v) => v.toString(16).padStart(2, "0")).join("")
        })
    })
}

/**
 * Over the camera, an oval shows where the face goes and, next to it, the
 * outline of the passport's photo page, about as big as a passport held next
 * to that face. They stay with either camera, go while the photo is checked,
 * and are not in the photo that is sent: it is the camera's picture alone.
 */
export const HoldingGuide: Story = {
    ...held(744, 1133),
    args: {kcContext: withPassport},
    beforeEach: () => fakeCameraAndUploads(200, true, true, [FRONT_CAMERA, BACK_CAMERA]),
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await throughScanovate(canvasElement)
        const guide = await holdingGuide(canvasElement)
        await expect(guide).toHaveAttribute("aria-hidden", "true")
        await expect(guide.querySelector(".scanovate-holding-guide-document")).toHaveAttribute(
            "data-shape",
            "passportPage"
        )
        const face = outline(guide, "face")
        const passport = outline(guide, "document")
        await expect(passport.left).toBeGreaterThan(face.right)
        await expect(passport.width / face.width).toBeCloseTo(125 / 150, 1)
        await expect(passport.height / face.height).toBeCloseTo(88 / 200, 1)

        await userEvent.click(await canvas.findByRole("button", {name: "Switch camera"}))
        await waitFor(() =>
            expect(canvasElement.querySelector(".scanovate-window video")).not.toHaveClass(
                "mirrored"
            )
        )
        // Placed on the screen, not on the picture: the same with the rear camera.
        const place = ({left, top, width, height}: DOMRect) => [left, top, width, height]
        await expect(place(outline(await holdingGuide(canvasElement), "face"))).toEqual(place(face))

        motion.moving = false
        const shown = (await autoPhoto(canvasElement)).getBoundingClientRect()
        await expect(canvasElement.querySelector(".scanovate-holding-guide")).toBeNull()
        await userEvent.click(canvas.getByRole("button", {name: "Use this photo"}))
        await waitFor(() => expect(uploads).toHaveLength(1))
        const middle = (box: DOMRect) => box.top + box.height / 2
        const colors = await photoColorsAt(uploads[0].init.body as Blob, shown, [
            [face.left + 1, middle(face)],
            [passport.right - 1, middle(passport)],
        ])
        for (const color of colors) await expect(near(color, BACK_CAMERA.color)).toBe(true)
    },
}

/**
 * The outlines keep clear of the title, the status, the buttons and the mark
 * of whose page it is, however the device is held.
 */
function holdingGuideHeld(width: number, height: number): Story {
    return {
        ...held(width, height),
        args: {kcContext: withPassport},
        beforeEach: () => fakeCameraAndUploads(200, true, true, [FRONT_CAMERA, BACK_CAMERA]),
        play: async ({canvasElement}) => {
            await expect([window.innerWidth, window.innerHeight]).toEqual([width, height])
            await throughScanovate(canvasElement)
            await within(canvasElement).findByRole("button", {name: "Switch camera"})
            const guide = await holdingGuide(canvasElement)
            for (const part of ["face", "document"] as const) {
                const shape = outline(guide, part)
                await expect(shape.left).toBeGreaterThanOrEqual(0)
                await expect(shape.top).toBeGreaterThanOrEqual(0)
                await expect(shape.right).toBeLessThanOrEqual(width)
                await expect(shape.bottom).toBeLessThanOrEqual(height)
                for (const selector of [
                    ".scanovate-window-heading",
                    ".scanovate-holding-status",
                    ".scanovate-holding-close",
                    ".scanovate-camera-switch",
                    ".auth-fullscreen-brand",
                ]) {
                    await expect(
                        overlaps(shape, box(canvasElement, selector)),
                        `${part} outline clear of ${selector}`
                    ).toBe(false)
                }
            }
        },
    }
}
export const HoldingGuideTabletPortrait = holdingGuideHeld(744, 1133)
export const HoldingGuideTabletLandscape = holdingGuideHeld(1133, 744)
export const HoldingGuidePhonePortrait = holdingGuideHeld(412, 915)
export const HoldingGuidePhoneLandscape = holdingGuideHeld(915, 412)

/** Without the camera, the voter gets the camera help. */
export const HoldingWithoutCamera: Story = {
    args: {kcContext: withHolding},
    beforeEach: () => fakeCameraAndUploads(200, false),
    play: async ({canvasElement}) => {
        await press(canvasElement, FAKE_OCR, "Finish")
        await heading(canvasElement, "Check your face")
        await press(canvasElement, FAKE_LIVENESS, "Finish")
        await expect(await heading(canvasElement, "We couldn’t use your camera")).toBeVisible()
        await expect(uploads).toHaveLength(0)
    },
}

/** One camera: no switch that leads nowhere. */
export const HoldingSingleCamera: Story = {
    args: {kcContext: withHolding},
    beforeEach: () => fakeCameraAndUploads(),
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await throughScanovate(canvasElement)
        await expect(await canvas.findByText(/^Hold still: \d$/, {}, {timeout: 5000})).toBeVisible()
        await expect(canvas.queryByRole("button", {name: "Switch camera"})).toBeNull()
        await expect(shownMirrored(canvasElement)).toBe(true)
    },
}

/**
 * Styles that undo any transform of the video itself, as a realm's own styles
 * could, and as Safari on an iPad showed the front camera: the front camera
 * still shows as a mirror, and the rear one as it sees.
 */
export const HoldingMirrorWithRealmStyles: Story = {
    args: {kcContext: withHolding},
    beforeEach: () => {
        const restore = fakeCameraAndUploads(200, true, true, [FRONT_CAMERA, BACK_CAMERA])
        const style = document.createElement("style")
        style.textContent = `.sequent-auth .scanovate-holding video {
                object-fit: contain;
                visibility: visible;
                transform: none !important;
            }`
        document.head.append(style)
        return () => {
            style.remove()
            restore()
        }
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await throughScanovate(canvasElement)
        await expect(await canvas.findByRole("button", {name: "Switch camera"})).toBeVisible()
        await waitFor(() => expect(shownMirrored(canvasElement)).toBe(true))
        await userEvent.click(canvas.getByRole("button", {name: "Switch camera"}))
        await waitFor(() => expect(shownMirrored(canvasElement)).toBe(false))
    },
}

/**
 * A phone or tablet: the front camera first, as a mirror; the switch turns to
 * the rear camera, shown as it sees, and back, with one camera on at a time,
 * and the photo comes from the camera chosen. Done twice: with the cameras'
 * sides listed (Chrome) and only the open camera's (iOS Safari).
 */
function holdingSwitchesBothWays(capabilities: boolean): Story {
    return {
        args: {kcContext: withHolding},
        beforeEach: () =>
            fakeCameraAndUploads(200, true, true, [FRONT_CAMERA, BACK_CAMERA], capabilities),
        play: async ({canvasElement}) => {
            const canvas = within(canvasElement)
            await throughScanovate(canvasElement)
            const switchButton = await canvas.findByRole("button", {name: "Switch camera"})
            await expect(shownMirrored(canvasElement)).toBe(true)
            // The switch of the document scan, in the same place.
            await expect(switchButton).toHaveClass("scanovate-camera-switch")
            await expectSwitchInReach(switchButton)

            await userEvent.click(switchButton)
            await waitFor(() => expect(shownMirrored(canvasElement)).toBe(false))
            await expect(liveCameras()).toBe(1)
            // The step is the same, with nothing lost: still the holding photo.
            await expect(await heading(canvasElement, "Take a photo holding your ID")).toBeVisible()

            await userEvent.click(canvas.getByRole("button", {name: "Switch camera"}))
            await waitFor(() => expect(shownMirrored(canvasElement)).toBe(true))
            await expect(liveCameras()).toBe(1)

            await userEvent.click(canvas.getByRole("button", {name: "Switch camera"}))
            await waitFor(() => expect(shownMirrored(canvasElement)).toBe(false))
            // The camera chosen is kept for the next voter on this device.
            await expect(localStorage.getItem(CameraChoice.Holding)).toBe("rear")
            motion.moving = false
            await expect(await autoPhoto(canvasElement)).toBeVisible()
            // No switch while the voter checks the photo.
            await expect(canvas.queryByRole("button", {name: "Switch camera"})).toBeNull()
            await userEvent.click(canvas.getByRole("button", {name: "Use this photo"}))
            await waitFor(() => expect(submissions).toHaveLength(1))
            const color = await photoColor(uploads[0].init.body as Blob)
            await expect(near(color, BACK_CAMERA.color)).toBe(true)
        },
    }
}
export const HoldingSwitchesCamera: Story = holdingSwitchesBothWays(true)

/**
 * A tablet whose operator turned to the rear camera for an earlier voter: the
 * holding photo opens it at once, shown as it sees, and the switch still
 * leads back to the front camera.
 */
export const HoldingStartsWithTheCameraLastChosen: Story = {
    args: {kcContext: withHolding},
    beforeEach: () => {
        const restore = fakeCameraAndUploads(200, true, true, [FRONT_CAMERA, BACK_CAMERA])
        localStorage.setItem(CameraChoice.Holding, "rear")
        return () => {
            localStorage.removeItem(CameraChoice.Holding)
            restore()
        }
    },
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await throughScanovate(canvasElement)
        const switchButton = await canvas.findByRole("button", {name: "Switch camera"})
        await expect(shownMirrored(canvasElement)).toBe(false)
        await expect(liveCameras()).toBe(1)

        await userEvent.click(switchButton)
        await waitFor(() => expect(shownMirrored(canvasElement)).toBe(true))
        await expect(localStorage.getItem(CameraChoice.Holding)).toBe("front")
    },
}
export const HoldingSwitchesCameraWithoutListedSides: Story = holdingSwitchesBothWays(false)

/** The photo holding the ID keeps its switch in reach too, however the device is held. */
function holdingSwitchHeld(width: number, height: number): Story {
    return {
        ...held(width, height),
        args: {kcContext: withHolding},
        beforeEach: () => fakeCameraAndUploads(200, true, true, [FRONT_CAMERA, BACK_CAMERA]),
        play: async ({canvasElement}) => {
            await expect([window.innerWidth, window.innerHeight]).toEqual([width, height])
            await throughScanovate(canvasElement)
            await expectSwitchInReach(
                await within(canvasElement).findByRole("button", {name: "Switch camera"})
            )
        },
    }
}
export const HoldingSwitchTabletLandscape = holdingSwitchHeld(1180, 820)
export const HoldingSwitchTabletPortrait = holdingSwitchHeld(820, 1180)
export const HoldingSwitchPhoneLandscape = holdingSwitchHeld(844, 390)
export const HoldingSwitchPhonePortrait = holdingSwitchHeld(390, 844)

/** A computer with an external webcam: the switch goes round its cameras. */
export const HoldingSwitchesWebcam: Story = {
    args: {kcContext: withHolding},
    beforeEach: () =>
        fakeCameraAndUploads(200, true, true, [
            {deviceId: "built-in", color: "#0d796a"},
            {deviceId: "usb", color: "#8a2be2"},
        ]),
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await throughScanovate(canvasElement)
        await userEvent.click(await canvas.findByRole("button", {name: "Switch camera"}))
        await waitFor(() => expect(openedStreams).toHaveLength(2))
        motion.moving = false
        await expect(await autoPhoto(canvasElement)).toBeVisible()
        // A webcam tells no side: it shows as a mirror, like the built-in one.
        await expect(shownMirrored(canvasElement)).toBe(true)
        await expect(liveCameras()).toBe(1)
        await userEvent.click(canvas.getByRole("button", {name: "Use this photo"}))
        await waitFor(() => expect(submissions).toHaveLength(1))
        await expect(near(await photoColor(uploads[0].init.body as Blob), "#8a2be2")).toBe(true)
    },
}

/** A camera that won't open: the voter is told, and carries on with the one they had. */
export const HoldingSwitchFails: Story = {
    args: {kcContext: withHolding},
    beforeEach: () =>
        fakeCameraAndUploads(200, true, true, [FRONT_CAMERA, {...BACK_CAMERA, fails: true}]),
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await throughScanovate(canvasElement)
        await userEvent.click(await canvas.findByRole("button", {name: "Switch camera"}))
        await expect(await canvas.findByRole("alert", {}, {timeout: 5000})).toHaveTextContent(
            "The other camera couldn’t be opened. You can carry on with this one."
        )
        await expect(shownMirrored(canvasElement)).toBe(true)
        await expect(liveCameras()).toBe(1)
        motion.moving = false
        await expect(await autoPhoto(canvasElement)).toBeVisible()
        await userEvent.click(canvas.getByRole("button", {name: "Use this photo"}))
        await waitFor(() => expect(submissions).toHaveLength(1))
        await expect(near(await photoColor(uploads[0].init.body as Blob), FRONT_CAMERA.color)).toBe(
            true
        )
    },
}

/** Leaving the step turns the camera off. */
export const HoldingClosedStopsCamera: Story = {
    args: {kcContext: withHolding},
    beforeEach: () => fakeCameraAndUploads(200, true, true, [FRONT_CAMERA, BACK_CAMERA]),
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await throughScanovate(canvasElement)
        await userEvent.click(await canvas.findByRole("button", {name: "Switch camera"}))
        await waitFor(() => expect(openedStreams).toHaveLength(2))
        await userEvent.click(canvas.getByRole("button", {name: "Close"}))
        await expect(await heading(canvasElement, "The scan was closed")).toBeVisible()
        await waitFor(() => expect(liveCameras()).toBe(0))
    },
}

/**
 * A camera slow to open: the voter is told the camera is switching, the last
 * frame of the one left isn't shown, as if the camera had frozen, and no
 * photo is taken of it.
 */
export const HoldingSlowSwitch: Story = {
    args: {kcContext: withHolding},
    beforeEach: () =>
        fakeCameraAndUploads(200, true, true, [FRONT_CAMERA, {...BACK_CAMERA, delayMs: 2500}]),
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await throughScanovate(canvasElement)
        await userEvent.click(await canvas.findByRole("button", {name: "Switch camera"}))
        motion.moving = false
        await expect(await canvas.findByText("Switching camera…")).toBeVisible()
        await expect(canvasElement.querySelector(".scanovate-window video")).not.toBeVisible()
        await expect(canvas.getByRole("button", {name: "Switch camera"})).toBeDisabled()
        await new Promise((resolve) => setTimeout(resolve, 2000))
        await expect(canvas.queryByRole("img", {name: "Your photo holding your ID"})).toBeNull()
        await expect(await autoPhoto(canvasElement)).toBeVisible()
        await userEvent.click(canvas.getByRole("button", {name: "Use this photo"}))
        await waitFor(() => expect(submissions).toHaveLength(1))
        await expect(near(await photoColor(uploads[0].init.body as Blob), BACK_CAMERA.color)).toBe(
            true
        )
    },
}

/** The box of an element on the page. */
function box(canvasElement: HTMLElement, selector: string) {
    const element = canvasElement.ownerDocument.querySelector(selector)
    if (element === null) throw new Error(`No ${selector}`)
    return element.getBoundingClientRect()
}

function overlaps(a: DOMRect, b: DOMRect) {
    return a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

/** The story in a window of that width, as a tablet or a computer would show it. */
function atWidth(width: number) {
    return {
        globals: {viewport: {value: `width-${width}`, isRotated: false}},
        parameters: {
            viewport: {
                options: {
                    [`width-${width}`]: {
                        name: `${width}px`,
                        styles: {width: `${width}px`, height: "800px"},
                    },
                },
            },
        },
    }
}

/**
 * Every window shows the mark in the top left corner, over the camera: the
 * switch sits under it, where it can be seen.
 */
function holdingSwitchClearOfMark(width: number): Story {
    return {
        ...atWidth(width),
        args: {kcContext: withHolding},
        beforeEach: () => {
            expect(window.innerWidth, "Actual browser viewport width").toBe(width)
            return fakeCameraAndUploads(200, true, true, [FRONT_CAMERA, BACK_CAMERA])
        },
        play: async ({canvasElement}) => {
            const canvas = within(canvasElement)
            await throughScanovate(canvasElement)
            const switchButton = await canvas.findByRole("button", {name: "Switch camera"})
            const mark = box(canvasElement, ".auth-fullscreen-brand")
            await expect([mark.left, mark.top]).toEqual([16, 16])
            await expect(switchButton.getBoundingClientRect().top).toBeGreaterThanOrEqual(
                mark.bottom
            )
            await expect(overlaps(switchButton.getBoundingClientRect(), mark)).toBe(false)
            await expect(
                overlaps(
                    switchButton.getBoundingClientRect(),
                    box(canvasElement, ".scanovate-window-heading")
                )
            ).toBe(false)
            await userEvent.click(switchButton)
            await waitFor(() => expect(shownMirrored(canvasElement)).toBe(false))
        },
    }
}
export const HoldingSwitchClearOfMarkTablet: Story = holdingSwitchClearOfMark(800)
export const HoldingSwitchClearOfMarkComputer: Story = holdingSwitchClearOfMark(1280)
export const HoldingSwitchClearOfMarkPhone: Story = holdingSwitchClearOfMark(390)

// A realm's mark over the camera steps, drawn by its login CSS: a seal (an
// emblem of a fixed size on a disc) and three lines that never wrap, much
// taller and wider than the theme's own, and smaller on narrow windows.
const REALM_MARK_CSS = `
.sequent-auth .auth-fullscreen-brand { display: grid; grid-template-columns: auto auto; align-items: center; column-gap: 12px; row-gap: 0; padding: 10px 16px 10px 10px; border-radius: 12px; background: rgba(10, 36, 99, 0.94); }
.sequent-auth .auth-fullscreen-brand img { display: none; }
.sequent-auth .auth-fullscreen-brand::before { content: ""; grid-row: 1 / span 3; width: 52px; height: 52px; border-radius: 50%; background: #ffffff url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 48 48'%3E%3Ccircle cx='24' cy='24' r='21' fill='none' stroke='%230a2463' stroke-width='3'/%3E%3Cpolygon points='24,13 26.9,21 35.4,21.3 28.8,26.5 31,34.7 24,30 17,34.7 19.2,26.5 12.6,21.3 21.1,21' fill='%230a2463'/%3E%3C/svg%3E") center / 48px 48px no-repeat; }
.sequent-auth .auth-fullscreen-brand-context { display: contents; font-size: 0; }
.sequent-auth .auth-fullscreen-brand-context::before { content: "REPUBLIC OF THE SAMPLE ISLES"; grid-column: 2; grid-row: 1; color: #c9d4f2; font: 700 10px/1.5 Roboto, Arial, sans-serif; letter-spacing: 1.8px; white-space: nowrap; }
.sequent-auth .auth-fullscreen-brand-context::after { content: "Commission on Elections"; grid-column: 2; grid-row: 2; color: #ffffff; font: 700 17px/1.3 Georgia, "Times New Roman", serif; white-space: nowrap; }
.sequent-auth .auth-fullscreen-brand::after { content: "Office for Overseas Voting"; grid-column: 2; grid-row: 3; color: #c9d4f2; font: 400 12px/1.5 Roboto, Arial, sans-serif; white-space: nowrap; }
@media (max-width: 720px) {
  .sequent-auth { --auth-fullscreen-brand-height: 76px; }
  .sequent-auth .auth-fullscreen-brand { column-gap: 8px; padding: 6px 12px 6px 6px; }
  .sequent-auth .auth-fullscreen-brand::before { width: 36px; height: 36px; background-size: 34px 34px; }
  .sequent-auth .auth-fullscreen-brand-context::before { font-size: 8px; letter-spacing: 1.2px; }
  .sequent-auth .auth-fullscreen-brand-context::after { font-size: 13px; }
  .sequent-auth .auth-fullscreen-brand::after { font-size: 10px; }
}
`
const withRealmMark = {sequent: {loginCustomCss: REALM_MARK_CSS}}

// The shorter side of a tablet's window, at least.
const TABLET = 600
// How big the realm's seal is over the document scan: as big as the camera
// switch on a phone, bigger on a tablet.
const SEAL_ON_PHONE = 48
const SEAL_ON_TABLET = 80

function sealSize(width: number, height: number): number {
    return Math.min(width, height) < TABLET ? SEAL_ON_PHONE : SEAL_ON_TABLET
}

/**
 * Over the document scan the realm's mark is its seal alone, `size` across:
 * none of its lines of text is drawn.
 */
async function expectSealAlone(canvasElement: HTMLElement, size: number) {
    const mark = canvasElement.ownerDocument.querySelector(".auth-fullscreen-brand")!
    await waitFor(() => {
        const outline = mark.getBoundingClientRect()
        expect([outline.width, outline.height]).toEqual([size, size])
        expect(getComputedStyle(mark, "::before").width).toBe(`${size}px`)
        expect(getComputedStyle(mark, "::before").backgroundSize).toBe("92% 92%")
        expect(getComputedStyle(mark, "::after").display).toBe("none")
        const text = mark.querySelector(".auth-fullscreen-brand-context")!
        expect(getComputedStyle(text).display).toBe("none")
    })
}

/**
 * Everything the mark holds is drawn inside it, and all of it in the window.
 * It is no taller than the realm's three lines: the theme's own text, which
 * the realm hides, takes no row of the realm's grid.
 */
async function expectMarkHoldsItsContent(canvasElement: HTMLElement) {
    const mark = canvasElement.ownerDocument.querySelector(".auth-fullscreen-brand")!
    await waitFor(() => {
        expect(mark.scrollWidth).toBeLessThanOrEqual(mark.clientWidth + 1)
        expect(mark.scrollHeight).toBeLessThanOrEqual(mark.clientHeight + 1)
        const outline = mark.getBoundingClientRect()
        expect(outline.left).toBeGreaterThanOrEqual(0)
        expect(outline.right).toBeLessThanOrEqual(window.innerWidth)
        const rows = getComputedStyle(mark).gridTemplateRows.split(" ").map(parseFloat)
        expect(rows.slice(3).filter((row) => row > 0)).toEqual([])
    })
}

/** The colour behind a box's text: seen through, but there. */
async function expectBackdrop(element: Element) {
    const alpha = (colour: string) => {
        const parts = colour.match(/[\d.]+/g)?.map(Number) ?? []
        return parts.length === 4 ? parts[3] : parts.length === 3 ? 1 : 0
    }
    const backdrop = alpha(getComputedStyle(element).backgroundColor)
    await expect(backdrop).toBeGreaterThanOrEqual(0.5)
    await expect(backdrop).toBeLessThan(1)
}

/**
 * A realm's tall mark, however the device is held: it holds its text, and
 * the switch, the title and the close button stay clear of it and of each
 * other, with a backdrop behind the title. The outlines of where the face and
 * the ID go keep clear of all of them, and of the status.
 */
function holdingRealmMarkHeld(width: number, height: number): Story {
    return {
        ...held(width, height),
        args: {kcContext: {...withHolding, ...withRealmMark}},
        beforeEach: () => fakeCameraAndUploads(200, true, true, [FRONT_CAMERA, BACK_CAMERA]),
        play: async ({canvasElement}) => {
            await expect([window.innerWidth, window.innerHeight]).toEqual([width, height])
            await throughScanovate(canvasElement)
            const switchButton = await within(canvasElement).findByRole("button", {
                name: "Switch camera",
            })
            await expectSwitchInReach(switchButton)
            await expectMarkHoldsItsContent(canvasElement)
            const title = box(canvasElement, ".scanovate-window-heading")
            const close = box(canvasElement, ".scanovate-holding-close")
            const mark = box(canvasElement, ".auth-fullscreen-brand")
            const switchBox = switchButton.getBoundingClientRect()
            await expect(overlaps(switchBox, mark)).toBe(false)
            await expect(overlaps(switchBox, title)).toBe(false)
            await expect(overlaps(switchBox, close)).toBe(false)
            await expect(overlaps(title, mark)).toBe(false)
            await expect(overlaps(title, close)).toBe(false)
            await expect(overlaps(mark, close)).toBe(false)
            await expect(title.left).toBeGreaterThanOrEqual(0)
            await expect(title.right).toBeLessThanOrEqual(width)
            await expectBackdrop(canvasElement.querySelector(".scanovate-window-heading")!)
            const guide = await holdingGuide(canvasElement)
            const status = box(canvasElement, ".scanovate-holding-status")
            for (const part of ["face", "document"] as const) {
                const shape = outline(guide, part)
                for (const [name, other] of Object.entries({title, status, close, mark})) {
                    await expect(
                        overlaps(shape, other),
                        `${part} outline clear of the ${name}`
                    ).toBe(false)
                }
                await expect(
                    overlaps(shape, switchBox),
                    `${part} outline clear of the switch`
                ).toBe(false)
            }
        },
    }
}
export const HoldingRealmMarkIpadMiniPortrait = holdingRealmMarkHeld(744, 1133)
export const HoldingRealmMarkIpadMiniLandscape = holdingRealmMarkHeld(1133, 744)
export const HoldingRealmMarkPhonePortrait = holdingRealmMarkHeld(412, 915)
export const HoldingRealmMarkPhoneLandscape = holdingRealmMarkHeld(915, 412)
export const HoldingRealmMarkTabletPortrait = holdingRealmMarkHeld(739, 1184)
export const HoldingRealmMarkTabletLandscape = holdingRealmMarkHeld(1184, 739)

/**
 * Windows held sideways where, on Scanovate's real layout, our overlays and
 * its frame or close button overlap, with or without this page's fill
 * (meta#15891): their overlap checks wait for that issue; the rest of the
 * story still runs.
 */
const KNOWN_REAL_CONFLICTS = [
    "1133x744",
    "1133x744+retry",
    "1180x820+retry",
    "667x375",
    "667x375+retry",
    "1920x1080",
    "1920x1080+retry",
]

/**
 * The document scan's switch stays clear of a realm's tall mark too, and
 * nothing of ours (the mark, the switch, the note of the attempts left) is
 * over Scanovate's text: its title, its instructions and its close button.
 */
function documentRealmMarkHeld(
    width: number,
    height: number,
    {tagalog = false, retry = false}: {tagalog?: boolean; retry?: boolean} = {}
): Story {
    const url = tagalog ? FAKE_OCR_TAGALOG : FAKE_OCR
    const knownConflict = KNOWN_REAL_CONFLICTS.includes(
        `${width}x${height}${retry ? "+retry" : ""}`
    )
    return {
        ...held(width, height),
        args: {
            kcContext: {
                ...withRealmMark,
                ...(retry
                    ? {
                          message: {
                              type: "error" as const,
                              summary:
                                  "We couldn’t use the photos or the video. Please take them again.",
                          },
                      }
                    : {}),
                scanovate: {ocr: {url}, ...(retry ? {attemptsLeft: 2} : {})},
            },
        },
        beforeEach: DocumentStepOtherCamera.beforeEach,
        play: async ({canvasElement}) => {
            await expect([window.innerWidth, window.innerHeight]).toEqual([width, height])
            const frame = await scanovateFrame(canvasElement, url)
            await expectFrameClearOfOverlays(canvasElement, knownConflict)
            await expectCameraAsFarAsTheFrameAllows(frame, knownConflict)
            const document = canvasElement.ownerDocument
            const ours = Object.fromEntries(
                [".auth-fullscreen-brand", ".scanovate-camera-switch", ".scanovate-window-note"]
                    .map((selector) => [selector, document.querySelector(selector)] as const)
                    .filter(([, element]) => element !== null)
                    .map(([selector, element]) => [selector, element!.getBoundingClientRect()])
            )
            await expect(".scanovate-window-note" in ours).toBe(retry)
            const offset = frame.getBoundingClientRect()
            for (const selector of [".title", ".instruction", ".close-button"]) {
                const inner = frame
                    .contentDocument!.querySelector(selector)!
                    .getBoundingClientRect()
                const theirs = new DOMRect(
                    inner.left + offset.left,
                    inner.top + offset.top,
                    inner.width,
                    inner.height
                )
                for (const [name, other] of Object.entries(ours)) {
                    if (knownConflict) continue
                    await expect(overlaps(theirs, other), `${name} clear of ${selector}`).toBe(
                        false
                    )
                }
            }
            const switchButton = await within(canvasElement).findByRole("button", {
                name: "Use the front camera",
            })
            await expectSwitchInReach(switchButton)
            await expectMarkHoldsItsContent(canvasElement)
            await expectSealAlone(canvasElement, sealSize(width, height))
            await expect(
                overlaps(
                    switchButton.getBoundingClientRect(),
                    box(canvasElement, ".auth-fullscreen-brand")
                )
            ).toBe(false)
        },
    }
}
export const DocumentRealmMarkIpadMiniPortrait = documentRealmMarkHeld(744, 1133)
export const DocumentRealmMarkIpadMiniLandscape = documentRealmMarkHeld(1133, 744)
export const DocumentRealmMarkTabletPortrait = documentRealmMarkHeld(739, 1184)
// Phones, tablets and computers, held both ways, in English and in Tagalog,
// before and after a try that failed.
export const DocumentOverlap744x1133 = documentRealmMarkHeld(744, 1133)
export const DocumentOverlap744x1133AfterRetry = documentRealmMarkHeld(744, 1133, {retry: true})
export const DocumentOverlap744x1133Tagalog = documentRealmMarkHeld(744, 1133, {tagalog: true})
export const DocumentOverlap744x1133TagalogAfterRetry = documentRealmMarkHeld(744, 1133, {
    tagalog: true,
    retry: true,
})
export const DocumentOverlap1133x744 = documentRealmMarkHeld(1133, 744)
export const DocumentOverlap1133x744AfterRetry = documentRealmMarkHeld(1133, 744, {retry: true})
export const DocumentOverlap1133x744Tagalog = documentRealmMarkHeld(1133, 744, {tagalog: true})
export const DocumentOverlap1133x744TagalogAfterRetry = documentRealmMarkHeld(1133, 744, {
    tagalog: true,
    retry: true,
})
export const DocumentOverlap820x1180 = documentRealmMarkHeld(820, 1180)
export const DocumentOverlap820x1180AfterRetry = documentRealmMarkHeld(820, 1180, {retry: true})
export const DocumentOverlap820x1180Tagalog = documentRealmMarkHeld(820, 1180, {tagalog: true})
export const DocumentOverlap820x1180TagalogAfterRetry = documentRealmMarkHeld(820, 1180, {
    tagalog: true,
    retry: true,
})
export const DocumentOverlap1180x820 = documentRealmMarkHeld(1180, 820)
export const DocumentOverlap1180x820AfterRetry = documentRealmMarkHeld(1180, 820, {retry: true})
export const DocumentOverlap1180x820Tagalog = documentRealmMarkHeld(1180, 820, {tagalog: true})
export const DocumentOverlap1180x820TagalogAfterRetry = documentRealmMarkHeld(1180, 820, {
    tagalog: true,
    retry: true,
})
export const DocumentOverlap375x667 = documentRealmMarkHeld(375, 667)
export const DocumentOverlap375x667AfterRetry = documentRealmMarkHeld(375, 667, {retry: true})
export const DocumentOverlap375x667Tagalog = documentRealmMarkHeld(375, 667, {tagalog: true})
export const DocumentOverlap375x667TagalogAfterRetry = documentRealmMarkHeld(375, 667, {
    tagalog: true,
    retry: true,
})
export const DocumentOverlap667x375 = documentRealmMarkHeld(667, 375)
export const DocumentOverlap667x375AfterRetry = documentRealmMarkHeld(667, 375, {retry: true})
export const DocumentOverlap667x375Tagalog = documentRealmMarkHeld(667, 375, {tagalog: true})
export const DocumentOverlap667x375TagalogAfterRetry = documentRealmMarkHeld(667, 375, {
    tagalog: true,
    retry: true,
})
export const DocumentOverlap393x852 = documentRealmMarkHeld(393, 852)
export const DocumentOverlap393x852AfterRetry = documentRealmMarkHeld(393, 852, {retry: true})
export const DocumentOverlap393x852Tagalog = documentRealmMarkHeld(393, 852, {tagalog: true})
export const DocumentOverlap393x852TagalogAfterRetry = documentRealmMarkHeld(393, 852, {
    tagalog: true,
    retry: true,
})
export const DocumentOverlap852x393 = documentRealmMarkHeld(852, 393)
export const DocumentOverlap852x393AfterRetry = documentRealmMarkHeld(852, 393, {retry: true})
export const DocumentOverlap852x393Tagalog = documentRealmMarkHeld(852, 393, {tagalog: true})
export const DocumentOverlap852x393TagalogAfterRetry = documentRealmMarkHeld(852, 393, {
    tagalog: true,
    retry: true,
})
export const DocumentOverlap412x915 = documentRealmMarkHeld(412, 915)
export const DocumentOverlap412x915AfterRetry = documentRealmMarkHeld(412, 915, {retry: true})
export const DocumentOverlap412x915Tagalog = documentRealmMarkHeld(412, 915, {tagalog: true})
export const DocumentOverlap412x915TagalogAfterRetry = documentRealmMarkHeld(412, 915, {
    tagalog: true,
    retry: true,
})
export const DocumentOverlap915x412 = documentRealmMarkHeld(915, 412)
export const DocumentOverlap915x412AfterRetry = documentRealmMarkHeld(915, 412, {retry: true})
export const DocumentOverlap915x412Tagalog = documentRealmMarkHeld(915, 412, {tagalog: true})
export const DocumentOverlap915x412TagalogAfterRetry = documentRealmMarkHeld(915, 412, {
    tagalog: true,
    retry: true,
})
export const DocumentOverlap360x800 = documentRealmMarkHeld(360, 800)
export const DocumentOverlap360x800AfterRetry = documentRealmMarkHeld(360, 800, {retry: true})
export const DocumentOverlap360x800Tagalog = documentRealmMarkHeld(360, 800, {tagalog: true})
export const DocumentOverlap360x800TagalogAfterRetry = documentRealmMarkHeld(360, 800, {
    tagalog: true,
    retry: true,
})
export const DocumentOverlap800x360 = documentRealmMarkHeld(800, 360)
export const DocumentOverlap800x360AfterRetry = documentRealmMarkHeld(800, 360, {retry: true})
export const DocumentOverlap800x360Tagalog = documentRealmMarkHeld(800, 360, {tagalog: true})
export const DocumentOverlap800x360TagalogAfterRetry = documentRealmMarkHeld(800, 360, {
    tagalog: true,
    retry: true,
})
export const DocumentOverlap1366x768 = documentRealmMarkHeld(1366, 768)
export const DocumentOverlap1366x768AfterRetry = documentRealmMarkHeld(1366, 768, {retry: true})
export const DocumentOverlap1366x768Tagalog = documentRealmMarkHeld(1366, 768, {tagalog: true})
export const DocumentOverlap1366x768TagalogAfterRetry = documentRealmMarkHeld(1366, 768, {
    tagalog: true,
    retry: true,
})
export const DocumentOverlap768x1366 = documentRealmMarkHeld(768, 1366)
export const DocumentOverlap768x1366AfterRetry = documentRealmMarkHeld(768, 1366, {retry: true})
export const DocumentOverlap768x1366Tagalog = documentRealmMarkHeld(768, 1366, {tagalog: true})
export const DocumentOverlap768x1366TagalogAfterRetry = documentRealmMarkHeld(768, 1366, {
    tagalog: true,
    retry: true,
})
export const DocumentOverlap1920x1080 = documentRealmMarkHeld(1920, 1080)
export const DocumentOverlap1920x1080AfterRetry = documentRealmMarkHeld(1920, 1080, {retry: true})
export const DocumentOverlap1920x1080Tagalog = documentRealmMarkHeld(1920, 1080, {tagalog: true})
export const DocumentOverlap1920x1080TagalogAfterRetry = documentRealmMarkHeld(1920, 1080, {
    tagalog: true,
    retry: true,
})
export const DocumentOverlap1080x1920 = documentRealmMarkHeld(1080, 1920)
export const DocumentOverlap1080x1920AfterRetry = documentRealmMarkHeld(1080, 1920, {retry: true})
export const DocumentOverlap1080x1920Tagalog = documentRealmMarkHeld(1080, 1920, {tagalog: true})
export const DocumentOverlap1080x1920TagalogAfterRetry = documentRealmMarkHeld(1080, 1920, {
    tagalog: true,
    retry: true,
})

/**
 * The front camera is taken by another app, or doesn't answer: the page opens
 * the rear one instead of leaving the voter without a camera, and the voter
 * can switch back once the front one is free.
 */
export const HoldingFrontCameraBusy: Story = {
    args: {kcContext: withHolding},
    beforeEach: () =>
        fakeCameraAndUploads(200, true, true, [{...FRONT_CAMERA, fails: true}, BACK_CAMERA]),
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await throughScanovate(canvasElement)
        await expect(await canvas.findByRole("button", {name: "Switch camera"})).toBeVisible()
        await expect(shownMirrored(canvasElement)).toBe(false)
        await expect(liveCameras()).toBe(1)
        motion.moving = false
        await expect(await autoPhoto(canvasElement)).toBeVisible()
        await userEvent.click(canvas.getByRole("button", {name: "Use this photo"}))
        await waitFor(() => expect(submissions).toHaveLength(1))
        await expect(near(await photoColor(uploads[0].init.body as Blob), BACK_CAMERA.color)).toBe(
            true
        )
    },
}

/** Plugs a camera in or out, as the browser tells the page. */
function plug(cameras: FakeCamera[]) {
    rig.cameras = cameras
    navigator.mediaDevices.dispatchEvent(new Event("devicechange"))
}

/**
 * The webcam in use is unplugged: the page goes back to the camera that is
 * left, without leaving the step, and there is nothing to switch to any more.
 */
export const HoldingWebcamUnplugged: Story = {
    args: {kcContext: withHolding},
    beforeEach: () =>
        fakeCameraAndUploads(200, true, true, [
            {deviceId: "built-in", color: "#0d796a"},
            {deviceId: "usb", color: "#8a2be2"},
        ]),
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await throughScanovate(canvasElement)
        await userEvent.click(await canvas.findByRole("button", {name: "Switch camera"}))
        await waitFor(() => expect(openedStreams).toHaveLength(2))
        const [usbTrack] = openedStreams[1].getVideoTracks()
        plug([{deviceId: "built-in", color: "#0d796a"}])
        usbTrack.stop()
        usbTrack.dispatchEvent(new Event("ended"))
        await waitFor(() => expect(openedStreams).toHaveLength(3))
        await waitFor(() =>
            expect(canvas.queryByRole("button", {name: "Switch camera"})).toBeNull()
        )
        await expect(await heading(canvasElement, "Take a photo holding your ID")).toBeVisible()
        await expect(liveCameras()).toBe(1)
        motion.moving = false
        await expect(await autoPhoto(canvasElement)).toBeVisible()
        await userEvent.click(canvas.getByRole("button", {name: "Use this photo"}))
        await waitFor(() => expect(submissions).toHaveLength(1))
        await expect(near(await photoColor(uploads[0].init.body as Blob), "#0d796a")).toBe(true)
    },
}

/** A webcam plugged in during the step brings the switch. */
export const HoldingWebcamPluggedIn: Story = {
    args: {kcContext: withHolding},
    beforeEach: () =>
        fakeCameraAndUploads(200, true, true, [{deviceId: "built-in", color: "#0d796a"}]),
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await throughScanovate(canvasElement)
        await expect(await canvas.findByRole("progressbar", {name: "Holding still"})).toBeVisible()
        await expect(canvas.queryByRole("button", {name: "Switch camera"})).toBeNull()
        plug([
            {deviceId: "built-in", color: "#0d796a"},
            {deviceId: "usb", color: "#8a2be2"},
        ])
        await userEvent.click(await canvas.findByRole("button", {name: "Switch camera"}))
        await waitFor(() => expect(openedStreams).toHaveLength(2))
        await expect(liveCameras()).toBe(1)
    },
}

/**
 * The document scan on phones and a tablet, over a light camera picture and a
 * dark one, with the realm's seal, the switch and the note of a try that
 * failed: the camera takes as much of the window as the frame the document
 * goes in allows, and what is laid over it reads and is in reach.
 */
function documentFullBleed(width: number, height: number, picture: Picture): Story {
    const url = picture === Picture.Bright ? FAKE_OCR_BRIGHT : FAKE_OCR
    return {
        ...held(width, height),
        args: {
            kcContext: {
                ...withRealmMark,
                message: {
                    type: "error" as const,
                    summary: "We couldn’t use the photos or the video. Please take them again.",
                },
                scanovate: {ocr: {url}, attemptsLeft: 2},
            },
        },
        beforeEach: DocumentStepOtherCamera.beforeEach,
        play: async ({canvasElement}) => {
            await expect([window.innerWidth, window.innerHeight]).toEqual([width, height])
            const frame = await scanovateFrame(canvasElement, url)
            await expectFillsWindow(canvasElement, ".scanovate-window")
            await expectSwitchInReach(
                await within(canvasElement).findByRole("button", {name: "Use the front camera"})
            )
            await expectFrameClearOfOverlays(canvasElement)
            await expectCameraAsFarAsTheFrameAllows(frame)
            await expectMarkHoldsItsContent(canvasElement)
            await expectSealAlone(canvasElement, sealSize(width, height))
        },
    }
}
export const DocumentFullBleed390x844Bright = documentFullBleed(390, 844, Picture.Bright)
export const DocumentFullBleed390x844Dark = documentFullBleed(390, 844, Picture.Dark)
export const DocumentFullBleed412x915Bright = documentFullBleed(412, 915, Picture.Bright)
export const DocumentFullBleed412x915Dark = documentFullBleed(412, 915, Picture.Dark)
export const DocumentFullBleed768x1024Bright = documentFullBleed(768, 1024, Picture.Bright)
export const DocumentFullBleed768x1024Dark = documentFullBleed(768, 1024, Picture.Dark)

/**
 * The realm's seal over the document scan on the narrowest phones, in English
 * and in Tagalog, whose title is longer: it is above Scanovate's title and
 * clear of the frame, the switch, the close button and the note. How far the
 * camera grows is left to the stories above: the fake title wraps on these
 * windows, and whether Scanovate's own does is unverified. A realm that puts
 * its mark at the bottom gets the seal at the top all the same.
 */
function documentSealOnNarrowPhone(
    width: number,
    height: number,
    url: string,
    loginCustomCss = REALM_MARK_CSS
): Story {
    return {
        ...held(width, height),
        args: {
            kcContext: {
                sequent: {loginCustomCss},
                message: {
                    type: "error" as const,
                    summary: "We couldn’t use the photos or the video. Please take them again.",
                },
                scanovate: {ocr: {url}, attemptsLeft: 2},
            },
        },
        beforeEach: DocumentStepOtherCamera.beforeEach,
        play: async ({canvasElement}) => {
            await expect([window.innerWidth, window.innerHeight]).toEqual([width, height])
            await scanovateFrame(canvasElement, url)
            await expectFillsWindow(canvasElement, ".scanovate-window")
            await expectFrameClearOfOverlays(canvasElement)
            await expectMarkHoldsItsContent(canvasElement)
            await expectSealAlone(canvasElement, sealSize(width, height))
        },
    }
}
export const DocumentSeal320x568 = documentSealOnNarrowPhone(320, 568, FAKE_OCR)
export const DocumentSeal320x568Tagalog = documentSealOnNarrowPhone(320, 568, FAKE_OCR_TAGALOG)
export const DocumentSeal360x740 = documentSealOnNarrowPhone(360, 740, FAKE_OCR)
export const DocumentSeal360x740Tagalog = documentSealOnNarrowPhone(360, 740, FAKE_OCR_TAGALOG)
export const DocumentSeal360x740RealmMarkAtTheBottom = documentSealOnNarrowPhone(
    360,
    740,
    FAKE_OCR,
    `${REALM_MARK_CSS} .sequent-auth .auth-fullscreen-brand { top: auto; bottom: 16px; }`
)
