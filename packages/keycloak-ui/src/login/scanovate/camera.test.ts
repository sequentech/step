// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {afterEach, describe, expect, it, vi} from "vitest"
import {CaptureStage} from "./types"
import {
    CAMERA_DETAIL_MAX,
    CameraChoice,
    CameraFacing,
    cameraCount,
    cameraUsed,
    canChooseCamera,
    chooseCamera,
    clearanceAround,
    FILL_CLEAR_BOTTOM,
    FILL_CLEAR_TOP,
    FILL_CLEAR_X,
    FILL_CLEARANCE,
    fillFrame,
    frameDevices,
    mirrorFrontCamera,
    mostCameras,
    otherFacing,
    shownCamera,
    startingFacing,
    storeFacing,
    storedFacing,
    touchesFrameCamera,
    unmirrorRearCamera,
    watchFrame,
    watchRearCamera,
    withFacing,
} from "./camera"

// What Scanovate's document page asks the browser for on a phone or tablet:
// the rear camera it found, and nothing but a rear camera.
const scanovateOpen = {
    video: {
        width: 1280,
        height: 720,
        facingMode: {exact: "environment"},
        deviceId: {exact: "rear-autofocus"},
    },
}
// How it looks at each camera first, to find one with autofocus.
const scanovateProbe = {video: {deviceId: "rear-autofocus"}}

function memory(initial: Record<string, string> = {}) {
    const values = new Map(Object.entries(initial))
    return {
        getItem: (key: string) => values.get(key) ?? null,
        setItem: (key: string, value: string) => void values.set(key, value),
    }
}

describe("withFacing", () => {
    it("leaves everything as Scanovate asks for the rear camera", () => {
        expect(withFacing(scanovateOpen, CameraFacing.Rear)).toBe(scanovateOpen)
        expect(withFacing(scanovateProbe, CameraFacing.Rear)).toBe(scanovateProbe)
    })

    it("asks for the front camera in place of the rear one, sharper at the same shape", () => {
        expect(withFacing(scanovateOpen, CameraFacing.Front)).toEqual({
            video: {width: {ideal: 1920}, height: {ideal: 1080}, facingMode: {ideal: "user"}},
        })
        // The rear camera is asked for as Scanovate asks.
        expect(withFacing(scanovateOpen, CameraFacing.Rear)).toEqual(scanovateOpen)
        // The page's own request is not changed.
        expect(scanovateOpen.video.deviceId).toEqual({exact: "rear-autofocus"})
    })

    it("leaves alone what names no side: the look at each camera, sound, nothing", () => {
        expect(withFacing(scanovateProbe, CameraFacing.Front)).toBe(scanovateProbe)
        const audio = {audio: true}
        expect(withFacing(audio, CameraFacing.Front)).toBe(audio)
        const any = {video: true}
        expect(withFacing(any, CameraFacing.Front)).toBe(any)
        expect(withFacing(undefined, CameraFacing.Front)).toBeUndefined()
    })
})

describe("the remembered choice", () => {
    it("is the rear camera until the voter's device says otherwise", () => {
        expect(storedFacing(memory())).toBe(CameraFacing.Rear)
        expect(storedFacing(memory({"sequent.scanovate.documentCamera": "sideways"}))).toBe(
            CameraFacing.Rear
        )
        expect(storedFacing(undefined)).toBe(CameraFacing.Rear)
    })

    it("starts with the camera the realm names", () => {
        expect(startingFacing("front")).toBe(CameraFacing.Front)
        expect(startingFacing("rear")).toBe(CameraFacing.Rear)
        // An authenticator that predates the setting sends nothing.
        expect(startingFacing(undefined)).toBe(CameraFacing.Rear)
        expect(startingFacing("sideways")).toBe(CameraFacing.Rear)

        expect(storedFacing(memory(), CameraFacing.Front)).toBe(CameraFacing.Front)
        expect(storedFacing(undefined, CameraFacing.Front)).toBe(CameraFacing.Front)
        expect(
            storedFacing(
                memory({"sequent.scanovate.documentCamera": "sideways"}),
                CameraFacing.Front
            )
        ).toBe(CameraFacing.Front)
    })

    it("lets the choice made on the device win over the realm's", () => {
        const storage = memory()
        storeFacing(storage, CameraFacing.Rear)
        expect(storedFacing(storage, CameraFacing.Front)).toBe(CameraFacing.Rear)
        storeFacing(storage, CameraFacing.Front)
        expect(storedFacing(storage, CameraFacing.Rear)).toBe(CameraFacing.Front)
    })

    it("keeps the holding photo's camera apart from the document scan's", () => {
        const storage = memory()
        // A selfie: the front camera until one is chosen on the device.
        expect(storedFacing(storage, CameraFacing.Front, CameraChoice.Holding)).toBe(
            CameraFacing.Front
        )
        storeFacing(storage, CameraFacing.Rear, CameraChoice.Holding)
        expect(storedFacing(storage, CameraFacing.Front, CameraChoice.Holding)).toBe(
            CameraFacing.Rear
        )
        // The document scan's choice is its own.
        expect(storedFacing(storage, CameraFacing.Front)).toBe(CameraFacing.Front)
        storeFacing(storage, CameraFacing.Front)
        expect(storedFacing(storage, CameraFacing.Front, CameraChoice.Holding)).toBe(
            CameraFacing.Rear
        )
    })

    it("is kept on the device", () => {
        const storage = memory()
        storeFacing(storage, CameraFacing.Front)
        expect(storedFacing(storage)).toBe(CameraFacing.Front)
        storeFacing(storage, otherFacing(CameraFacing.Front))
        expect(storedFacing(storage)).toBe(CameraFacing.Rear)
        expect(otherFacing(CameraFacing.Rear)).toBe(CameraFacing.Front)
    })

    it("survives a browser that refuses storage", () => {
        const refusing = {
            getItem: () => {
                throw new Error("denied")
            },
            setItem: () => {
                throw new Error("denied")
            },
        }
        expect(storedFacing(refusing)).toBe(CameraFacing.Rear)
        expect(storedFacing(refusing, CameraFacing.Front)).toBe(CameraFacing.Front)
        expect(() => storeFacing(refusing, CameraFacing.Front)).not.toThrow()
        expect(() => storeFacing(undefined, CameraFacing.Front)).not.toThrow()
    })
})

describe("canChooseCamera", () => {
    const page = "https://portal.example.test/realms/event/login-actions/registration"

    it("is for a Scanovate page of the page's own origin", () => {
        expect(canChooseCamera("https://portal.example.test/biometric/ocr/?token=t", page)).toBe(
            true
        )
        expect(canChooseCamera("/biometric/ocr/?token=t", page)).toBe(true)
    })

    it("is not for another origin, whose page the browser keeps out of reach", () => {
        expect(canChooseCamera("https://ocr.example.test/?token=t", page)).toBe(false)
        expect(canChooseCamera("http://portal.example.test/biometric/ocr/", page)).toBe(false)
        expect(canChooseCamera("https://", page)).toBe(false)
    })
})

describe("cameraCount", () => {
    const device = (kind: MediaDeviceKind) => ({kind}) as MediaDeviceInfo

    it("counts the cameras among the devices the browser lists", async () => {
        const two = {
            enumerateDevices: async () => [
                device("videoinput"),
                device("audioinput"),
                device("videoinput"),
            ],
        }
        expect(await cameraCount(two)).toBe(2)
    })

    it("is none where the browser lists nothing or refuses", async () => {
        expect(await cameraCount(undefined)).toBe(0)
        expect(
            await cameraCount({
                enumerateDevices: async () => {
                    throw new DOMException("denied", "NotAllowedError")
                },
            })
        ).toBe(0)
    })
})

