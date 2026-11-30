// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {afterEach, describe, expect, it} from "vitest"
import {
    FrontCameraMirror,
    NORMAL_FIELD_ZOOM,
    facingOf,
    facingOfLabel,
    keepNormalField,
    normalFieldZoom,
    trackFacing,
} from "./camera"
import {
    CameraFacing,
    CameraRequestKind,
    CameraSession,
    CameraSwitching,
    HOLDING_CAMERA,
    SwitchOutcome,
    canSwitch,
    fallbackRequests,
    holdingCamera,
    mirroredByBrowser,
    mirrorsPreview,
    switchRequests,
    usableCameras,
    videoConstraints,
    type Camera,
    type CameraPolicy,
    type MediaDevicesLike,
    type PermissionsLike,
} from "./cameraSession"

const FRONT: Camera = {deviceId: "front", facing: CameraFacing.Front}
const BACK: Camera = {deviceId: "back", facing: CameraFacing.Rear}
const BACK_WIDE: Camera = {deviceId: "back-wide", facing: CameraFacing.Rear}
const BUILT_IN: Camera = {deviceId: "built-in", facing: null}
const EXTERNAL: Camera = {deviceId: "external", facing: null}

const SWITCHABLE: CameraPolicy = {preferred: CameraFacing.Front, switching: CameraSwitching.Allowed}
const FIXED: CameraPolicy = {preferred: CameraFacing.Front, switching: CameraSwitching.Fixed}

describe("the camera policy of the holding photo", () => {
    it("prefers the front camera and lets the voter switch", () => {
        expect(HOLDING_CAMERA).toEqual({
            preferred: CameraFacing.Front,
            switching: CameraSwitching.Allowed,
        })
    })

    it("starts with the camera last chosen on the device, and still lets the voter switch", () => {
        expect(holdingCamera(CameraFacing.Rear)).toEqual({
            preferred: CameraFacing.Rear,
            switching: CameraSwitching.Allowed,
        })
        expect(holdingCamera(CameraFacing.Front)).toEqual(HOLDING_CAMERA)
    })
})

describe("facingOf", () => {
    it("reads the two facings a camera can report", () => {
        expect(facingOf("user")).toBe(CameraFacing.Front)
        expect(facingOf("environment")).toBe(CameraFacing.Rear)
    })

    it("knows nothing of side cameras, missing or other values", () => {
        for (const value of ["left", "right", "", undefined, null, 3, ["user"]]) {
            expect(facingOf(value)).toBeNull()
        }
    })
})

describe("facingOfLabel", () => {
    it("reads the side in the names Chrome on Android and Safari give their cameras", () => {
        expect(facingOfLabel("camera2 1, facing front")).toBe(CameraFacing.Front)
        expect(facingOfLabel("camera2 0, facing back")).toBe(CameraFacing.Rear)
        expect(facingOfLabel("Front Camera")).toBe(CameraFacing.Front)
        expect(facingOfLabel("Front Ultra Wide Camera")).toBe(CameraFacing.Front)
        expect(facingOfLabel("Back Dual Wide Camera")).toBe(CameraFacing.Rear)
        expect(facingOfLabel("Rear camera")).toBe(CameraFacing.Rear)
    })

    it("tells no side for a computer's webcam, a hidden name or a word that only starts alike", () => {
        for (const label of [
            "FaceTime HD Camera",
            "Integrated Webcam",
            "Frontier USB",
            "",
            undefined,
        ]) {
            expect(facingOfLabel(label)).toBeNull()
        }
    })
})

type FakeTrack = {
    label: string
    getSettings?: () => MediaTrackSettings & {zoom?: number}
    getCapabilities?: () => MediaTrackCapabilities & {zoom?: {min?: number; max?: number}}
}

