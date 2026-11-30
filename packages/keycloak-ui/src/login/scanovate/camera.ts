// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

// Which camera Scanovate's document page opens.
//
// On a phone or tablet that page opens the rear camera and offers no other:
// right for a voter holding their own phone over a passport, wrong for a
// tablet on a stand facing the voter. Scanovate's configuration has no setting
// for it. The page is embedded from this page's own origin, so this page can
// reach its window, and it changes what that page asks the browser for when
// it opens the camera, and shows the front camera as a mirror. Nothing of
// Scanovate's page is copied or replaced; on another origin the browser
// allows none of this, and the choice is not offered.

/** The side of the device the document is scanned with. */
export enum CameraFacing {
    /** Away from the voter: what Scanovate's page opens by itself. */
    Rear = "rear",
    /** Towards the voter. */
    Front = "front",
}

/**
 * The steps whose camera is remembered on the device, each by itself: a
 * tablet on a stand may read documents with one camera and take the photo of
 * the voter holding their ID with the other. The values are the storage keys.
 */
export enum CameraChoice {
    Document = "sequent.scanovate.documentCamera",
    Holding = "sequent.scanovate.holdingCamera",
}

type ChoiceStorage = Pick<Storage, "getItem" | "setItem">

/**
 * The camera a realm starts the document scan with: its authenticator's
 * document-camera setting as the page receives it. The rear one, which
 * Scanovate's page opens by itself, unless the realm names the front one.
 */
export function startingFacing(configured: unknown): CameraFacing {
    return configured === CameraFacing.Front ? CameraFacing.Front : CameraFacing.Rear
}

/**
 * The camera last chosen on this device; until one is, the one the realm
 * starts with. A choice made on the device wins: whoever set the tablet up
 * saw which camera reads documents there.
 */
export function storedFacing(
    storage: Pick<Storage, "getItem"> | undefined,
    starting: CameraFacing = CameraFacing.Rear,
    choice: CameraChoice = CameraChoice.Document
): CameraFacing {
    try {
        const chosen = storage?.getItem(choice)
        return chosen === CameraFacing.Front || chosen === CameraFacing.Rear ? chosen : starting
    } catch {
        return starting
    }
}

/** Keeps the choice on the device: a tablet set up once stays as it was set. */
export function storeFacing(
    storage: ChoiceStorage | undefined,
    facing: CameraFacing,
    choice: CameraChoice = CameraChoice.Document
): void {
    try {
        storage?.setItem(choice, facing)
    } catch {
        // A browser that refuses storage keeps the choice for this page only.
    }
}

export function otherFacing(facing: CameraFacing): CameraFacing {
    return facing === CameraFacing.Rear ? CameraFacing.Front : CameraFacing.Rear
}

/** The browser's storage for this site, where there is one. */
export function deviceStorage(): Storage | undefined {
    try {
        return window.localStorage
    } catch {
        return undefined
    }
}

/** How many cameras the browser lists: all of them once one has been allowed. */
export async function cameraCount(
    devices: Pick<MediaDevices, "enumerateDevices"> | undefined
): Promise<number> {
    try {
        const all = (await devices?.enumerateDevices()) ?? []
        return all.filter((device) => device.kind === "videoinput").length
    } catch {
        return 0
    }
}

/**
 * The camera access of the page a frame shows; nothing for a page of another
 * origin, which the browser keeps out of reach.
 */
export function frameDevices(
    frame: Pick<HTMLIFrameElement, "contentWindow"> | null | undefined
): MediaDevices | undefined {
    try {
        return frame?.contentWindow?.navigator.mediaDevices
    } catch {
        return undefined
    }
}

/**
 * The most cameras any of the windows is shown. Safari lists them all only
 * to the frame that was allowed the camera, which is Scanovate's page: this
 * page is shown one, whatever the device has.
 */
export async function mostCameras(
    sources: (Pick<MediaDevices, "enumerateDevices"> | undefined)[]
): Promise<number> {
    return Math.max(0, ...(await Promise.all(sources.map(cameraCount))))
}

/** Whether the embedded page is of this page's origin, and so within reach. */
export function canChooseCamera(frameUrl: string, pageUrl: string): boolean {
    try {
        return new URL(frameUrl, pageUrl).origin === new URL(pageUrl).origin
    } catch {
        return false
    }
}

/**
 * What the embedded page asks the browser for, with the chosen camera.
 *
 * Only a request that names a side changes, and only for the front camera:
 * the side becomes the front, as a preference, and the one camera the page
 * picked (a rear one) is no longer required. The size asked for stays. The
 * page's earlier looks at each camera, which name a device and no side, pass
 * as they are.
 */