describe("mostCameras", () => {
    const lists = (cameras: number) => ({
        enumerateDevices: async () =>
            Array.from({length: cameras}, () => ({kind: "videoinput"}) as MediaDeviceInfo),
    })

    it("is what the window that was allowed the camera is shown", async () => {
        // Safari lists every camera only to the frame that was allowed one:
        // this page is shown a single camera while Scanovate's page has two.
        expect(await mostCameras([lists(1), lists(2)])).toBe(2)
        expect(await mostCameras([lists(2), undefined])).toBe(2)
    })

    it("is none with nowhere to look", async () => {
        expect(await mostCameras([])).toBe(0)
        expect(await mostCameras([undefined])).toBe(0)
    })
})

describe("frameDevices", () => {
    it("is the camera access of the page the frame shows", () => {
        const {target, mediaDevices} = frameWindow()
        expect(frameDevices({contentWindow: target})).toBe(mediaDevices)
    })

    it("is nothing for no frame, or one out of reach", () => {
        expect(frameDevices(null)).toBeUndefined()
        expect(frameDevices({contentWindow: null})).toBeUndefined()
        const closed = {
            get navigator(): Navigator {
                throw new DOMException("cross-origin", "SecurityError")
            },
        } as unknown as Window
        expect(frameDevices({contentWindow: closed})).toBeUndefined()
    })
})

function frameWindow() {
    const getUserMedia = vi.fn(
        async (_constraints?: MediaStreamConstraints) =>
            ({getVideoTracks: () => []}) as unknown as MediaStream
    )
    const mediaDevices = {getUserMedia}
    return {target: {navigator: {mediaDevices}} as unknown as Window, getUserMedia, mediaDevices}
}

type FakeCameraTrack = {facingMode?: string; label?: string; zoom?: {max: number}}

// The frames the tests open, closed after each test.
const openPages: {frame: HTMLIFrameElement; opened: MediaStream[]}[] = []
afterEach(() => {
    for (const {frame, opened} of openPages.splice(0)) {
        opened.forEach((stream) => stream.getTracks().forEach((track) => track.stop()))
        frame.remove()
    }
})

const outOfReach = {
    get navigator(): Navigator {
        throw new DOMException("Blocked a frame", "SecurityError")
    },
    get document(): Document {
        throw new DOMException("Blocked a frame", "SecurityError")
    },
} as unknown as Window

/**
 * A page of this origin in a frame, whose camera access opens a camera that
 * delivers real frames and reports itself as `camera` says.
 */
function framePage(camera: FakeCameraTrack, picture: [number, number] = [8, 8]) {
    const frame = document.createElement("iframe")
    document.body.append(frame)
    const target = frame.contentWindow!
    const zoomed: (MediaTrackConstraints | undefined)[] = []
    const opened: MediaStream[] = []
    openPages.push({frame, opened})
    target.navigator.mediaDevices.getUserMedia = async () => {
        const canvas = document.createElement("canvas")
        ;[canvas.width, canvas.height] = picture
        canvas.getContext("2d")!.fillRect(0, 0, 8, 8)
        const stream = canvas.captureStream(5)
        const [track] = stream.getVideoTracks()
        Object.defineProperty(track, "label", {value: camera.label ?? ""})
        track.getSettings = () => ({facingMode: camera.facingMode})
        track.getCapabilities = () =>
            ({...(camera.zoom === undefined ? {} : {zoom: camera.zoom})}) as MediaTrackCapabilities
        track.getConstraints = () => ({})
        track.applyConstraints = async (constraints) => {
            zoomed.push(constraints)
        }
        opened.push(stream)
        return stream
    }
    const show = (stream: MediaStream) => {
        const video = target.document.createElement("video")
        target.document.body.append(video)
        video.srcObject = stream
        return video
    }
    const flipped = (video: HTMLVideoElement) => {
        const transform = target.getComputedStyle(video).transform
        return transform !== "none" && new DOMMatrixReadOnly(transform).a < 0
    }
    return {frame, target, zoomed, opened, show, flipped}
}

/**
 * Scanovate's document page as it shows the camera: the video in a box, with
 * the canvas it takes the photo with and the frame the document goes in.
 */
function scanovateView(page: ReturnType<typeof framePage>) {
    const shown = page.target.document
    const box = shown.createElement("div")
    box.className = "video-container"
    box.setAttribute(
        "style",
        "position: relative; width: 300px; height: 200px; margin-left: 40px; border-left: 6px solid"
    )
    const video = shown.createElement("video")
    video.className = "video-element"
    video.setAttribute("style", "transform: rotate(0deg); width: 300px; height: 200px")
    const canvas = shown.createElement("canvas")
    canvas.className = "capture-canvas"
    canvas.setAttribute(
        "style",
        "position: absolute; right: 10px; bottom: 10px; width: 40px; height: 20px"
    )
    const card = shown.createElement("div")
    card.className = "frame-overlay"
    card.setAttribute(
        "style",
        "position: absolute; left: 20px; top: 30px; width: 120px; height: 80px; transform: translateX(-10px)"
    )
    card.textContent = "Place Card Here"
    box.append(video, canvas, card)
    shown.body.append(box)
    return {box, video, canvas, card}
}

/** Whether an element shows turned over, left for right, by itself or by what it is in. */
function turned(element: Element): boolean {
    const view = element.ownerDocument.defaultView!
    let over = false
    for (let at: Element | null = element; at !== null; at = at.parentElement) {
        const style = view.getComputedStyle(at)
        if (style.transform !== "none" && new DOMMatrixReadOnly(style.transform).a < 0) over = !over
        if (style.scale !== "none" && Number.parseFloat(style.scale) < 0) over = !over
    }
    return over
}

function where(element: Element): number[] {
    const box = element.getBoundingClientRect()
    return [box.left, box.top, box.width, box.height].map(Math.round)
}

type Size = [width: number, height: number]

/**
 * Scanovate's document page in a window `size` big, with a camera `camera`
 * big fitted into it whole, in its middle, as the page lays it out, and the
 * frame the document goes in, `card` big, in the middle of the camera.
 */
async function fittedCamera(side: FakeCameraTrack, size: Size, camera: Size, card: Size) {
    const page = framePage(side)
    const [width, height] = size
    page.frame.setAttribute("style", `width: ${width}px; height: ${height}px; border: 0`)
    page.target.document.body.style.margin = "0"
    const view = scanovateView(page)
    const fit = Math.min(width / camera[0], height / camera[1])
    const shown: Size = [camera[0] * fit, camera[1] * fit]
    view.box.setAttribute(
        "style",
        `position: absolute; left: ${(width - shown[0]) / 2}px; top: ${(height - shown[1]) / 2}px; width: ${shown[0]}px; height: ${shown[1]}px`
    )
    view.video.setAttribute(
        "style",
        `display: block; transform: rotate(0deg); width: ${shown[0]}px; height: ${shown[1]}px`
    )
    view.card.setAttribute(
        "style",
        `position: absolute; left: ${(shown[0] - card[0]) / 2}px; top: ${(shown[1] - card[1]) / 2}px; width: ${card[0]}px; height: ${card[1]}px`
    )
    view.video.srcObject = await page.target.navigator.mediaDevices.getUserMedia(scanovateOpen)
    return {page, ...view, shown}
}