describe("trackFacing", () => {
    it("takes the side from the camera's settings first", () => {
        const track: FakeTrack = {
            label: "Back Camera",
            getSettings: () => ({facingMode: "user"}),
            getCapabilities: () => ({facingMode: ["environment"]}),
        }
        expect(trackFacing(track)).toBe(CameraFacing.Front)
    })

    it("falls back to the camera's capabilities, then to its name", () => {
        expect(
            trackFacing({
                label: "",
                getSettings: () => ({}),
                getCapabilities: () => ({facingMode: ["left", "user"]}),
            })
        ).toBe(CameraFacing.Front)
        expect(
            trackFacing({
                label: "Front Camera",
                getSettings: () => ({}),
                getCapabilities: () => ({}),
            })
        ).toBe(CameraFacing.Front)
        expect(trackFacing({label: "camera2 0, facing back"})).toBe(CameraFacing.Rear)
    })

    it("tells no side when nothing tells it, or when the capabilities can't be read", () => {
        expect(trackFacing(undefined)).toBeNull()
        expect(
            trackFacing({
                label: "USB Camera",
                getSettings: () => ({}),
                getCapabilities: () => {
                    throw new Error("not yet")
                },
            })
        ).toBeNull()
    })
})

describe("normalFieldZoom", () => {
    const camera = (
        label: string,
        facingMode: string,
        zoom?: {min?: number; max?: number},
        current?: number
    ): FakeTrack => ({
        label,
        getSettings: () => ({facingMode, ...(current === undefined ? {} : {zoom: current})}),
        getCapabilities: () => ({facingMode: [facingMode], ...(zoom === undefined ? {} : {zoom})}),
    })

    it("zooms an ultra wide front camera in to a phone's front camera's field", () => {
        expect(normalFieldZoom(camera("Front Ultra Wide Camera", "user", {max: 10}, 1))).toBe(
            NORMAL_FIELD_ZOOM
        )
        expect(normalFieldZoom(camera("Front Ultra Wide Camera", "user", {min: 1, max: 10}))).toBe(
            2
        )
    })

    it("zooms only as far as the camera goes", () => {
        expect(normalFieldZoom(camera("Front Ultra-wide Camera", "user", {max: 1.5}))).toBe(1.5)
    })

    it("leaves any other camera, one that can't zoom and one already zoomed in", () => {
        expect(normalFieldZoom(camera("Front Camera", "user", {max: 10}))).toBeNull()
        expect(normalFieldZoom(camera("camera2 1, facing front", "user", {max: 8}))).toBeNull()
        expect(
            normalFieldZoom(camera("Back Ultra Wide Camera", "environment", {max: 10}))
        ).toBeNull()
        expect(normalFieldZoom(camera("Front Ultra Wide Camera", "user"))).toBeNull()
        expect(normalFieldZoom(camera("Front Ultra Wide Camera", "user", {max: 10}, 2))).toBeNull()
    })
})

describe("keepNormalField", () => {
    const ultraWide = (applyConstraints: (c?: MediaTrackConstraints) => Promise<void>) => ({
        label: "Front Ultra Wide Camera",
        getSettings: () => ({facingMode: "user", zoom: 1}),
        getCapabilities: () => ({facingMode: ["user"], zoom: {min: 1, max: 10}}),
        getConstraints: () => ({facingMode: {ideal: "user"}, width: {ideal: 1280}}),
        applyConstraints,
    })

    it("keeps the constraints the camera was opened with, zoomed in", async () => {
        const applied: (MediaTrackConstraints | undefined)[] = []
        await keepNormalField(
            ultraWide(async (constraints) => {
                applied.push(constraints)
            })
        )
        expect(applied).toEqual([
            {facingMode: {ideal: "user"}, width: {ideal: 1280}, advanced: [{zoom: 2}]},
        ])
    })

    it("keeps the whole field when the browser won't zoom", async () => {
        await expect(
            keepNormalField(
                ultraWide(async () => {
                    throw new DOMException("No", "OverconstrainedError")
                })
            )
        ).resolves.toBeUndefined()
    })

    it("doesn't touch any other camera", async () => {
        const applied: unknown[] = []
        await keepNormalField({
            label: "camera2 1, facing front",
            getSettings: () => ({facingMode: "user"}),
            getCapabilities: () =>
                ({facingMode: ["user"], zoom: {min: 1, max: 8}}) as MediaTrackCapabilities,
            applyConstraints: async (constraints) => {
                applied.push(constraints)
            },
        })
        expect(applied).toEqual([])
    })
})

