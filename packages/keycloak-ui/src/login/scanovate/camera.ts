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
const MIRROR_STYLE = "sequent-front-camera-mirror"
const MIRROR_RULES = [
    `[${MIRROR_BOX}] { scale: -1 1 !important; }`,
    `[${MIRROR_VIDEO}] { transform: none !important; translate: var(${MIRROR_SHIFT}, 0px) 0 !important; }`,
    `[${MIRROR_BACK}] { scale: -1 1 !important; translate: var(${MIRROR_SHIFT}, 0px) 0 !important; }`,
    `[${MIRROR_SELF}] { transform: scaleX(-1) !important; }`,
    `[${UNMIRRORED}] { transform: none !important; }`,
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
    if (boxes.size > 0 || shown.querySelector(`[${MIRROR_SELF}]`) !== null) addMirrorStyle(shown)
}

/** Gives the page the mirror's style, once. */
function addMirrorStyle(shown: Document): void {
    if (shown.getElementById(MIRROR_STYLE) !== null || shown.head === null) return
    const style = shown.createElement("style")
    style.id = MIRROR_STYLE
    style.textContent = MIRROR_RULES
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
    if (any) addMirrorStyle(shown)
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
    repeat: Repeat = everyFrame,
    report?: (used: CameraUsed) => void
): () => void {
    const apply = () => {
        chooseCamera(frame.contentWindow, facing, report)
        mirrorFrontCamera(frame.contentWindow)
    }
    apply()
    return repeat(apply)
}

/**
 * Keeps a rear camera unmirrored in whatever document the frame shows; its
 * camera access is left as the page has it. Returns how to stop.
 */
export function watchRearCamera(
    frame: Pick<HTMLIFrameElement, "contentWindow">,
    repeat: Repeat = everyFrame
): () => void {
    const apply = () => unmirrorRearCamera(frame.contentWindow)
    apply()
    return repeat(apply)
}