/** Scanovate's document page's profiles: the frame's scale and the title's top. */
const PROFILES = {mobile: {scale: 0.9, title: 60}, desktop: {scale: 0.75, title: 20}}
type Profile = keyof typeof PROFILES

/**
 * Draws Scanovate's overlay as its page does: a shade over the picture shown,
 * with a hole the passport goes in, stroked white, in the window's middle.
 */
function drawOverlay(canvas: HTMLCanvasElement, picture: Size, profile: Profile) {
    const view = canvas.ownerDocument.defaultView!
    const fit = Math.min(view.innerWidth / picture[0], view.innerHeight / picture[1])
    const cw = Math.floor(Math.min(picture[0] * fit, view.innerWidth) + 1)
    const ch = Math.floor(Math.min(picture[1] * fit, view.innerHeight) + 1)
    canvas.width = cw
    canvas.height = ch
    Object.assign(canvas.style, {
        position: "absolute",
        left: `${(view.innerWidth - cw) / 2}px`,
        top: `${(view.innerHeight - ch) / 2}px`,
        width: `${cw}px`,
        height: `${ch}px`,
    })
    const k = PROFILES[profile].scale
    const fw = cw * k
    const fh = Math.min(cw / 1.42, ch) * k
    const context = canvas.getContext("2d")!
    context.clearRect(0, 0, cw, ch)
    context.fillStyle = "rgba(0, 0, 0, 0.7)"
    context.fillRect(0, 0, cw, ch)
    context.beginPath()
    context.roundRect((cw - fw) / 2, (ch - fh) / 2, fw, fh, 20)
    context.globalCompositeOperation = "destination-out"
    context.fill()
    context.globalCompositeOperation = "source-over"
    context.strokeStyle = "#fff"
    context.lineWidth = 3
    context.stroke()
}

/** Where the white line round the hole in Scanovate's overlay shows in the window. */
function drawnFrame(canvas: HTMLCanvasElement): DOMRect {
    const context = canvas.getContext("2d")!
    const ends = (data: Uint8ClampedArray) => {
        const white: number[] = []
        for (let at = 0; at < data.length / 4; at++) {
            if (data[at * 4 + 3] > 200 && data[at * 4] > 200) white.push(at)
        }
        return [white[0], white[white.length - 1] + 1]
    }
    const [left, right] = ends(
        context.getImageData(0, Math.floor(canvas.height / 2), canvas.width, 1).data
    )
    const [top, bottom] = ends(
        context.getImageData(Math.floor(canvas.width / 2), 0, 1, canvas.height).data
    )
    const rect = canvas.getBoundingClientRect()
    const x = (at: number) => rect.left + (at / canvas.width) * rect.width
    const y = (at: number) => rect.top + (at / canvas.height) * rect.height
    return new DOMRect(
        Math.min(x(left), x(right)),
        y(top),
        Math.abs(x(right) - x(left)),
        y(bottom) - y(top)
    )
}

/**
 * Scanovate's real document page in a window `size` big, as its bundle lays
 * it out: the video filling the window, contained, from a 1280x720 camera; its
 * overlay canvas; and its close button, title, instruction, sweeping line and
 * hidden card animation, all in the video's box.
 */
async function realScanovatePage(
    size: Size,
    profile: Profile = "mobile",
    side: FakeCameraTrack = {facingMode: "environment"}
) {
    const picture: Size = [1280, 720]
    const page = framePage(side, picture)
    page.frame.setAttribute("style", `width: ${size[0]}px; height: ${size[1]}px; border: 0`)
    const shown = page.target.document
    shown.body.style.margin = "0"
    const element = (tag: string, className: string, style: string) => {
        const made = shown.createElement(tag)
        made.className = className
        made.setAttribute("style", style)
        return made
    }
    const screenshot = element("div", "screenshot-container", "width: 100vw; height: 100vh")
    const box = element(
        "div",
        "video-container",
        "position: relative; width: 100%; height: 100%; display: flex; align-items: center; justify-content: center; background: #000"
    )
    const video = element(
        "video",
        "video-element",
        "width: 100vw; height: 100vh; object-fit: contain"
    ) as HTMLVideoElement
    const capture = element("canvas", "capture-canvas", "display: none")
    const close = element(
        "button",
        "close-button",
        "position: absolute; top: 10px; right: 0; width: 60px; padding: 1em; z-index: 10"
    )
    close.textContent = "X"
    const overlay = element("canvas", "overlay-canvas", "position: absolute") as HTMLCanvasElement
    const lineHolder = element("div", "", "")
    lineHolder.append(
        element("div", "vertical-line", "position: absolute; width: 3px; height: 100%")
    )
    const gif = element("img", "flip-card-gif", "display: none")
    const title = element(
        "div",
        "title",
        `position: absolute; top: ${PROFILES[profile].title}px; color: #fff; font-size: clamp(1rem, 3vw, 2.5rem)`
    )
    title.textContent = "Scan the photo page of your passport"
    const instruction = element(
        "div",
        "instruction_and_checkmark_holder",
        "position: absolute; color: #fff"
    )
    instruction.textContent = "Place Card Here"
    box.append(video, capture, close, overlay, lineHolder, gif, title, instruction)
    screenshot.append(box)
    shown.body.append(screenshot)
    video.srcObject = await page.target.navigator.mediaDevices.getUserMedia(scanovateOpen)
    const draw = () => drawOverlay(overlay, picture, profile)
    draw()
    return {page, box, video, overlay, close, title, instruction, draw}
}

/** Whether a box covers a whole window `size` big. */
function covers(element: Element, [width, height]: Size): boolean {
    const box = element.getBoundingClientRect()
    return (
        box.left <= 0.5 && box.top <= 0.5 && box.right >= width - 0.5 && box.bottom >= height - 0.5
    )
}

/** Whether a box's middle is within a pixel of `[x, y]`: the mirror moves its parts by whole pixels. */
function centredOn(element: Element, [x, y]: Size): boolean {
    const box = element.getBoundingClientRect()
    return (
        Math.abs(box.left + box.width / 2 - x) <= 1 && Math.abs(box.top + box.height / 2 - y) <= 1
    )
}

function scrolls(page: ReturnType<typeof framePage>): boolean {
    return page.target.getComputedStyle(page.target.document.documentElement).overflow !== "hidden"
}

/**
 * Where a part of the box is on the camera's picture, as fractions of the
 * picture shown: its left, top, width and height.
 */
function onPicture(part: Element, video: Element): number[] {
    const box = part.getBoundingClientRect()
    const picture = video.getBoundingClientRect()
    return [
        (box.left - picture.left) / picture.width,
        (box.top - picture.top) / picture.height,
        box.width / picture.width,
        box.height / picture.height,
    ]
}

/** How much of a window `size` big a box covers, from 0 to 1. */
function coverage(element: Element, [width, height]: Size): number {
    const box = element.getBoundingClientRect()
    const across = Math.max(0, Math.min(box.right, width) - Math.max(box.left, 0))
    const down = Math.max(0, Math.min(box.bottom, height) - Math.max(box.top, 0))
    return (across * down) / (width * height)
}