describe("usableCameras", () => {
    const device = (
        kind: MediaDeviceKind,
        deviceId: string,
        facingMode?: string[]
    ): MediaDeviceInfo =>
        ({
            kind,
            deviceId,
            groupId: "",
            label: "",
            toJSON: () => ({}),
            ...(facingMode === undefined ? {} : {getCapabilities: () => ({facingMode})}),
        }) as unknown as MediaDeviceInfo

    it("keeps the video inputs, with the facing the browser tells", () => {
        expect(
            usableCameras([
                device("audioinput", "mic"),
                device("videoinput", "front", ["user"]),
                device("videoinput", "back", ["environment"]),
                device("videoinput", "usb"),
                device("audiooutput", "speaker"),
            ])
        ).toEqual([FRONT, BACK, {deviceId: "usb", facing: null}])
    })

    it("leaves out cameras hidden before permission and repeated ones", () => {
        // Safari and Firefox list cameras without ids until the page may use one.
        expect(
            usableCameras([
                device("videoinput", ""),
                device("videoinput", ""),
                device("videoinput", "front", ["user"]),
                device("videoinput", "front", ["user"]),
            ])
        ).toEqual([FRONT])
    })

    it("takes the facing of the camera that is open when the list doesn't tell it", () => {
        expect(
            usableCameras([device("videoinput", "front"), device("videoinput", "back")], FRONT)
        ).toEqual([FRONT, {deviceId: "back", facing: null}])
    })
})

describe("canSwitch", () => {
    it("offers the switch wherever the browser gives more than one camera", () => {
        expect(canSwitch(SWITCHABLE, [FRONT, BACK])).toBe(true)
        expect(canSwitch(SWITCHABLE, [BUILT_IN, EXTERNAL])).toBe(true)
    })

    it("never offers a switch that leads nowhere", () => {
        expect(canSwitch(SWITCHABLE, [])).toBe(false)
        expect(canSwitch(SWITCHABLE, [FRONT])).toBe(false)
    })

    it("keeps the camera of a step that allows only one", () => {
        expect(canSwitch(FIXED, [FRONT, BACK])).toBe(false)
    })
})