export function withFacing(
    constraints: MediaStreamConstraints | undefined,
    facing: CameraFacing
): MediaStreamConstraints | undefined {
    const video = constraints?.video
    if (facing !== CameraFacing.Front || typeof video !== "object" || !("facingMode" in video)) {
        return constraints
    }
    const {deviceId: _picked, ...asked} = video
    return {...constraints, video: {...asked, facingMode: {ideal: "user"}}}
}

/** The facing of a `facingMode` value; null for side cameras and anything else. */
export function facingOf(value: unknown): CameraFacing | null {
    switch (value) {
        case "user":
            return CameraFacing.Front
        case "environment":
            return CameraFacing.Rear
        default:
            return null
    }
}

/**
 * The side a camera's name tells: Chrome on Android names its cameras
 * "camera2 1, facing front", Safari "Front Camera" or "Back Camera".
 */
export function facingOfLabel(label: string | undefined): CameraFacing | null {
    if (label === undefined) return null
    if (/\bfront\b/i.test(label)) return CameraFacing.Front
    if (/\b(back|rear)\b/i.test(label)) return CameraFacing.Rear
    return null
}

type TrackLike = Pick<MediaStreamTrack, "label"> &
    Partial<Pick<MediaStreamTrack, "getSettings" | "getCapabilities">>

function capabilitiesOf(track: TrackLike): MediaTrackCapabilities {
    try {
        return track.getCapabilities?.() ?? {}
    } catch {
        return {}
    }
}

/**
 * The side of an open camera, from what the browser tells of it: its
 * settings, its capabilities, then its name; null when none tells.
 */
export function trackFacing(track: TrackLike | undefined): CameraFacing | null {
    if (track === undefined) return null
    let facing = facingOf(track.getSettings?.().facingMode)
    for (const mode of capabilitiesOf(track).facingMode ?? []) {
        facing = facing ?? facingOf(mode)
    }
    return facing ?? facingOfLabel(track.label)
}

/**
 * How far an ultra wide front camera, as iPads have (Center Stage), is zoomed
 * in: to about the field of a phone's front camera, which has about twice its
 * focal length. Safari opens it at its whole field, where a voter at a
 * tablet's stand is small.
 */
export const NORMAL_FIELD_ZOOM = 2

/**
 * The zoom that gives an open camera a normal field of view; null to leave
 * it as it is. Only a front camera the browser names an ultra wide one
 * (Safari: "Front Ultra Wide Camera"), and only where it can zoom.
 */
export function normalFieldZoom(track: TrackLike): number | null {
    if (trackFacing(track) !== CameraFacing.Front || !/ultra[\s-]?wide/i.test(track.label)) {
        return null
    }
    const range = (capabilitiesOf(track) as {zoom?: {min?: number; max?: number}}).zoom
    if (range?.max === undefined) return null
    const zoom = Math.min(Math.max(NORMAL_FIELD_ZOOM, range.min ?? 1), range.max)
    const current = (track.getSettings?.() as {zoom?: number} | undefined)?.zoom ?? range.min ?? 1
    return zoom > current ? zoom : null
}

/**
 * Zooms an ultra wide front camera to a normal field of view; the preview and
 * the photo alike, as the camera delivers. Any other camera is left as it is,
 * and so is one the browser won't zoom.
 */
export async function keepNormalField(
    track: TrackLike & Partial<Pick<MediaStreamTrack, "applyConstraints" | "getConstraints">>
): Promise<void> {
    const zoom = normalFieldZoom(track)
    if (zoom === null || track.applyConstraints === undefined) return
    try {
        const asked = track.getConstraints?.() ?? {}
        await track.applyConstraints({
            ...asked,
            advanced: [{zoom} as MediaTrackConstraintSet],
        })
    } catch {
        // The whole field, as before.
    }
}

/** Who shows a front camera as a mirror. */
export enum FrontCameraMirror {
    /** The page, with a style: the browser draws every camera as it sees. */
    Page = "page",
    /** The browser itself, which draws the frames mirrored, on screen and on a canvas alike. */
    Browser = "browser",
}

const APPLE_VENDOR = "Apple Computer, Inc."

/**
 * Safari's engine draws a front camera's frames mirrored by itself on an iPad
 * or an iPhone, where every browser runs on it. An iPad asks for pages as a
 * Mac does, and only its touch screen tells it apart.
 */