describe("chooseCamera", () => {
    it("has the frame's page open the front camera when it opens the rear one", async () => {
        const {target, getUserMedia, mediaDevices} = frameWindow()
        expect(chooseCamera(target, CameraFacing.Front)).toBe(true)
        await mediaDevices.getUserMedia(scanovateOpen)
        expect(getUserMedia).toHaveBeenLastCalledWith({
            video: {width: {ideal: 1920}, height: {ideal: 1080}, facingMode: {ideal: "user"}},
        })
        await mediaDevices.getUserMedia(scanovateProbe)
        expect(getUserMedia).toHaveBeenLastCalledWith(scanovateProbe)
    })

    it("changes the choice without wrapping the page's camera twice", async () => {
        const {target, getUserMedia, mediaDevices} = frameWindow()
        chooseCamera(target, CameraFacing.Front)
        const wrapped = mediaDevices.getUserMedia
        chooseCamera(target, CameraFacing.Rear)
        expect(mediaDevices.getUserMedia).toBe(wrapped)
        await mediaDevices.getUserMedia(scanovateOpen)
        expect(getUserMedia).toHaveBeenCalledTimes(1)
        expect(getUserMedia).toHaveBeenLastCalledWith(scanovateOpen)
    })

    it("tells which camera the scan opened: its side, its name and the zoom", async () => {
        const applyConstraints = vi.fn(async (_constraints: MediaTrackConstraints) => {})
        const track = {
            label: "Front Ultra Wide Camera",
            getSettings: () => ({zoom: 1, width: 1280, height: 720}),
            getCapabilities: () => ({
                zoom: {min: 1, max: 5},
                focusMode: ["continuous", "manual"],
                focusDistance: {min: 0.1, max: 1},
            }),
            getConstraints: () => ({}),
            applyConstraints,
        }
        const getUserMedia = vi.fn(
            async (_constraints?: MediaStreamConstraints) =>
                ({getVideoTracks: () => [track]}) as unknown as MediaStream
        )
        const mediaDevices = {getUserMedia}
        const target = {navigator: {mediaDevices}} as unknown as Window
        const report = vi.fn()
        expect(chooseCamera(target, CameraFacing.Front, report)).toBe(true)
        await mediaDevices.getUserMedia(scanovateOpen)
        expect(applyConstraints).toHaveBeenCalledTimes(1)
        expect(report).toHaveBeenCalledWith({
            facing: "front",
            label: "Front Ultra Wide Camera",
            zoomed: true,
            detail: "1280x720 zoom=1 zooms=1-5 focus=continuous,manual focusDistance=0.1-1",
        })
    })

    it("caps the camera's name it tells", async () => {
        const track = {label: "x".repeat(300), getSettings: () => ({facingMode: "environment"})}
        const getUserMedia = vi.fn(
            async (_constraints?: MediaStreamConstraints) =>
                ({getVideoTracks: () => [track]}) as unknown as MediaStream
        )
        const mediaDevices = {getUserMedia}
        const report = vi.fn()
        chooseCamera({navigator: {mediaDevices}} as unknown as Window, CameraFacing.Rear, report)
        await mediaDevices.getUserMedia(scanovateOpen)
        expect(report).toHaveBeenCalledWith({
            facing: "back",
            label: "x".repeat(100),
            zoomed: false,
            detail: "",
        })
    })

    it("says so when the frame cannot be reached or has no camera access", () => {
        expect(chooseCamera(outOfReach, CameraFacing.Front)).toBe(false)
        expect(chooseCamera({navigator: {}} as unknown as Window, CameraFacing.Front)).toBe(false)
        expect(chooseCamera(null, CameraFacing.Front)).toBe(false)
    })
})

describe("mirrorFrontCamera", () => {
    it("shows the front camera as a mirror by turning its box, the rest of the box as it was", async () => {
        const page = framePage({facingMode: "user", label: "Front Camera"})
        chooseCamera(page.target, CameraFacing.Front)
        const {video, canvas, card} = scanovateView(page)
        video.srcObject = await page.target.navigator.mediaDevices.getUserMedia(scanovateOpen)
        const before = [video, canvas, card].map(where)
        expect(turned(video)).toBe(false)
        mirrorFrontCamera(page.target)
        expect(turned(video)).toBe(true)
        // Not by a transform of the video's own, which Safari can drop once the camera plays.
        expect(page.target.getComputedStyle(video).transform).toBe("none")
        expect(turned(card)).toBe(false)
        expect(turned(canvas)).toBe(false)
        expect([video, canvas, card].map(where)).toEqual(before)
        // Over the page's own mirror too, which would otherwise turn it back.
        video.style.transform = "rotate(0deg) scaleX(-1)"
        video.style.transformOrigin = "0px 0px"
        mirrorFrontCamera(page.target)
        expect(turned(video)).toBe(true)
        expect([video, canvas, card].map(where)).toEqual(before)
        expect(page.target.document.querySelectorAll("style")).toHaveLength(1)
    })

    it("keeps the mirror when the page shows the camera in a stream of its own", async () => {
        const page = framePage({facingMode: "user"})
        chooseCamera(page.target, CameraFacing.Front)
        const {video} = scanovateView(page)
        const opened = await page.target.navigator.mediaDevices.getUserMedia(scanovateOpen)
        video.srcObject = new MediaStream(opened.getVideoTracks())
        mirrorFrontCamera(page.target)
        expect(turned(video)).toBe(true)
    })

    it("turns the video itself where the page shows it with no box of its own", async () => {
        const page = framePage({facingMode: "user"})
        chooseCamera(page.target, CameraFacing.Front)
        const video = page.show(
            await page.target.navigator.mediaDevices.getUserMedia(scanovateOpen)
        )
        mirrorFrontCamera(page.target)
        expect(page.flipped(video)).toBe(true)
        video.style.transform = "none"
        expect(page.flipped(video)).toBe(true)
    })

    it("leaves a rear camera, a camera of no side, and a page with no camera chosen", async () => {
        for (const camera of [{facingMode: "environment"}, {label: "USB Camera"}]) {
            const page = framePage(camera)
            chooseCamera(page.target, CameraFacing.Front)
            const {box, video} = scanovateView(page)
            video.srcObject = await page.target.navigator.mediaDevices.getUserMedia(scanovateOpen)
            mirrorFrontCamera(page.target)
            expect(turned(video)).toBe(false)
            expect(page.target.getComputedStyle(box).scale).toBe("none")
        }
        const page = framePage({facingMode: "user"})
        const {video} = scanovateView(page)
        video.srcObject = await page.target.navigator.mediaDevices.getUserMedia(scanovateOpen)
        mirrorFrontCamera(page.target)
        expect(turned(video)).toBe(false)
    })

    it("puts the box back as it was when the page shows another camera", async () => {
        const page = framePage({facingMode: "user"})
        chooseCamera(page.target, CameraFacing.Front)
        const {box, video, canvas, card} = scanovateView(page)
        const before = [video, canvas, card].map(where)
        video.srcObject = await page.target.navigator.mediaDevices.getUserMedia(scanovateOpen)
        mirrorFrontCamera(page.target)
        const rear = framePage({facingMode: "environment"})
        video.srcObject = await rear.target.navigator.mediaDevices.getUserMedia(scanovateOpen)
        mirrorFrontCamera(page.target)
        expect(turned(video)).toBe(false)
        for (const element of [box, canvas, card]) {
            expect(page.target.getComputedStyle(element).scale).toBe("none")
            expect(page.target.getComputedStyle(element).translate).toBe("none")
        }
        expect([video, canvas, card].map(where)).toEqual(before)
    })

    it("does nothing in a frame out of reach or with nothing chosen", () => {
        expect(() => mirrorFrontCamera(outOfReach)).not.toThrow()
        expect(() => mirrorFrontCamera(null)).not.toThrow()
        const page = framePage({facingMode: "user"})
        mirrorFrontCamera(page.target)
        expect(page.target.document.querySelector("style")).toBeNull()
    })
})