describe("switchRequests", () => {
    it("turns a phone or tablet to its other side, with its other cameras as fallbacks", () => {
        expect(switchRequests(FRONT, [FRONT, BACK, BACK_WIDE])).toEqual([
            {kind: CameraRequestKind.Facing, facing: CameraFacing.Rear},
            {kind: CameraRequestKind.Device, deviceId: "back", facing: CameraFacing.Rear},
            {kind: CameraRequestKind.Device, deviceId: "back-wide", facing: CameraFacing.Rear},
        ])
        expect(switchRequests(BACK, [FRONT, BACK, BACK_WIDE])).toEqual([
            {kind: CameraRequestKind.Facing, facing: CameraFacing.Front},
            {kind: CameraRequestKind.Device, deviceId: "front", facing: CameraFacing.Front},
            {kind: CameraRequestKind.Device, deviceId: "back-wide", facing: CameraFacing.Rear},
        ])
    })

    it("turns to the other side when only the open camera tells its facing", () => {
        // iOS Safari tells the facing of the open track, not of the list.
        const back = {deviceId: "back", facing: null}
        expect(switchRequests(FRONT, [{deviceId: "front", facing: null}, back])).toEqual([
            {kind: CameraRequestKind.Facing, facing: CameraFacing.Rear},
            {kind: CameraRequestKind.Device, deviceId: "back", facing: null},
        ])
    })

    it("goes round the cameras of a computer, which tell no facing", () => {
        const third = {deviceId: "third", facing: null}
        expect(switchRequests(BUILT_IN, [BUILT_IN, EXTERNAL, third])).toEqual([
            {kind: CameraRequestKind.Device, deviceId: "external", facing: null},
            {kind: CameraRequestKind.Device, deviceId: "third", facing: null},
        ])
        expect(switchRequests(third, [BUILT_IN, EXTERNAL, third])).toEqual([
            {kind: CameraRequestKind.Device, deviceId: "built-in", facing: null},
            {kind: CameraRequestKind.Device, deviceId: "external", facing: null},
        ])
    })

    it("doesn't ask for a side no other camera has", () => {
        const otherFront = {deviceId: "front-2", facing: CameraFacing.Front}
        expect(switchRequests(FRONT, [FRONT, otherFront])).toEqual([
            {kind: CameraRequestKind.Device, deviceId: "front-2", facing: CameraFacing.Front},
        ])
    })

    it("tries every listed camera when the open one has no id", () => {
        expect(switchRequests({deviceId: "", facing: null}, [BUILT_IN, EXTERNAL])).toEqual([
            {kind: CameraRequestKind.Device, deviceId: "built-in", facing: null},
            {kind: CameraRequestKind.Device, deviceId: "external", facing: null},
        ])
    })
})

describe("fallbackRequests", () => {
    it("tries the other side first when the preferred camera didn't open", () => {
        expect(fallbackRequests(CameraFacing.Front, [FRONT, BACK, BUILT_IN])).toEqual([
            {kind: CameraRequestKind.Device, deviceId: "back", facing: CameraFacing.Rear},
            {kind: CameraRequestKind.Device, deviceId: "built-in", facing: null},
            {kind: CameraRequestKind.Device, deviceId: "front", facing: CameraFacing.Front},
        ])
    })

    it("has nothing to try before the camera is allowed", () => {
        expect(fallbackRequests(CameraFacing.Front, [])).toEqual([])
    })
})

describe("videoConstraints", () => {
    it("asks for the preferred side without requiring it, at the photo's resolution", () => {
        expect(
            videoConstraints({kind: CameraRequestKind.Preferred, facing: CameraFacing.Front})
        ).toEqual({facingMode: {ideal: "user"}, width: {ideal: 1280}, height: {ideal: 720}})
    })

    it("requires the side or the camera the voter switched to", () => {
        expect(
            videoConstraints({kind: CameraRequestKind.Facing, facing: CameraFacing.Rear})
        ).toEqual({facingMode: {exact: "environment"}, width: {ideal: 1280}, height: {ideal: 720}})
        expect(videoConstraints({kind: CameraRequestKind.Device, deviceId: "usb"})).toEqual({
            deviceId: {exact: "usb"},
            width: {ideal: 1280},
            height: {ideal: 720},
        })
    })
})

describe("mirrorsPreview", () => {
    it("mirrors the front camera and cameras of unknown side, as a mirror would", () => {
        expect(mirrorsPreview(FRONT)).toBe(true)
        expect(mirrorsPreview(BUILT_IN)).toBe(true)
        expect(mirrorsPreview(null)).toBe(true)
    })

    it("shows the rear camera as it sees", () => {
        expect(mirrorsPreview(BACK)).toBe(false)
    })

    it("leaves a front camera to a browser that draws it mirrored itself", () => {
        expect(mirrorsPreview(FRONT, FrontCameraMirror.Browser)).toBe(false)
        expect(mirrorsPreview(BUILT_IN, FrontCameraMirror.Browser)).toBe(true)
        expect(mirrorsPreview(BACK, FrontCameraMirror.Browser)).toBe(false)
    })
})