export function frontCameraMirror(
    browser: Pick<Navigator, "userAgent" | "vendor" | "maxTouchPoints">
): FrontCameraMirror {
    const mobile =
        /\b(iPad|iPhone|iPod)\b/.test(browser.userAgent) ||
        (/\bMacintosh\b/.test(browser.userAgent) && browser.maxTouchPoints > 1)
    return browser.vendor === APPLE_VENDOR && mobile
        ? FrontCameraMirror.Browser
        : FrontCameraMirror.Page
}

const CHOICE = "__sequentDocumentCamera"
// The streams of a front camera the page opened, which it shows as a mirror.
const MIRRORED = "__sequentMirroredCameras"
type ChoosingDevices = MediaDevices & {[CHOICE]?: CameraFacing; [MIRRORED]?: WeakSet<object>}

/**
 * Has the page in `target` open the chosen camera from now on. False when the
 * window is out of reach (another origin) or has no camera access.
 */
export function chooseCamera(target: Window | null | undefined, facing: CameraFacing): boolean {
    let browser: Navigator | undefined
    try {
        browser = target?.navigator
    } catch {
        return false
    }
    const devices: ChoosingDevices | undefined = browser?.mediaDevices
    if (
        browser === undefined ||
        devices === undefined ||
        typeof devices.getUserMedia !== "function"
    ) {
        return false
    }
    if (devices[CHOICE] === undefined) {
        const chosen = devices
        const open = devices.getUserMedia.bind(devices)
        const mirrored = new WeakSet<object>()
        const mirror = frontCameraMirror(browser)
        devices[MIRRORED] = mirrored
        devices.getUserMedia = async (constraints?: MediaStreamConstraints) => {
            const choice = chosen[CHOICE] ?? CameraFacing.Rear
            const stream = await open(withFacing(constraints, choice))
            const track = stream.getVideoTracks()[0]
            if (choice === CameraFacing.Front && trackFacing(track) === CameraFacing.Front) {
                if (mirror === FrontCameraMirror.Page) mirrored.add(stream)
                await keepNormalField(track)
            }
            return stream
        }
    }
    devices[CHOICE] = facing
    return true
}

const MIRROR_ATTRIBUTE = "data-sequent-mirrored"
const MIRROR_STYLE = "sequent-front-camera-mirror"

/**
 * Shows the front camera the page in `target` opened as a mirror, as a
 * selfie camera shows: on a phone or tablet Scanovate's page shows every
 * camera as it sees. Only the video is turned; what the page takes is not.
 */
export function mirrorFrontCamera(target: Window | null | undefined): void {
    let devices: ChoosingDevices | undefined
    let shown: Document | undefined
    try {
        devices = target?.navigator.mediaDevices
        shown = target?.document
    } catch {
        return
    }
    const mirrored = devices?.[MIRRORED]
    if (mirrored === undefined || shown === undefined) return
    let any = false
    for (const video of shown.querySelectorAll("video")) {
        const mirror = video.srcObject !== null && mirrored.has(video.srcObject)
        if (video.hasAttribute(MIRROR_ATTRIBUTE) !== mirror) {
            video.toggleAttribute(MIRROR_ATTRIBUTE, mirror)
        }
        any = any || mirror
    }
    if (!any || shown.getElementById(MIRROR_STYLE) !== null || shown.head === null) return
    const style = shown.createElement("style")
    style.id = MIRROR_STYLE
    style.textContent = `video[${MIRROR_ATTRIBUTE}] { transform: scaleX(-1) !important; }`
    shown.head.append(style)
}

/** Calls back again and again; returns how to stop. */
export type Repeat = (callback: () => void) => () => void

const everyFrame: Repeat = (callback) => {
    const timer = window.setInterval(callback, 16)
    return () => window.clearInterval(timer)
}

/**
 * Keeps the chosen camera in whatever document the frame shows.
 *
 * A frame gets a new window with each page it loads, and the page opens its
 * camera some time after it starts (it first reaches its service and shows
 * its instructions): the choice has to be in the new window before then, and
 * there is no event that comes earlier than the page's own scripts. So the
 * frame is looked at on every tick; applying the choice twice changes nothing.
 * Returns how to stop.
 */
export function watchFrame(
    frame: Pick<HTMLIFrameElement, "contentWindow">,
    facing: CameraFacing,
    repeat: Repeat = everyFrame
): () => void {
    const apply = () => {
        chooseCamera(frame.contentWindow, facing)
        mirrorFrontCamera(frame.contentWindow)
    }
    apply()
    return repeat(apply)
}