describe("the front camera's field in the frame's page", () => {
    it("zooms a front camera that can zoom in to a normal field", async () => {
        const wide = framePage({
            facingMode: "user",
            label: "Front Ultra Wide Camera",
            zoom: {max: 10},
        })
        const phone = framePage({facingMode: "user", label: "Front Camera", zoom: {max: 10}})
        for (const page of [wide, phone]) chooseCamera(page.target, CameraFacing.Front)
        await wide.target.navigator.mediaDevices.getUserMedia(scanovateOpen)
        await phone.target.navigator.mediaDevices.getUserMedia(scanovateOpen)
        // The document scan zooms any front camera that can: an ultra wide one,
        // and a phone's or Samsung's, whose names don't tell their field.
        expect(wide.zoomed).toEqual([{advanced: [{zoom: 2}]}])
        expect(phone.zoomed).toEqual([{advanced: [{zoom: 2}]}])
        for (const page of [wide, phone]) {
            page.opened.forEach((stream) => stream.getTracks().forEach((t) => t.stop()))
            page.frame.remove()
        }
    })
})

describe("watchFrame", () => {
    it("chooses the camera in every document the frame loads, until stopped", async () => {
        const first = frameWindow()
        const second = frameWindow()
        const frame = {contentWindow: first.target as Window | null}
        let tick = () => {}
        const cancel = vi.fn()
        const stop = watchFrame(frame, CameraFacing.Front, (callback) => {
            tick = callback
            return cancel
        })
        // The document that is there now, at once.
        await first.mediaDevices.getUserMedia(scanovateOpen)
        expect(first.getUserMedia).toHaveBeenLastCalledWith({
            video: {width: {ideal: 1920}, height: {ideal: 1080}, facingMode: {ideal: "user"}},
        })
        // The page the frame then loads has a window of its own.
        frame.contentWindow = second.target
        tick()
        await second.mediaDevices.getUserMedia(scanovateOpen)
        expect(second.getUserMedia).toHaveBeenLastCalledWith({
            video: {width: {ideal: 1920}, height: {ideal: 1080}, facingMode: {ideal: "user"}},
        })
        frame.contentWindow = null
        expect(() => tick()).not.toThrow()
        stop()
        expect(cancel).toHaveBeenCalledOnce()
    })

    it("fills the frame with the front camera's mirror", async () => {
        const {page, video, card} = await fittedCamera(
            {facingMode: "user"},
            [720, 936],
            [720, 1280],
            [452, 318]
        )
        const stop = watchFrame({contentWindow: page.target}, CameraFacing.Front, () => () => {})
        expect(turned(video)).toBe(true)
        expect(turned(card)).toBe(false)
        expect(covers(video, [720, 936])).toBe(true)
        expect(centredOn(card, [360, 468])).toBe(true)
        stop()
    })
})

describe("cameraUsed", () => {
    it("tells only the camera's size, zoom and focus, capped", () => {
        const track = {
            label: "camera2 1, facing front",
            getSettings: () => ({facingMode: "user", width: 1920, height: 1080, deviceId: "x"}),
            getCapabilities: () =>
                ({focusMode: Array(100).fill("continuous")}) as unknown as MediaTrackCapabilities,
        }
        const {detail} = cameraUsed(track, false)
        expect(detail.startsWith("1920x1080 focus=continuous,")).toBe(true)
        expect(detail.length).toBeLessThanOrEqual(CAMERA_DETAIL_MAX)
        expect(detail).toMatch(/^[\w .,=:-]*$/)
    })
})

describe("unmirrorRearCamera", () => {
    // What Scanovate's page puts on its video where it thinks it is on a laptop.
    const laptopMirror = "rotate(0deg) scaleX(-1)"

    it("shows a rear camera as it sees, over the page's laptop mirror", async () => {
        for (const camera of [{facingMode: "environment"}, {label: "camera2 0, facing back"}]) {
            const page = framePage(camera)
            const {video, canvas, card} = scanovateView(page)
            video.srcObject = await page.target.navigator.mediaDevices.getUserMedia(scanovateOpen)
            const before = [video, canvas, card].map(where)
            video.style.transform = laptopMirror
            expect(turned(video)).toBe(true)
            unmirrorRearCamera(page.target)
            expect(turned(video)).toBe(false)
            expect(turned(card)).toBe(false)
            expect(turned(canvas)).toBe(false)
            expect([video, canvas, card].map(where)).toEqual(before)
            expect(page.target.document.querySelectorAll("style")).toHaveLength(1)
        }
    })

    it("keeps the page's mirror on a webcam of no side and on a front camera", async () => {
        for (const camera of [{label: "FaceTime HD Camera"}, {facingMode: "user"}]) {
            const page = framePage(camera)
            const {video} = scanovateView(page)
            video.srcObject = await page.target.navigator.mediaDevices.getUserMedia(scanovateOpen)
            video.style.transform = laptopMirror
            unmirrorRearCamera(page.target)
            expect(turned(video)).toBe(true)
        }
    })

    it("leaves the page's camera access as it is", async () => {
        const page = framePage({facingMode: "environment"})
        const open = page.target.navigator.mediaDevices.getUserMedia
        const {video} = scanovateView(page)
        video.srcObject = await open(scanovateOpen)
        unmirrorRearCamera(page.target)
        expect(page.target.navigator.mediaDevices.getUserMedia).toBe(open)
    })

    it("does nothing in a frame out of reach or with none", () => {
        expect(() => unmirrorRearCamera(outOfReach)).not.toThrow()
        expect(() => unmirrorRearCamera(null)).not.toThrow()
    })
})

describe("watchRearCamera", () => {
    it("unmirrors the rear camera in every document the frame loads, until stopped", async () => {
        const first = framePage({facingMode: "environment"})
        const second = framePage({facingMode: "environment"})
        const frame = {contentWindow: first.target as Window | null}
        let tick = () => {}
        const cancel = vi.fn()
        const stop = watchRearCamera(frame, (callback) => {
            tick = callback
            return cancel
        })
        const {video} = scanovateView(second)
        video.srcObject = await second.target.navigator.mediaDevices.getUserMedia(scanovateOpen)
        video.style.transform = "rotate(0deg) scaleX(-1)"
        frame.contentWindow = second.target
        tick()
        expect(turned(video)).toBe(false)
        frame.contentWindow = null
        expect(() => tick()).not.toThrow()
        stop()
        expect(cancel).toHaveBeenCalledOnce()
    })

    it("fills the frame with the rear camera", async () => {
        const {page, video} = await fittedCamera(
            {facingMode: "environment"},
            [720, 936],
            [720, 1280],
            [452, 318]
        )
        const stop = watchRearCamera({contentWindow: page.target}, () => () => {})
        expect(covers(video, [720, 936])).toBe(true)
        stop()
    })

    it("keeps the frame the document goes in clear of what it is told is over the camera", async () => {
        const {page, card} = await fittedCamera(
            {facingMode: "environment"},
            [412, 915],
            [720, 1280],
            [350, 246]
        )
        const stop = watchRearCamera(
            {contentWindow: page.target},
            () => () => {},
            () => ({top: 400, bottom: 300, side: 4})
        )
        const after = card.getBoundingClientRect()
        expect(after.top).toBeGreaterThanOrEqual(400 - 0.01)
        expect(after.bottom).toBeLessThanOrEqual(915 - 300 + 0.01)
        stop()
    })
})