describe("mirroredByBrowser", () => {
    it("tells the front camera a browser draws mirrored itself", () => {
        expect(mirroredByBrowser(FRONT, FrontCameraMirror.Browser)).toBe(true)
        expect(mirroredByBrowser(FRONT, FrontCameraMirror.Page)).toBe(false)
    })

    it("tells no other camera", () => {
        expect(mirroredByBrowser(BACK, FrontCameraMirror.Browser)).toBe(false)
        expect(mirroredByBrowser(BUILT_IN, FrontCameraMirror.Browser)).toBe(false)
        expect(mirroredByBrowser(null, FrontCameraMirror.Browser)).toBe(false)
    })
})

const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms))

/**
 * Cameras that deliver real frames (a canvas stream each) and report their
 * settings as a browser would, like a phone that can't open two at once.
 */
type FakeCamera = Camera & {
    fails?: boolean
    reportsFacing?: boolean
    delayMs?: number
    label?: string
    zoom?: {min?: number; max: number}
}
class FakeDevices implements MediaDevicesLike {
    readonly opened: {constraints: MediaTrackConstraints; stream: MediaStream}[] = []
    readonly zoomed: {deviceId: string; constraints?: MediaTrackConstraints}[] = []
    readonly cameras: FakeCamera[]
    // Whether the browser can open a camera while another is open.
    readonly onlyOneAtATime: boolean

    constructor(cameras: FakeCamera[], onlyOneAtATime = true) {
        this.cameras = cameras
        this.onlyOneAtATime = onlyOneAtATime
    }

    live() {
        return this.opened.filter(({stream}) =>
            stream.getTracks().some((track) => track.readyState === "live")
        )
    }

    async enumerateDevices() {
        return this.cameras.map(
            ({deviceId}) =>
                ({kind: "videoinput", deviceId, groupId: "", label: ""}) as MediaDeviceInfo
        )
    }

    async getUserMedia(constraints?: MediaStreamConstraints) {
        const video = constraints?.video as MediaTrackConstraints
        if (this.onlyOneAtATime && this.live().length > 0) {
            throw new DOMException("Could not start video source", "NotReadableError")
        }
        const camera = this.pick(video)
        if (camera === undefined) {
            throw new DOMException("No such camera", "OverconstrainedError")
        }
        if (camera.fails) throw new DOMException("Could not start", "NotReadableError")
        if (camera.delayMs !== undefined) await wait(camera.delayMs)
        const canvas = document.createElement("canvas")
        canvas.width = 64
        canvas.height = 48
        canvas.getContext("2d")!.fillRect(0, 0, 64, 48)
        const stream = canvas.captureStream(5)
        const [track] = stream.getVideoTracks()
        const settings = track.getSettings()
        track.getSettings = () => ({
            ...settings,
            deviceId: camera.deviceId,
            ...(camera.reportsFacing === false || camera.facing === null
                ? {}
                : {facingMode: camera.facing === CameraFacing.Front ? "user" : "environment"}),
        })
        Object.defineProperty(track, "label", {value: camera.label ?? ""})
        track.getCapabilities = () =>
            ({...(camera.zoom === undefined ? {} : {zoom: camera.zoom})}) as MediaTrackCapabilities
        track.getConstraints = () => video
        track.applyConstraints = async (constraints) => {
            this.zoomed.push({deviceId: camera.deviceId, constraints})
        }
        this.opened.push({constraints: video, stream})
        return stream
    }

    private pick(video: MediaTrackConstraints): FakeCamera | undefined {
        const exactId = (video.deviceId as ConstrainDOMStringParameters | undefined)?.exact
        if (exactId !== undefined) return this.cameras.find((c) => c.deviceId === exactId)
        const facing = video.facingMode as ConstrainDOMStringParameters | undefined
        const want = facingOf(facing?.exact ?? facing?.ideal)
        const match = this.cameras.find((c) => c.facing === want)
        if (facing?.exact !== undefined) return match
        return match ?? this.cameras[0]
    }
}

