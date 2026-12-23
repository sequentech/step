// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {CaptureStage} from "./types"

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
 * Whether this page may touch the camera of the Scanovate page a step embeds:
 * choose its side, mirror it, zoom it. Only the document scan's, and only on
 * a page of this origin.
 *
 * Never the face check's. Liveness Plus runs injection attack detection
 * (IAD), which checks that its frames come from the camera untouched: any
 * change from outside, even a zoom asked of its open camera, can make it fail
 * genuine voters (sequentech/meta#15653: an iPad's ultra wide front camera,
 * zoomed 2x, failed IAD every time).
 */
export function touchesFrameCamera(
    stage: CaptureStage,
    frameUrl: string,
    pageUrl: string
): boolean {
    return stage === CaptureStage.Document && canChooseCamera(frameUrl, pageUrl)
}

/**
 * The size the document scan asks a front camera for, as a preference: the
 * shape of Scanovate's 1280x720, so its guide is where it was, with more of
 * the passport's detail. Tablets' fixed-focus front cameras gave too soft a
 * passport at 1280x720 (sequentech/meta#15680).
 */
const FRONT_SIZE = {width: {ideal: 1920}, height: {ideal: 1080}}

/**
 * What the embedded page asks the browser for, with the chosen camera.
 *
 * Only a request that names a side changes, and only for the front camera:
 * the side becomes the front, as a preference, the one camera the page
 * picked (a rear one) is no longer required, and the size is 1920x1080 where
 * the camera has it. The page's earlier looks at each camera, which name a
 * device and no side, pass as they are.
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
    return {...constraints, video: {...asked, ...FRONT_SIZE, facingMode: {ideal: "user"}}}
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
 * it as it is. Only a front camera, and only where it can zoom: for the
 * document scan (`anyFront`) any such camera, as a passport held up to a
 * tablet's front camera is small whatever the camera's name (Samsung's says
 * "camera2 1, facing front"); otherwise only one the browser names an ultra
 * wide one (Safari: "Front Ultra Wide Camera").
 */