describe("fillFrame", () => {
    // A camera held upright, as Scanovate's page shows it on a phone or tablet.
    const upright: Size = [720, 1280]
    const sideways: Size = [1280, 720]
    const rear = {facingMode: "environment"}

    it("fills the window with the camera, and the frame the document goes in grows with it", async () => {
        const {page, video, card, shown} = await fittedCamera(rear, [720, 936], upright, [452, 318])
        const before = card.getBoundingClientRect()
        expect(covers(video, [720, 936])).toBe(false)
        fillFrame(page.target)
        expect(covers(video, [720, 936])).toBe(true)
        const grown = video.getBoundingClientRect().width / shown[0]
        const after = card.getBoundingClientRect()
        expect(after.width / before.width).toBeCloseTo(grown, 2)
        expect(centredOn(card, [360, 468])).toBe(true)
        expect(after.top).toBeGreaterThanOrEqual(FILL_CLEAR_TOP)
        expect(after.bottom).toBeLessThanOrEqual(936 - FILL_CLEAR_BOTTOM)
        // What spills out of the window does not make it scroll.
        expect(scrolls(page)).toBe(false)
        expect(page.target.document.querySelectorAll("style")).toHaveLength(1)
    })

    it("grows the camera only as far as the frame the document goes in keeps clear of the page's title above it and the window's bottom", async () => {
        const {page, video, card, shown} = await fittedCamera(
            rear,
            [1152, 512],
            sideways,
            [400, 300]
        )
        fillFrame(page.target)
        const after = card.getBoundingClientRect()
        expect(after.top).toBeCloseTo(FILL_CLEAR_TOP, 0)
        expect(after.bottom).toBeCloseTo(512 - FILL_CLEAR_BOTTOM, 0)
        const width = video.getBoundingClientRect().width
        expect(width).toBeGreaterThan(shown[0] + 50)
        expect(width).toBeLessThan(1152)
        expect(centredOn(card, [576, (FILL_CLEAR_TOP + 512 - FILL_CLEAR_BOTTOM) / 2])).toBe(true)
    })

    it("keeps the camera whole in a large window held sideways when the frame the document goes in keeps it from covering the window", async () => {
        const {page, box, video, card} = await fittedCamera(rear, [1480, 924], sideways, [400, 760])
        fillFrame(page.target)
        expect(covers(video, [1480, 924])).toBe(false)
        const shown = box.getBoundingClientRect()
        expect(shown.height).toBeLessThan(924)
        expect(shown.top).toBeGreaterThanOrEqual(-0.5)
        expect(shown.bottom).toBeLessThanOrEqual(924 + 0.5)
        const after = card.getBoundingClientRect()
        expect(after.bottom).toBeLessThanOrEqual(924 - FILL_CLEAR_BOTTOM + 0.5)
    })

    it("does not measure a line sweeping across the camera as the frame the document goes in", async () => {
        const plain = await fittedCamera(rear, [720, 936], upright, [452, 318])
        fillFrame(plain.page.target)
        const lined = await fittedCamera(rear, [720, 936], upright, [452, 318])
        const line = lined.page.target.document.createElement("div")
        line.className = "moving_line"
        line.setAttribute(
            "style",
            "position: absolute; left: 0; top: 4px; width: 100%; height: 3px"
        )
        lined.box.append(line)
        fillFrame(lined.page.target)
        expect([lined.video, lined.card].map(where)).toEqual([plain.video, plain.card].map(where))
    })

    it("keeps the frame the document goes in clear of what is laid over the camera", async () => {
        const {page, card} = await fittedCamera(rear, [412, 915], upright, [350, 246])
        const clearance = {top: 300, bottom: 200, side: 10}
        fillFrame(page.target, clearance)
        const after = card.getBoundingClientRect()
        expect(after.top).toBeGreaterThanOrEqual(300 - 0.01)
        expect(after.bottom).toBeLessThanOrEqual(915 - 200 + 0.01)
        expect(after.left).toBeGreaterThanOrEqual(10 - 0.01)
        expect(after.right).toBeLessThanOrEqual(412 - 10 + 0.01)
    })

    it("grows the camera only as far as the frame the document goes in keeps clear of the window's sides", async () => {
        const {page, video, card} = await fittedCamera(rear, [360, 720], upright, [340, 214])
        fillFrame(page.target)
        const after = card.getBoundingClientRect()
        expect(after.left).toBeCloseTo(FILL_CLEAR_X, 0)
        expect(after.right).toBeCloseTo(360 - FILL_CLEAR_X, 0)
        const shown = video.getBoundingClientRect()
        expect(shown.width).toBeGreaterThan(360)
        expect(shown.height).toBeLessThan(720)
        expect(centredOn(card, [180, 360])).toBe(true)
    })

    it("shows the camera smaller, the frame the document goes in with it, when the frame doesn't fit its clearances as the page fits it", async () => {
        const {page, video, card, shown} = await fittedCamera(
            rear,
            [1152, 512],
            sideways,
            [400, 380]
        )
        const before = onPicture(card, video)
        fillFrame(page.target)
        const after = card.getBoundingClientRect()
        expect(after.top).toBeCloseTo(FILL_CLEAR_TOP, 0)
        expect(after.bottom).toBeCloseTo(512 - FILL_CLEAR_BOTTOM, 0)
        expect(video.getBoundingClientRect().width).toBeLessThan(shown[0])
        onPicture(card, video).forEach((share, index) =>
            expect(share).toBeCloseTo(before[index], 6)
        )
    })

    it("moves a camera that already fills the window when the frame the document goes in is not clear as the page laid it out", async () => {
        const {page, video, card} = await fittedCamera(rear, [667, 375], sideways, [399, 281])
        const before = onPicture(card, video)
        fillFrame(page.target)
        const after = card.getBoundingClientRect()
        expect(after.top).toBeGreaterThanOrEqual(FILL_CLEAR_TOP - 0.01)
        expect(after.bottom).toBeLessThanOrEqual(375 - FILL_CLEAR_BOTTOM + 0.01)
        onPicture(card, video).forEach((share, index) =>
            expect(share).toBeCloseTo(before[index], 6)
        )
    })

    it("leaves a camera that already fills the window", async () => {
        const {page, box} = await fittedCamera(rear, [360, 640], upright, [300, 211])
        fillFrame(page.target)
        expect(page.target.getComputedStyle(box).scale).toBe("none")
        expect(page.target.getComputedStyle(box).translate).toBe("none")
    })

    it("fills the window with the front camera's mirror, the frame the document goes in as it reads", async () => {
        const {page, video, canvas, card} = await fittedCamera(
            {facingMode: "user"},
            [720, 936],
            upright,
            [452, 318]
        )
        chooseCamera(page.target, CameraFacing.Front)
        mirrorFrontCamera(page.target)
        fillFrame(page.target)
        expect(turned(video)).toBe(true)
        expect(turned(card)).toBe(false)
        expect(turned(canvas)).toBe(false)
        expect(covers(video, [720, 936])).toBe(true)
        expect(centredOn(card, [360, 468])).toBe(true)
    })

    it("fills the window over a shade the page lays over the whole camera", async () => {
        const {page, box, video} = await fittedCamera(rear, [720, 936], upright, [452, 318])
        const shade = page.target.document.createElement("div")
        shade.setAttribute("style", "position: absolute; inset: 0")
        box.append(shade)
        fillFrame(page.target)
        expect(covers(video, [720, 936])).toBe(true)
    })

    it("follows the page when it fits the camera again, and stays put while it doesn't", async () => {
        const {page, box, video, card} = await fittedCamera(rear, [720, 936], upright, [452, 318])
        fillFrame(page.target)
        const filled = [video, card].map(where)
        fillFrame(page.target)
        fillFrame(page.target)
        expect([video, card].map(where)).toEqual(filled)
        // The window gets lower, as when a phone's toolbar shows, and the page fits the camera again.
        page.frame.style.height = "856px"
        const fit = 856 / 1280
        box.style.left = `${(720 - 720 * fit) / 2}px`
        box.style.top = "0px"
        box.style.width = `${720 * fit}px`
        box.style.height = "856px"
        video.style.width = `${720 * fit}px`
        video.style.height = "856px"
        card.style.left = `${(720 * fit - 452) / 2}px`
        card.style.top = `${(856 - 318) / 2}px`
        fillFrame(page.target)
        fillFrame(page.target)
        expect(covers(video, [720, 856])).toBe(true)
        expect(centredOn(card, [360, 428])).toBe(true)
    })

    // Phones and tablets held both ways: the frame the document goes in is
    // sized as Scanovate's page draws it, most of the camera's width and in
    // the shape of a passport's page (ID-3).
    const windows: Size[] = [
        [320, 568],
        [360, 740],
        [390, 844],
        [412, 915],
        [768, 1024],
        [820, 1180],
        [568, 320],
        [844, 390],
        [915, 412],
        [1024, 768],
        [1180, 820],
    ]
    const passport = 1.42

    it("keeps the frame the document goes in on the same part of the camera's picture in every window", async () => {
        for (const size of windows) {
            const camera = size[0] < size[1] ? upright : sideways
            const fit = Math.min(size[0] / camera[0], size[1] / camera[1])
            const across = Math.min(camera[0] * fit * 0.85, camera[1] * fit * 0.75 * passport)
            const {page, video, card} = await fittedCamera(rear, size, camera, [
                across,
                across / passport,
            ])
            const before = onPicture(card, video)
            fillFrame(page.target)
            const after = onPicture(card, video)
            // The frame's scale on the camera's picture is 1: Scanovate takes the
            // document as many pixels big as before, however big it is shown.
            expect(after[2] / before[2], `${size}`).toBeCloseTo(1, 6)
            expect(after[3] / before[3], `${size}`).toBeCloseTo(1, 6)
            expect(after[0], `${size}`).toBeCloseTo(before[0], 6)
            expect(after[1], `${size}`).toBeCloseTo(before[1], 6)
            const drawn = card.getBoundingClientRect()
            expect(drawn.left, `${size}`).toBeGreaterThanOrEqual(FILL_CLEAR_X - 0.01)
            expect(drawn.right, `${size}`).toBeLessThanOrEqual(size[0] - FILL_CLEAR_X + 0.01)
            // A camera that covers the window is never moved in from its
            // edges to keep the frame under the title's clearance: the frame
            // then stays where it is in the window, wholly in it.
            const box = video.parentElement!.getBoundingClientRect()
            const coversDown = box.top <= 0.5 && box.bottom >= size[1] - 0.5
            const clearTop = coversDown ? 0 : FILL_CLEAR_TOP
            const clearBottom = coversDown ? 0 : FILL_CLEAR_BOTTOM
            expect(drawn.top, `${size}`).toBeGreaterThanOrEqual(clearTop - 0.01)
            expect(drawn.bottom, `${size}`).toBeLessThanOrEqual(size[1] - clearBottom + 0.01)
            expect(coverage(video, size), `${size}`).toBeGreaterThan(0.5)
        }
    })

    it("fades the camera into black under the overlays, and leaves the page black where it doesn't reach", async () => {
        const {page, box, video, card} = await fittedCamera(rear, [412, 915], upright, [350, 246])
        fillFrame(page.target)
        const style = page.target.getComputedStyle(video)
        expect(style.maskImage || style.getPropertyValue("-webkit-mask-image")).toContain(
            "linear-gradient"
        )
        const shown = page.target.document
        for (const black of [box, shown.documentElement, shown.body]) {
            expect(page.target.getComputedStyle(black).backgroundColor).toBe("rgb(0, 0, 0)")
        }
        // The frame has a dark edge, so that its line shows over a bright picture.
        expect(page.target.getComputedStyle(card).outlineStyle).toBe("solid")
        expect(page.target.getComputedStyle(video).outlineStyle).toBe("none")
    })

    it("puts the box back as it was when the camera goes", async () => {
        const {page, box, video, card} = await fittedCamera(rear, [720, 936], upright, [452, 318])
        const before = where(card)
        fillFrame(page.target)
        video.srcObject = null
        fillFrame(page.target)
        expect(page.target.getComputedStyle(box).scale).toBe("none")
        expect(page.target.getComputedStyle(box).translate).toBe("none")
        expect(where(card)).toEqual(before)
        expect(scrolls(page)).toBe(true)
        expect(page.target.getComputedStyle(card).outlineStyle).toBe("none")
        expect(page.target.getComputedStyle(video).maskImage ?? "none").toBe("none")
    })

    it("leaves a box with no camera in it, and a camera with no box of its own", async () => {
        const page = framePage(rear)
        page.frame.setAttribute("style", "width: 720px; height: 936px; border: 0")
        const {box} = scanovateView(page)
        fillFrame(page.target)
        expect(page.target.getComputedStyle(box).scale).toBe("none")
        box.remove()
        const video = page.show(
            await page.target.navigator.mediaDevices.getUserMedia(scanovateOpen)
        )
        video.setAttribute("style", "width: 100px; height: 178px")
        fillFrame(page.target)
        expect(page.target.getComputedStyle(page.target.document.body).scale).toBe("none")
        expect(page.target.getComputedStyle(video).scale).toBe("none")
        expect(scrolls(page)).toBe(true)
    })

    it("does nothing in a frame out of reach or with none", () => {
        expect(() => fillFrame(outOfReach)).not.toThrow()
        expect(() => fillFrame(null)).not.toThrow()
    })
})