/**
 * The browser's answer about the camera, which the test changes as a voter
 * answering the prompt would.
 */
class FakePermission extends EventTarget {
    constructor(public state: PermissionState) {
        super()
    }

    set(state: PermissionState) {
        this.state = state
        this.dispatchEvent(new Event("change"))
    }

    asPermissions(): PermissionsLike {
        return {query: async () => this}
    }
}

describe("CameraSession", () => {
    let session: CameraSession | null = null
    afterEach(() => session?.close())

    it("opens the preferred camera first", async () => {
        const devices = new FakeDevices([BACK, FRONT])
        session = new CameraSession(devices, SWITCHABLE)
        const opened = await session.start()
        expect(opened?.camera).toEqual(FRONT)
        expect(devices.opened[0].constraints.facingMode).toEqual({ideal: "user"})
    })

    it("tells the side of a camera from its name when its settings don't", async () => {
        const devices = new FakeDevices([{...BACK, reportsFacing: false, label: "Back Camera"}])
        session = new CameraSession(devices, SWITCHABLE)
        expect((await session.start())?.camera).toEqual(BACK)
    })

    it("zooms an ultra wide front camera to a normal field, and no other camera", async () => {
        const devices = new FakeDevices([
            {...FRONT, label: "Front Ultra Wide Camera", zoom: {max: 10}},
            {...BACK, label: "Back Ultra Wide Camera", zoom: {min: 0.5, max: 10}},
        ])
        session = new CameraSession(devices, SWITCHABLE)
        await session.start()
        expect(devices.zoomed).toEqual([
            {
                deviceId: "front",
                constraints: {...devices.opened[0].constraints, advanced: [{zoom: 2}]},
            },
        ])
        await session.switch(await session.cameras())
        expect(devices.zoomed).toHaveLength(1)
    })

    it("opens whichever camera there is when none faces the preferred side", async () => {
        const devices = new FakeDevices([BUILT_IN])
        session = new CameraSession(devices, SWITCHABLE)
        expect((await session.start())?.camera).toEqual(BUILT_IN)
    })

    it("lists the cameras with the facing of the open one", async () => {
        const devices = new FakeDevices([
            {...FRONT, reportsFacing: true},
            {...BACK, reportsFacing: true},
        ])
        session = new CameraSession(devices, SWITCHABLE)
        await session.start()
        // The fake list tells no facing, as iOS Safari's.
        expect(await session.cameras()).toEqual([FRONT, {deviceId: "back", facing: null}])
    })

    it("switches both ways, stopping the camera it leaves", async () => {
        const devices = new FakeDevices([FRONT, BACK])
        session = new CameraSession(devices, SWITCHABLE)
        await session.start()
        const cameras = await session.cameras()

        const toBack = await session.switch(cameras)
        expect(toBack.outcome).toBe(SwitchOutcome.Switched)
        expect(toBack.opened?.camera).toEqual(BACK)
        expect(devices.live()).toHaveLength(1)
        expect(devices.live()[0].stream).toBe(toBack.opened?.stream)

        const toFront = await session.switch(await session.cameras())
        expect(toFront.outcome).toBe(SwitchOutcome.Switched)
        expect(toFront.opened?.camera).toEqual(FRONT)
        expect(devices.live()).toHaveLength(1)
        expect(devices.live()[0].stream).toBe(toFront.opened?.stream)
    })

    it("goes round a computer's cameras by id", async () => {
        const devices = new FakeDevices([BUILT_IN, EXTERNAL], false)
        session = new CameraSession(devices, SWITCHABLE)
        await session.start()
        const switched = await session.switch(await session.cameras())
        expect(switched.opened?.camera).toEqual(EXTERNAL)
        expect(devices.opened[1].constraints.deviceId).toEqual({exact: "external"})
        expect(devices.live()).toHaveLength(1)
    })

    it("tries the next camera when the first choice won't open", async () => {
        const devices = new FakeDevices([FRONT, {...BACK, fails: true}, BACK_WIDE])
        session = new CameraSession(devices, SWITCHABLE)
        await session.start()
        const switched = await session.switch(await session.cameras())
        expect(switched.outcome).toBe(SwitchOutcome.Switched)
        expect(switched.opened?.camera).toEqual(BACK_WIDE)
    })

    it("goes back to the camera it had when no other opens", async () => {
        const devices = new FakeDevices([FRONT, {...BACK, fails: true}])
        session = new CameraSession(devices, SWITCHABLE)
        await session.start()
        const kept = await session.switch(await session.cameras())
        expect(kept.outcome).toBe(SwitchOutcome.Kept)
        expect(kept.opened?.camera).toEqual(FRONT)
        expect(devices.live()).toHaveLength(1)
    })

    it("reports the camera lost when not even the old one opens again", async () => {
        const cameras: FakeCamera[] = [{...FRONT}, {...BACK, fails: true}]
        const devices = new FakeDevices(cameras)
        session = new CameraSession(devices, SWITCHABLE)
        await session.start()
        const listed = await session.cameras()
        cameras[0].fails = true
        const lost = await session.switch(listed)
        expect(lost.outcome).toBe(SwitchOutcome.Lost)
        expect(lost.opened).toBeNull()
        expect(devices.live()).toHaveLength(0)
    })

    it("doesn't touch the camera of a step that allows only one, or of a single camera", async () => {
        const devices = new FakeDevices([FRONT, BACK])
        session = new CameraSession(devices, FIXED)
        const first = await session.start()
        const fixed = await session.switch(await session.cameras())
        expect(fixed.outcome).toBe(SwitchOutcome.Kept)
        expect(fixed.opened).toBeNull()
        expect(devices.live()[0].stream).toBe(first?.stream)
        session.close()

        const single = new FakeDevices([FRONT])
        session = new CameraSession(single, SWITCHABLE)
        await session.start()
        expect((await session.switch(await session.cameras())).outcome).toBe(SwitchOutcome.Kept)
        expect(single.opened).toHaveLength(1)
    })

    it("reports a camera the voter won't allow", async () => {
        const devices = new FakeDevices([FRONT])
        devices.getUserMedia = async () => {
            throw new DOMException("Permission denied", "NotAllowedError")
        }
        session = new CameraSession(devices, SWITCHABLE)
        expect(await session.start()).toBeNull()
    })

    it("stops the camera when the step closes, even one still opening", async () => {
        const devices = new FakeDevices([FRONT])
        session = new CameraSession(devices, SWITCHABLE)
        const starting = session.start()
        session.close()
        expect(await starting).toBeNull()
        expect(devices.live()).toHaveLength(0)

        session = new CameraSession(devices, SWITCHABLE)
        await session.start()
        session.close()
        expect(devices.live()).toHaveLength(0)
    })

    it("gives up on a camera that doesn't answer, and stops it when it answers late", async () => {
        const devices = new FakeDevices([FRONT, {...BACK, delayMs: 150}], false)
        session = new CameraSession(devices, SWITCHABLE, 40)
        await session.start()
        const kept = await session.switch(await session.cameras())
        expect(kept.outcome).toBe(SwitchOutcome.Kept)
        expect(kept.opened?.camera).toEqual(FRONT)
        await wait(300)
        // The rear camera answered after all: it is off, and only the front one is on.
        expect(devices.opened.map(({stream}) => stream)).toContain(kept.opened?.stream)
        expect(devices.opened.length).toBeGreaterThan(2)
        expect(devices.live()).toHaveLength(1)
        expect(devices.live()[0].stream).toBe(kept.opened?.stream)
    })

    it("waits as long as the voter takes to allow the camera", async () => {
        const devices = new FakeDevices([{...FRONT, delayMs: 150}])
        const permission = new FakePermission("prompt")
        session = new CameraSession(devices, SWITCHABLE, 40, permission.asPermissions())
        expect((await session.start())?.camera).toEqual(FRONT)

        // A browser that doesn't tell whether the camera is allowed: no limit either.
        session.close()
        session = new CameraSession(
            new FakeDevices([{...FRONT, delayMs: 150}]),
            SWITCHABLE,
            40,
            null
        )
        expect((await session.start())?.camera).toEqual(FRONT)
    })

    it("opens another camera when the step's camera doesn't answer although allowed", async () => {
        const devices = new FakeDevices([{...FRONT, delayMs: 300}, BACK], false)
        const permission = new FakePermission("granted")
        session = new CameraSession(devices, SWITCHABLE, 40, permission.asPermissions())
        const opened = await session.start()
        expect(opened?.camera).toEqual(BACK)
        await wait(400)
        // The front camera answered after all: it is off.
        expect(devices.live()).toHaveLength(1)
        expect(devices.live()[0].stream).toBe(opened?.stream)
    })

    it("starts the time once the voter allows the camera", async () => {
        const devices = new FakeDevices([{...FRONT, delayMs: 400}, BACK], false)
        const permission = new FakePermission("prompt")
        session = new CameraSession(devices, SWITCHABLE, 40, permission.asPermissions())
        const starting = session.start()
        await wait(100)
        // Still the prompt: nothing given up yet.
        expect(devices.opened).toHaveLength(0)
        permission.set("granted")
        expect((await starting)?.camera).toEqual(BACK)
    })

    it("asks a side that didn't answer only once", async () => {
        const devices = new FakeDevices([FRONT, {...BACK, delayMs: 150}, BACK_WIDE], false)
        session = new CameraSession(devices, SWITCHABLE, 40, null)
        await session.start()
        const asked: MediaTrackConstraints[] = []
        const getUserMedia = devices.getUserMedia.bind(devices)
        devices.getUserMedia = (constraints) => {
            asked.push(constraints?.video as MediaTrackConstraints)
            return getUserMedia(constraints)
        }
        // Chrome's list, which tells each camera's side.
        const switched = await session.switch([FRONT, BACK, BACK_WIDE])
        // The rear side by facing hung; the main rear camera isn't asked again by id.
        expect(switched.opened?.camera).toEqual(BACK_WIDE)
        expect(asked.map((video) => video.facingMode ?? video.deviceId)).toEqual([
            {exact: "environment"},
            {exact: "back-wide"},
        ])
        await wait(300)
        expect(devices.live()).toHaveLength(1)
    })

    it("opens another camera when the one in use goes away", async () => {
        const cameras: FakeCamera[] = [{...FRONT}, {...BACK}]
        const devices = new FakeDevices(cameras)
        session = new CameraSession(devices, SWITCHABLE)
        const first = await session.start()
        // Unplugged: gone from the list, and its track has ended.
        cameras.splice(0, 1)
        first?.stream.getTracks().forEach((track) => track.stop())
        const again = await session.reopen()
        expect(again?.camera).toEqual(BACK)
        expect(devices.live()).toHaveLength(1)
        expect(await session.cameras()).toEqual([BACK])
    })

    it("reports the camera lost when none answers after the one in use went away", async () => {
        const cameras: FakeCamera[] = [{...FRONT}]
        const devices = new FakeDevices(cameras)
        session = new CameraSession(devices, SWITCHABLE, 40)
        const first = await session.start()
        cameras[0].delayMs = 150
        first?.stream.getTracks().forEach((track) => track.stop())
        expect(await session.reopen()).toBeNull()
        await wait(300)
        expect(devices.live()).toHaveLength(0)
    })
})