export function normalFieldZoom(track: TrackLike, anyFront = false): number | null {
    if (
        trackFacing(track) !== CameraFacing.Front ||
        (!anyFront && !/ultra[\s-]?wide/i.test(track.label))
    ) {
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
    track: TrackLike & Partial<Pick<MediaStreamTrack, "applyConstraints" | "getConstraints">>,
    anyFront = false
): Promise<boolean> {
    const zoom = normalFieldZoom(track, anyFront)
    if (zoom === null || track.applyConstraints === undefined) return false
    try {
        const asked = track.getConstraints?.() ?? {}
        await track.applyConstraints({
            ...asked,
            advanced: [...(asked.advanced ?? []), {zoom} as MediaTrackConstraintSet],
        })
        return true
    } catch {
        // The whole field, as before.
        return false
    }
}

/** The longest camera name sent to Keycloak; the server caps it again. */
export const CAMERA_LABEL_MAX = 100

/** The longest account of the camera's size, zoom and focus sent; the server caps it again. */
export const CAMERA_DETAIL_MAX = 160

/**
 * Which camera the document scan opened, for Keycloak's log: the side, the
 * browser's name for the camera (such as "Front Ultra Wide Camera"), whether
 * it was zoomed to a normal field, and the size, zoom and focus it opened
 * with and could have. Technical data, nothing of the voter.
 */
export type CameraUsed = {
    facing: "front" | "back" | "unknown"
    label: string
    zoomed: boolean
    detail: string
}

type Range = {min?: number; max?: number}

function settingsOf(track: TrackLike): MediaTrackSettings {
    try {
        return track.getSettings?.() ?? {}
    } catch {
        return {}
    }
}

const numberText = (value: unknown): string | null =>
    typeof value === "number" && Number.isFinite(value)
        ? String(Math.round(value * 100) / 100)
        : null

const rangeText = (value: unknown): string | null => {
    const {min, max} = (value ?? {}) as Range
    const low = numberText(min)
    const high = numberText(max)
    return low === null && high === null ? null : `${low ?? ""}-${high ?? ""}`
}

/**
 * The size and zoom an open camera has, and the zoom and focus it could
 * have, such as "1280x720 zoom=1 zooms=1-10 focus=continuous,manual
 * focusDistance=0-1": what tells a fixed-focus or too wide camera apart.
 */
export function cameraDetail(track: TrackLike): string {
    const settings = settingsOf(track) as MediaTrackSettings & {zoom?: number}
    const capabilities = capabilitiesOf(track) as MediaTrackCapabilities & {
        zoom?: Range
        focusMode?: unknown
        focusDistance?: Range
    }
    const width = numberText(settings.width)
    const height = numberText(settings.height)
    const focus = Array.isArray(capabilities.focusMode)
        ? capabilities.focusMode.filter((mode) => typeof mode === "string").join(",")
        : ""
    const parts = [
        width !== null || height !== null ? `${width ?? "?"}x${height ?? "?"}` : null,
        numberText(settings.zoom) === null ? null : `zoom=${numberText(settings.zoom)}`,
        rangeText(capabilities.zoom) === null ? null : `zooms=${rangeText(capabilities.zoom)}`,
        focus === "" ? null : `focus=${focus}`,
        rangeText(capabilities.focusDistance) === null
            ? null
            : `focusDistance=${rangeText(capabilities.focusDistance)}`,
    ]
    return parts
        .filter((part) => part !== null)
        .join(" ")
        .replace(/[^\w .,=:-]/g, "?")
        .slice(0, CAMERA_DETAIL_MAX)
}

/** What the log is told of an open camera. */
export function cameraUsed(track: TrackLike, zoomed: boolean): CameraUsed {
    const side = trackFacing(track)
    return {
        facing:
            side === CameraFacing.Front ? "front" : side === CameraFacing.Rear ? "back" : "unknown",
        label: (track.label ?? "").slice(0, CAMERA_LABEL_MAX),
        zoomed,
        detail: cameraDetail(track),
    }
}

const CHOICE = "__sequentDocumentCamera"
const REPORT = "__sequentDocumentCameraReport"
type ChoosingDevices = MediaDevices & {
    [CHOICE]?: CameraFacing
    [REPORT]?: (used: CameraUsed) => void
}

/**
 * Has the page in `target` open the chosen camera from now on. False when the
 * window is out of reach (another origin) or has no camera access. `report`
 * hears which camera each opening got.
 */
export function chooseCamera(
    target: Window | null | undefined,
    facing: CameraFacing,
    report?: (used: CameraUsed) => void
): boolean {
    let devices: ChoosingDevices | undefined
    try {
        devices = target?.navigator.mediaDevices
    } catch {
        return false
    }
    if (devices === undefined || typeof devices.getUserMedia !== "function") {
        return false
    }
    if (devices[CHOICE] === undefined) {
        const chosen = devices
        const open = devices.getUserMedia.bind(devices)
        devices.getUserMedia = async (constraints?: MediaStreamConstraints) => {
            const choice = chosen[CHOICE] ?? CameraFacing.Rear
            const stream = await open(withFacing(constraints, choice))
            const track = stream.getVideoTracks()[0]
            let zoomed = false
            if (choice === CameraFacing.Front && track !== undefined) {
                zoomed = await keepNormalField(track, true)
            }
            if (track !== undefined) {
                try {
                    chosen[REPORT]?.(cameraUsed(track, zoomed))
                } catch {
                    // The log is not worth the camera.
                }
            }
            return stream
        }
    }
    devices[CHOICE] = facing
    devices[REPORT] = report
    return true
}

/** The camera a video shows, if it shows one. */
function shownTrack(video: HTMLVideoElement): MediaStreamTrack | undefined {
    const stream = video.srcObject as Partial<MediaStream> | null
    return typeof stream?.getVideoTracks === "function" ? stream.getVideoTracks()[0] : undefined
}

/** The camera a page shows, for Keycloak's log: its name, size and zoom. */
export type CameraSeen = {label: string; detail: string}

// How deep into the page's components the videos are looked for.
const SHADOW_DEPTH = 4

function videosIn(root: Document | ShadowRoot, depth = 0): HTMLVideoElement[] {
    const videos = Array.from(root.querySelectorAll("video"))
    if (depth >= SHADOW_DEPTH) return videos
    for (const element of root.querySelectorAll("*")) {
        if (element.shadowRoot !== null) videos.push(...videosIn(element.shadowRoot, depth + 1))
    }
    return videos
}

/**
 * The camera the page in a frame shows, read as it is: nothing of it is
 * asked for or changed. Null when no camera shows, or for a page of another
 * origin.
 */
export function shownCamera(
    frame: Pick<HTMLIFrameElement, "contentDocument"> | null | undefined
): CameraSeen | null {
    try {
        const page = frame?.contentDocument
        if (page === null || page === undefined) return null
        for (const video of videosIn(page)) {
            const track = shownTrack(video)
            if (track !== undefined) {
                return {
                    label: (track.label ?? "").slice(0, CAMERA_LABEL_MAX),
                    detail: cameraDetail(track),
                }
            }
        }
        return null
    } catch {
        return null
    }
}

// The mirror is put on the box the video is in, and the box's other parts
// (the frame the document goes in) are turned back. On an iPad, Safari showed
// the document scan's front camera unmirrored a moment after it started when
// the mirror was a transform of the video itself, while the holding photo's,
// on the box around its video, stayed. A video with no box of its own is
// turned itself.
const MIRROR_BOX = "data-sequent-mirror-box"
const MIRROR_VIDEO = "data-sequent-mirror-video"
const MIRROR_BACK = "data-sequent-mirror-back"
const MIRROR_SELF = "data-sequent-mirrored"
const UNMIRRORED = "data-sequent-unmirrored"
const MIRROR_SHIFT = "--sequent-mirror-shift"

// The document scan's camera fills as much of the window as the frame the
// document goes in allows. Scanovate's page fits the camera into its window
// whole, so a camera held upright (9:16) in a window nearly as wide as it is
// high leaves wide bands at its sides. The box the video is in is scaled about
// its middle, the frame with it, until the camera covers the window or the
// frame reaches its clearances: the page's title and close button above it,
// this page's mark, switch and note over the camera, and the window's sides.
// The frame is never scaled apart from the camera, so it marks the same part
// of the camera's picture as Scanovate's page drew it, and the document fills
// as many of the camera's pixels as Scanovate asks for: the reading of the
// passport's letters needs them big. Where the camera doesn't reach, the page
// is black, and the camera fades into it under the overlays. Only what is
// shown changes: the photo is taken from the camera as it delivers.
const FILL_BOX = "data-sequent-fill-box"
const FILL_PART = "data-sequent-fill-part"
const FILL_VIDEO = "data-sequent-fill-video"
const FILLED = "data-sequent-filled"
const FILL_SCALE = "--sequent-fill-scale"
const FILL_X = "--sequent-fill-x"
const FILL_Y = "--sequent-fill-y"
const SHADES = [
    "--sequent-shade-top",
    "--sequent-shade-clear",
    "--sequent-shade-under",
    "--sequent-shade-bottom",
]

/** How far the frame the document goes in keeps from the window's edges, in pixels. */
export type Clearance = {top: number; bottom: number; side: number}

/**
 * How far the frame keeps from the top of the window: clear of Scanovate's
 * title, 60 px down on a phone or tablet, 25 px high and padded 10 px, and of
 * its close button beside it.
 */
export const FILL_CLEAR_TOP = 120
/** How far it keeps from the bottom: Scanovate's tip is inside the frame. */
export const FILL_CLEAR_BOTTOM = 16
/**
 * How far it keeps from the sides of the window: on a phone held upright the
 * frame is nearly as wide as the camera, and the camera covers the window's
 * height only if the frame may come close to its sides.
 */
export const FILL_CLEAR_X = 4
export const FILL_CLEARANCE: Clearance = {
    top: FILL_CLEAR_TOP,
    bottom: FILL_CLEAR_BOTTOM,
    side: FILL_CLEAR_X,
}
/** How far the frame keeps from what this page lays over the camera. */
const FILL_OVERLAY_GAP = 8
/** Less change than this is not worth one. */
const FILL_LEAST = 1.001
/** How far past each edge of the window the camera reaches, so that no hairline is left at it. */
const FILL_BLEED = 1
/** A part of the box this much of its size, a shade over the camera, grows with it whatever it reaches. */
const FILL_SHADE = 0.95
/**
 * A part of the box no thicker than this is a line, such as Scanovate's
 * moving line (`moving_line`, 3 px) sweeping across the camera, not the frame
 * the document goes in: measured as the frame, it would move the camera under
 * itself as it sweeps.
 */
const FILL_LINE = 8
/**
 * A window at least this high is not a phone held sideways. When the frame the
 * document goes in keeps the camera from covering such a window, as on a large
 * tablet held sideways, the camera is kept whole in it rather than pushed off
 * its bottom by the clearance under the title.
 */
const FILL_WHOLE_HEIGHT = 600

type Edges = Pick<DOMRectReadOnly, "top" | "bottom" | "width" | "height">

/**
 * The clearances of the frame in a window `view` covers, with what is laid
 * over it: what is in the window's upper half pushes the frame down, the rest
 * up. Something not shown, or out of the window, changes nothing.
 */
export function clearanceAround(
    view: Edges,
    overlays: Edges[],
    least: Clearance = FILL_CLEARANCE
): Clearance {
    let {top, bottom} = least
    const middle = view.top + view.height / 2
    for (const overlay of overlays) {
        if (overlay.width <= 0 || overlay.height <= 0) continue
        if (overlay.bottom <= view.top || overlay.top >= view.bottom) continue
        if (overlay.top + overlay.height / 2 < middle) {
            top = Math.max(top, overlay.bottom - view.top + FILL_OVERLAY_GAP)
        } else {
            bottom = Math.max(bottom, view.bottom - overlay.top + FILL_OVERLAY_GAP)
        }
    }
    return {top, bottom, side: least.side}
}

const CAMERA_STYLE = "sequent-camera-view"
const SHADE = "rgba(0, 0, 0, 0.45)"
const FADE = `linear-gradient(${SHADE} var(${SHADES[0]}, 0px), #000 var(${SHADES[1]}, 0px), #000 var(${SHADES[2]}, 100%), ${SHADE} var(${SHADES[3]}, 100%))`
const CAMERA_RULES = [
    `[${FILL_BOX}] { scale: var(${FILL_SCALE}, 1) !important; translate: var(${FILL_X}, 0px) var(${FILL_Y}, 0px) !important; background-color: #000 !important; }`,
    `[${MIRROR_BOX}] { scale: calc(-1 * var(${FILL_SCALE}, 1)) var(${FILL_SCALE}, 1) !important; }`,
    `[${MIRROR_VIDEO}] { transform: none !important; translate: var(${MIRROR_SHIFT}, 0px) 0 !important; }`,
    `[${MIRROR_BACK}] { scale: -1 1 !important; translate: var(${MIRROR_SHIFT}, 0px) 0 !important; }`,
    `[${MIRROR_SELF}] { transform: scaleX(-1) !important; }`,
    `[${UNMIRRORED}] { transform: none !important; }`,
    `[${FILL_VIDEO}] { -webkit-mask-image: ${FADE} !important; mask-image: ${FADE} !important; }`,
    `[${FILL_PART}] { outline: 2px solid rgba(0, 0, 0, 0.55) !important; outline-offset: 0 !important; }`,
    `html[${FILLED}], html[${FILLED}] body { overflow: hidden !important; background-color: #000 !important; }`,
].join("\n")

function mark(element: Element, name: string, on: boolean): void {
    if (element.hasAttribute(name) !== on) element.toggleAttribute(name, on)
}

function laidOut(element: Element | null): element is HTMLElement {
    return typeof (element as HTMLElement | null)?.offsetLeft === "number"
}

/** Where an element starts across, as laid out: transforms don't move it. */
function layoutLeft(element: HTMLElement): number {
    let left = 0
    let at: Element | null = element
    while (laidOut(at)) {
        left += at.offsetLeft
        const parent: Element | null = at.offsetParent
        if (laidOut(parent)) left += parent.clientLeft
        at = parent
    }
    return left
}

/** The line across an element turns about, as laid out; null if it has no layout box. */
function turningLine(element: Element): number | null {
    const view = element.ownerDocument.defaultView
    if (!laidOut(element) || view === null) return null
    const origin = Number.parseFloat(view.getComputedStyle(element).transformOrigin)
    return layoutLeft(element) + (Number.isFinite(origin) ? origin : element.offsetWidth / 2)
}

/**
 * Moves a part of the turned box across to where it is laid out: the box
 * turns about its line, and a part turned back turns about its own. The
 * video, which only the box turns, is kept over its own middle.
 */
function shiftBack(part: Element, line: number | null, turned: boolean): void {
    if (!laidOut(part)) return
    const own = turned ? turningLine(part) : layoutLeft(part) + part.offsetWidth / 2
    const shift = line === null || own === null ? 0 : Math.round((line - own) * 200) / 100
    const value = `${shift}px`
    if (part.style.getPropertyValue(MIRROR_SHIFT) !== value) {
        part.style.setProperty(MIRROR_SHIFT, value)
    }
}

function unturn(box: Element): void {
    box.removeAttribute(MIRROR_BOX)
    for (const part of box.children) {
        part.removeAttribute(MIRROR_VIDEO)
        part.removeAttribute(MIRROR_BACK)
        if (laidOut(part)) part.style.removeProperty(MIRROR_SHIFT)
    }
}

/**
 * Shows the front camera the page in `target` shows as a mirror, as a selfie
 * camera shows, once the front camera is chosen there: on a phone or tablet
 * Scanovate's page shows every camera as it sees. Only what is shown is
 * turned; what the page takes is not. None of the page's own parts is moved
 * or replaced: they only get attributes, and the page a style of this page's.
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
    if (shown === undefined) return
    const chosen = devices?.[CHOICE] === CameraFacing.Front
    const boxes = new Map<Element, Element[]>()
    for (const video of shown.querySelectorAll("video")) {
        const front = chosen && trackFacing(shownTrack(video)) === CameraFacing.Front
        const box = video.parentElement
        const boxed = front && box !== null && box !== shown.body && box !== shown.documentElement
        mark(video, MIRROR_SELF, front && !boxed)
        if (boxed) boxes.set(box, [...(boxes.get(box) ?? []), video])
    }
    for (const box of shown.querySelectorAll(`[${MIRROR_BOX}]`)) {
        if (!boxes.has(box)) unturn(box)
    }
    for (const [box, videos] of boxes) {
        mark(box, MIRROR_BOX, true)
        const line = turningLine(box)
        for (const part of box.children) {
            const video = videos.includes(part)
            mark(part, MIRROR_VIDEO, video)
            mark(part, MIRROR_BACK, !video)
            shiftBack(part, line, !video)
        }
    }
    if (boxes.size > 0 || shown.querySelector(`[${MIRROR_SELF}]`) !== null) addCameraStyle(shown)
}

/** Gives the page the style of the mirror and of the fill, once. */
function addCameraStyle(shown: Document): void {
    if (shown.getElementById(CAMERA_STYLE) !== null || shown.head === null) return
    const style = shown.createElement("style")
    style.id = CAMERA_STYLE
    style.textContent = CAMERA_RULES
    shown.head.append(style)
}

/**
 * Shows a rear camera as it sees, over Scanovate's own laptop mirror
 * (sequent_video.json desktop.mirror_view, chosen by user agent; Chrome on a
 * large Android tablet asks for desktop sites). Only a camera that says it is
 * a rear one is set straight; a webcam of no side keeps the page's mirror.
 * Only what is shown changes. `transform: none` also drops the page's
 * `rotate_view`, which stays 0 (step#4548).
 */
export function unmirrorRearCamera(target: Window | null | undefined): void {
    let shown: Document | undefined
    try {
        shown = target?.document
    } catch {
        return
    }
    if (shown === undefined) return
    let any = false
    for (const video of shown.querySelectorAll("video")) {
        const rear = trackFacing(shownTrack(video)) === CameraFacing.Rear
        mark(video, UNMIRRORED, rear)
        any = any || rear
    }
    if (any) addCameraStyle(shown)
}

/** A number the page's style holds for an element, set by this page; 0 if none. */
function ownNumber(element: HTMLElement, name: string): number {
    const value = Number.parseFloat(element.style.getPropertyValue(name))
    return Number.isFinite(value) ? value : 0
}

function setOwn(element: HTMLElement, name: string, value: string): void {
    if (element.style.getPropertyValue(name) !== value) element.style.setProperty(name, value)
}

/** `want`, or the nearest to it from `low` to `high`; their middle if there is no room between them. */
function place(want: number, low: number, high: number): number {
    return low > high ? (low + high) / 2 : Math.min(Math.max(want, low), high)
}

const pixels = (value: number) => `${Math.round(value * 100) / 100}px`

/** A part of the box that is neither the camera nor a shade over all of it: the frame and what is in it. */
function framePart(part: Element, area: DOMRect): DOMRect | null {
    if (part.localName === "video" || part.localName === "canvas") return null
    const shape = part.getBoundingClientRect()
    if (shape.width <= FILL_LINE || shape.height <= FILL_LINE) return null
    if (shape.width >= area.width * FILL_SHADE && shape.height >= area.height * FILL_SHADE) {
        return null
    }
    return shape
}

/** Whether a pixel at `at` in RGBA `data` is the white line Scanovate strokes round its frame. */
function strokeAt(data: Uint8ClampedArray, at: number): boolean {
    return data[at + 3] > 200 && data[at] > 200 && data[at + 1] > 200 && data[at + 2] > 200
}

/** The first and last pixels of a line of RGBA `data` that are the frame's stroke; null if none. */
function strokeEnds(data: Uint8ClampedArray): [number, number] | null {
    let [first, last] = [-1, -1]
    for (let at = 0; at < data.length / 4; at++) {
        if (!strokeAt(data, at * 4)) continue
        if (first < 0) first = at
        last = at
    }
    return first < 0 || last <= first ? null : [first, last + 1]
}

/**
 * The frame the document goes in as Scanovate draws it: the hole with a
 * white line round it it cuts in the shade on its overlay canvas. Read along
 * the canvas's middle row and column, in the window's pixels; null if the
 * box has no such canvas or nothing is drawn on it yet.
 */
function overlayFrame(box: HTMLElement): DOMRect | null {
    const canvas = box.querySelector<HTMLCanvasElement>(":scope > canvas.overlay-canvas")
    if (canvas === null || canvas.width < 2 || canvas.height < 2) return null
    let across: [number, number] | null
    let down: [number, number] | null
    try {
        const context = canvas.getContext("2d", {willReadFrequently: true})
        if (context === null) return null
        const row = Math.floor(canvas.height / 2)
        const column = Math.floor(canvas.width / 2)
        across = strokeEnds(context.getImageData(0, row, canvas.width, 1).data)
        down = strokeEnds(context.getImageData(column, 0, 1, canvas.height).data)
    } catch {
        return null
    }
    if (across === null || down === null) return null
    const rect = canvas.getBoundingClientRect()
    const left = rect.left + (across[0] / canvas.width) * rect.width
    const right = rect.left + (across[1] / canvas.width) * rect.width
    const top = rect.top + (down[0] / canvas.height) * rect.height
    const bottom = rect.top + (down[1] / canvas.height) * rect.height
    return new DOMRect(Math.min(left, right), top, Math.abs(right - left), bottom - top)
}

/**
 * Scales `box` about its middle so that the camera in it covers a window
 * `width` by `height` as far as the frame the document goes in keeps its
 * clearances, and moves it to the window's middle, or as near as the frame
 * allows. Fades the camera under the overlays. False if the box is better
 * left as the page laid it out: it covers the window already, with the frame
 * clear.
 *
 * Measured as drawn, less what this page drew: what the page itself turns or
 * moves is measured in place, and a page that moves the box again is
 * followed on the next look.
 */
function fill(box: HTMLElement, width: number, height: number, clear: Clearance): boolean {
    const filled = box.hasAttribute(FILL_BOX)
    const scaled = (filled && ownNumber(box, FILL_SCALE)) || 1
    const area = box.getBoundingClientRect()
    const boxWidth = area.width / scaled
    const boxHeight = area.height / scaled
    if (!(boxWidth > 0 && boxHeight > 0 && width > 0 && height > 0)) return false
    const middleX = area.left + area.width / 2
    const middleY = area.top + area.height / 2
    const laidX = middleX - (filled ? ownNumber(box, FILL_X) : 0)
    const laidY = middleY - (filled ? ownNumber(box, FILL_Y) : 0)
    let [left, right, top, bottom] = [Infinity, -Infinity, Infinity, -Infinity]
    // Scanovate's own frame, drawn on its overlay canvas, where there is one:
    // its title, close button and instruction are not the frame.
    const drawn = overlayFrame(box)
    for (const part of box.children) {
        const shape = drawn === null ? framePart(part, area) : null
        mark(part, FILL_PART, shape !== null)
    }
    const shapes = drawn === null ? [...box.children].map((part) => framePart(part, area)) : [drawn]
    for (const shape of shapes) {
        if (shape === null) continue
        left = Math.min(left, (shape.left - middleX) / scaled)
        right = Math.max(right, (shape.right - middleX) / scaled)
        top = Math.min(top, (shape.top - middleY) / scaled)
        bottom = Math.max(bottom, (shape.bottom - middleY) / scaled)
    }
    const framed = right > left && bottom > top
    const clearAsLaid =
        !framed ||
        (laidX + left >= clear.side &&
            laidX + right <= width - clear.side &&
            laidY + top >= clear.top &&
            laidY + bottom <= height - clear.bottom)
    if (Math.max(width / boxWidth, height / boxHeight) < FILL_LEAST && clearAsLaid) return false
    const scale = Math.min(
        Math.max((width + 2 * FILL_BLEED) / boxWidth, (height + 2 * FILL_BLEED) / boxHeight),
        framed ? (width - 2 * clear.side) / (right - left) : Infinity,
        framed ? (height - clear.top - clear.bottom) / (bottom - top) : Infinity
    )
    if (!(scale > 0)) return false
    const framedX = framed
        ? place(width / 2, clear.side - scale * left, width - clear.side - scale * right)
        : width / 2
    const framedY = framed
        ? place(height / 2, clear.top - scale * top, height - clear.bottom - scale * bottom)
        : height / 2
    const shownHalfX = (scale * boxWidth) / 2
    const shownHalf = (scale * boxHeight) / 2
    // A box that covers the window on a side is never moved in from its edges.
    const x = 2 * shownHalfX >= width ? place(framedX, width - shownHalfX, shownHalfX) : framedX
    const y =
        2 * shownHalf >= height
            ? place(framedY, height - shownHalf, shownHalf)
            : height >= FILL_WHOLE_HEIGHT
              ? place(framedY, shownHalf, height - shownHalf)
              : framedY
    setOwn(box, FILL_SCALE, `${Math.round(scale * 10000) / 10000}`)
    setOwn(box, FILL_X, pixels(x - laidX))
    setOwn(box, FILL_Y, pixels(y - laidY))
    mark(box, FILL_BOX, true)
    // Where the window's top, the frame's clearances and the window's bottom
    // come on each video, as the box now draws it.
    const boxTop = y - (scale * boxHeight) / 2
    for (const video of box.children) {
        const shown = video.localName === "video" && laidOut(video)
        mark(video, FILL_VIDEO, shown)
        if (!shown) continue
        const at = (video.getBoundingClientRect().top - area.top) / scaled
        const along = (line: number) => (line - boxTop) / scale - at
        const lines = [0, clear.top, height - clear.bottom, height]
        lines.forEach((line, index) => setOwn(video, SHADES[index], pixels(along(line))))
    }
    return true
}

function unfill(box: Element): void {
    box.removeAttribute(FILL_BOX)
    for (const part of box.children) {
        part.removeAttribute(FILL_PART)
        part.removeAttribute(FILL_VIDEO)
        if (laidOut(part)) for (const name of SHADES) part.style.removeProperty(name)
    }
    if (!laidOut(box)) return
    for (const name of [FILL_SCALE, FILL_X, FILL_Y]) box.style.removeProperty(name)
}

/**
 * Fills the window of the page in `target` with the camera it shows (see
 * above), the frame the document goes in kept `clearance` from the window's
 * edges, and puts back a box that no longer shows one.
 */
export function fillFrame(
    target: Window | null | undefined,
    clearance: Clearance = FILL_CLEARANCE
): void {
    let shown: Document | undefined
    try {
        shown = target?.document
    } catch {
        return
    }
    const root = shown?.documentElement
    if (shown === undefined || root === undefined || root === null) return
    const filled = new Set<Element>()
    for (const video of shown.querySelectorAll("video")) {
        const box = video.parentElement
        if (
            box === null ||
            box === shown.body ||
            box === root ||
            !laidOut(box) ||
            shownTrack(video) === undefined
        ) {
            continue
        }
        if (fill(box, root.clientWidth, root.clientHeight, clearance)) filled.add(box)
    }
    for (const box of shown.querySelectorAll(`[${FILL_BOX}]`)) {
        if (!filled.has(box)) unfill(box)
    }
    mark(root, FILLED, filled.size > 0)
    if (filled.size > 0) addCameraStyle(shown)
}

/** Calls back again and again; returns how to stop. */
export type Repeat = (callback: () => void) => () => void

const everyFrame: Repeat = (callback) => {
    const timer = window.setInterval(callback, 16)
    return () => window.clearInterval(timer)
}

/**
 * Keeps the chosen camera, mirrored if it is the front one and filling the
 * frame as far as `clearance` (looked up on every tick) allows, in whatever
 * document the frame shows.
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
    repeat: Repeat = everyFrame,
    report?: (used: CameraUsed) => void,
    clearance: () => Clearance = () => FILL_CLEARANCE
): () => void {
    const apply = () => {
        chooseCamera(frame.contentWindow, facing, report)
        mirrorFrontCamera(frame.contentWindow)
        fillFrame(frame.contentWindow, clearance())
    }
    apply()
    return repeat(apply)
}

/**
 * Keeps a rear camera unmirrored and filling the frame as far as `clearance`
 * allows in whatever document the frame shows; its camera access is left as
 * the page has it. Returns how to stop.
 */
export function watchRearCamera(
    frame: Pick<HTMLIFrameElement, "contentWindow">,
    repeat: Repeat = everyFrame,
    clearance: () => Clearance = () => FILL_CLEARANCE
): () => void {
    const apply = () => {
        unmirrorRearCamera(frame.contentWindow)
        fillFrame(frame.contentWindow, clearance())
    }
    apply()
    return repeat(apply)
}