describe("fillFrame on Scanovate's real page in a kiosk tablet held sideways", () => {
    const tablet: Size = [1480, 924]
    const fillOf = (page: ReturnType<typeof framePage>, box: Element) => {
        const style = page.target.getComputedStyle(box)
        return [style.scale, style.translate]
    }

    it("keeps the camera covering the window, with no band above it", async () => {
        const {page, box, video} = await realScanovatePage(tablet)
        fillFrame(page.target)
        const shown = box.getBoundingClientRect()
        expect(shown.top).toBeLessThanOrEqual(0.5)
        expect(shown.bottom).toBeGreaterThanOrEqual(tablet[1] - 0.5)
        expect(covers(video, tablet)).toBe(true)
    })

    it("takes the frame the document goes in from Scanovate's overlay canvas", async () => {
        const {page, overlay, close, title, instruction} = await realScanovatePage(tablet)
        const before = drawnFrame(overlay)
        expect(before.top).toBeCloseTo(87, -1)
        expect(before.bottom).toBeCloseTo(837, -1)
        fillFrame(page.target)
        for (const part of [close, title, instruction]) {
            expect(part.hasAttribute("data-sequent-fill-part")).toBe(false)
        }
        const frame = drawnFrame(overlay)
        expect(frame.top).toBeGreaterThanOrEqual(0)
        expect(frame.bottom).toBeLessThanOrEqual(tablet[1])
        expect(Math.abs(frame.left + frame.width / 2 - tablet[0] / 2)).toBeLessThanOrEqual(1)
        // Scaled by little more than the bleed: the frame stays where Scanovate drew it.
        expect(Math.abs(frame.top - before.top)).toBeLessThan(5)
        expect(
            Number.parseFloat(
                page.target.getComputedStyle(
                    page.target.document.querySelector(".video-container")!
                ).scale
            )
        ).toBeCloseTo(1, 2)
    })

    it("leaves the page as it is in Scanovate's desktop profile, its frame already clear", async () => {
        const {page, box, overlay} = await realScanovatePage(tablet, "desktop")
        const before = drawnFrame(overlay)
        fillFrame(page.target)
        const style = page.target.getComputedStyle(box)
        const scale = style.scale === "none" ? 1 : Number.parseFloat(style.scale)
        expect(scale).toBeCloseTo(1, 2)
        const moved =
            style.translate === "none" ? [0, 0] : style.translate.split(" ").map(Number.parseFloat)
        for (const shift of moved) expect(Math.abs(shift)).toBeLessThanOrEqual(1)
        const after = drawnFrame(overlay)
        expect(after.top).toBeCloseTo(before.top, 0)
        expect(covers(box, tablet)).toBe(true)
    })

    it("fills the window with the front camera's mirror, the frame in the middle", async () => {
        const {page, box, video, overlay} = await realScanovatePage(tablet, "mobile", {
            facingMode: "user",
        })
        const stop = watchFrame({contentWindow: page.target}, CameraFacing.Front, () => () => {})
        expect(turned(video)).toBe(true)
        expect(turned(overlay)).toBe(false)
        const shown = box.getBoundingClientRect()
        expect(shown.top).toBeLessThanOrEqual(0.5)
        expect(shown.bottom).toBeGreaterThanOrEqual(tablet[1] - 0.5)
        const frame = drawnFrame(overlay)
        // The mirror moves the page's parts back by whole pixels, and the
        // canvas is a pixel wider than the window.
        expect(Math.abs(frame.left + frame.width / 2 - tablet[0] / 2)).toBeLessThanOrEqual(1.5)
        expect(frame.bottom).toBeLessThanOrEqual(tablet[1])
        stop()
    })

    it("changes nothing when it looks again, or after the window is resized and back", async () => {
        const {page, box, draw} = await realScanovatePage(tablet)
        fillFrame(page.target)
        const first = fillOf(page, box)
        fillFrame(page.target)
        expect(fillOf(page, box)).toEqual(first)
        page.frame.style.width = "1200px"
        draw()
        fillFrame(page.target)
        page.frame.style.width = `${tablet[0]}px`
        draw()
        fillFrame(page.target)
        expect(fillOf(page, box)).toEqual(first)
    })
})

describe("clearanceAround", () => {
    const view = {top: 0, bottom: 915, width: 412, height: 915}
    const at = (top: number, height: number, width = 100) => ({
        top,
        bottom: top + height,
        width,
        height,
    })

    it("keeps the frame under what is laid over the window's top and over what is over its bottom", () => {
        expect(clearanceAround(view, [at(16, 160), at(820, 79)])).toEqual({
            top: 184,
            bottom: 103,
            side: FILL_CLEAR_X,
        })
    })

    it("keeps at least the page's own clearances", () => {
        expect(clearanceAround(view, [at(16, 76)])).toEqual(FILL_CLEARANCE)
        expect(clearanceAround(view, [])).toEqual(FILL_CLEARANCE)
    })

    it("leaves out what is not shown, or out of the window", () => {
        expect(clearanceAround(view, [at(16, 400, 0), at(-300, 200), at(915, 40)])).toEqual(
            FILL_CLEARANCE
        )
    })
})

describe("touchesFrameCamera", () => {
    const page = "https://login.example/realms/r/login-actions/authenticate"

    it("touches only the document scan's camera, on a page of this origin", () => {
        expect(touchesFrameCamera(CaptureStage.Document, "/scanovate/ocr/", page)).toBe(true)
        expect(touchesFrameCamera(CaptureStage.Document, "https://ocr.example/", page)).toBe(false)
    })

    it("never touches the face check's camera: Liveness Plus's IAD looks for changes", () => {
        expect(touchesFrameCamera(CaptureStage.Face, "/scanovate/liveness/", page)).toBe(false)
        expect(touchesFrameCamera(CaptureStage.Face, "https://liveness.example/", page)).toBe(false)
        expect(touchesFrameCamera(CaptureStage.Holding, "/scanovate/liveness/", page)).toBe(false)
    })
})

describe("shownCamera", () => {
    // A camera that fails the test if anything tries to change it.
    function untouchable(label: string) {
        const touched = vi.fn(() => {
            throw new Error("the face check's camera was touched")
        })
        const track = {
            kind: "video",
            label,
            readyState: "live",
            getSettings: () => ({width: 1080, height: 1920, zoom: 1, facingMode: "user"}),
            getCapabilities: () => ({zoom: {min: 1, max: 3}}),
            applyConstraints: touched,
            stop: touched,
        }
        return {track, touched}
    }

    function pageShowing(track: unknown, inShadow = false) {
        const page = document.implementation.createHTMLDocument("face check")
        const video = page.createElement("video")
        Object.defineProperty(video, "srcObject", {
            value: track === undefined ? null : {getVideoTracks: () => [track]},
        })
        if (inShadow) {
            const host = page.createElement("div")
            host.attachShadow({mode: "open"}).append(video)
            page.body.append(host)
        } else {
            page.body.append(video)
        }
        return {contentDocument: page}
    }

    it("reads the name, size and zoom of the camera the page shows", () => {
        const {track, touched} = untouchable("Front Ultra Wide Camera")
        expect(shownCamera(pageShowing(track))).toEqual({
            label: "Front Ultra Wide Camera",
            detail: "1080x1920 zoom=1 zooms=1-3",
        })
        expect(touched).not.toHaveBeenCalled()
    })

    it("finds the video inside the page's components", () => {
        const {track, touched} = untouchable("Front Camera")
        expect(shownCamera(pageShowing(track, true))?.label).toBe("Front Camera")
        expect(touched).not.toHaveBeenCalled()
    })

    it("caps the name", () => {
        const {track} = untouchable("x".repeat(500))
        expect(shownCamera(pageShowing(track))?.label).toHaveLength(100)
    })

    it("is null without a camera shown, or for a page out of reach", () => {
        expect(shownCamera(pageShowing(undefined))).toBeNull()
        expect(shownCamera(null)).toBeNull()
        const crossOrigin = {
            get contentDocument(): Document | null {
                throw new DOMException("Blocked a frame", "SecurityError")
            },
        }
        expect(shownCamera(crossOrigin)).toBeNull()
    })
})
