// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {afterEach, beforeEach, describe, expect, test, vi} from "vitest"
import {TOKEN_HEADER} from "./capture/data"
import type {DocumentCaptureData} from "./document-capture"
import "./document-capture"
import {applyPolicy, show} from "./testing"

const broken = applyPolicy()
afterEach(() => expect(broken).toEqual([]))
beforeEach(() => localStorage.clear())

const SERVICE = new URL("./fixtures/service.html", import.meta.url).href
const data: DocumentCaptureData = {
    documentType: "passport",
    documentName: "passport",
    attemptsLeft: 3,
    maxAttempts: 3,
    ocr: {url: `${SERVICE}?page=ocr`},
    liveness: {url: `${SERVICE}?page=liveness`},
    texts: {
        scanovateAttemptsLeft: "{0} left",
        scanovateHoldingStepLead: "Hold your {0}",
    },
}
const holding = {url: "/photo", token: "secret", seconds: 0.3}

/** Shows the element, and what its frame says when somebody presses one of the buttons there. */
function showCapture(given: Partial<DocumentCaptureData> = {}) {
    const shown = show("sequent-document-capture", {...data, ...given})
    const {element} = shown
    const page = (name: string) =>
        vi.waitFor(() => {
            const frame = element.querySelector("iframe")
            const inside = frame?.contentDocument
            if (!inside?.URL.endsWith(`=${name}`) || inside.readyState !== "complete") {
                throw new Error(`${name} is not there: ${inside?.URL}`)
            }
            return {frame: frame!, inside}
        }, 5000)
    const press = async (name: string, id: string) =>
        (await page(name)).inside.getElementById(id)!.click()
    const heading = (key: string) =>
        vi.waitFor(() => expect(element.querySelector("h1, h2")?.textContent).toBe(key), 5000)
    return {...shown, page, press, heading}
}

/** Stands in for the server: keeps the photos, and answers with a status. */
function receivePhotos(status: number) {
    const photos: {method: string; url: string; token: string | null; type: string | null}[] = []
    const headers = new Map<string, string>()
    let request = {method: "", url: ""}
    vi.spyOn(XMLHttpRequest.prototype, "open").mockImplementation(
        (method: string, url: string | URL) => {
            request = {method, url: String(url)}
        }
    )
    vi.spyOn(XMLHttpRequest.prototype, "setRequestHeader").mockImplementation((name, value) => {
        headers.set(name, value)
    })
    vi.spyOn(XMLHttpRequest.prototype, "send").mockImplementation(function (
        this: XMLHttpRequest,
        body
    ) {
        const token = headers.get(TOKEN_HEADER) ?? null
        photos.push({...request, token, type: body instanceof Blob ? body.type : null})
        Object.defineProperty(this, "status", {value: status})
        this.dispatchEvent(new ProgressEvent("load"))
    })
    return photos
}

/**
 * The pattern of the browser's own test camera moves, and nobody can hold it still. This one is a
 * plain colour.
 */
function holdStill() {
    const canvas = document.createElement("canvas")
    Object.assign(canvas, {width: 320, height: 240})
    const context = canvas.getContext("2d")!
    const paint = () => {
        context.fillStyle = "#808080"
        context.fillRect(0, 0, 320, 240)
    }
    paint()
    const timer = setInterval(paint, 50)
    const streams: MediaStream[] = []
    vi.spyOn(navigator.mediaDevices, "getUserMedia").mockImplementation(async () => {
        const stream = canvas.captureStream(20)
        streams.push(stream)
        return stream
    })
    return {streams, stop: () => clearInterval(timer)}
}

describe("the service", () => {
    test("reads the document, checks the face, and then everything goes on", async () => {
        const {element, answers, page, press, heading} = showCapture()
        await heading("scanovateDocumentStepTitle")
        const {frame} = await page("ocr")
        expect(element.querySelector("dialog")?.matches(":modal")).toBe(true)
        expect(frame.allow).toContain("camera")
        expect(frame.title).toBe("scanovateDocumentFrameTitle")
        await press("ocr", "done")
        await heading("scanovateFaceStepTitle")
        // In the same frame, because a new one would ask about the camera again.
        expect((await page("liveness")).frame).toBe(frame)
        expect(answers).toEqual([])
        await press("liveness", "done")
        await heading("scanovateCheckingTitle")
        expect(element.querySelector("dialog")).toBeNull()
        expect(answers).toHaveLength(1)
        expect(answers[0]).toMatchObject({
            action: "capture",
            camera_requested: "back",
            camera_facing: "unknown",
            device_ipad: "false",
        })
    })

    test("is believed only if the message comes from its frame", async () => {
        const {answers, page, heading} = showCapture()
        await page("ocr")
        window.postMessage({type: "done"}, "*")
        await new Promise((resolve) => setTimeout(resolve, 100))
        await heading("scanovateDocumentStepTitle")
        expect(answers).toEqual([])
    })

    test("may fail, and then people can try again or start over", async () => {
        const {element, answers, button, press, heading, page} = showCapture()
        await press("ocr", "broken")
        await vi.waitFor(() => expect(element.querySelector("[role=alert]")).not.toBeNull())
        expect(element.querySelector("dialog")).toBeNull()
        expect(document.activeElement).toBe(element.querySelector("h2"))
        button("scanovateTryAgain").click()
        await heading("scanovateDocumentStepTitle")
        await press("ocr", "broken")
        await vi.waitFor(() => button("scanovateStartOver").click())
        expect(answers).toHaveLength(1)
        expect(answers[0]).toMatchObject({action: "retry"})
        void page
    })

    test("shows what the server says and how many attempts are left", () => {
        const {element} = showCapture({
            attemptsLeft: 2,
            message: {level: "error", text: "Not readable"},
        })
        const note = element.querySelector(".sequent-capture-note")
        expect(note?.querySelector("[role=alert]")?.textContent).toBe("Not readable")
        expect(note?.textContent).toContain("2 left")
    })
})

describe("the photo of the person with the document", () => {
    const reachPhoto = async (given: Partial<NonNullable<DocumentCaptureData["holding"]>> = {}) => {
        const shown = showCapture({holding: {...holding, ...given}})
        await shown.press("ocr", "done")
        await shown.press("liveness", "done")
        return shown
    }

    test("is taken by itself once the picture is still, and sent after a look at it", async () => {
        const camera = holdStill()
        const photos = receivePhotos(200)
        const {element, answers, button, heading} = await reachPhoto()
        await heading("scanovateHoldingStepTitle")
        expect(element.textContent).toContain("Hold your passport")
        await vi.waitFor(() => button("scanovateHoldingUse"), 10_000)
        expect(element.querySelector("canvas")?.width).toBe(320)
        expect(photos).toEqual([])
        button("scanovateHoldingUse").click()
        await vi.waitFor(() => expect(answers).toHaveLength(1))
        expect(photos).toEqual([
            {method: "PUT", url: "/photo", token: "secret", type: "image/jpeg"},
        ])
        expect(answers[0]).toMatchObject({action: "capture"})
        // No camera stays on.
        const tracks = camera.streams.flatMap((stream) => stream.getTracks())
        expect(tracks.map(({readyState}) => readyState)).toEqual(tracks.map(() => "ended"))
        camera.stop()
    })

    test("can be taken again", async () => {
        const camera = holdStill()
        const {element, button} = await reachPhoto()
        await vi.waitFor(() => button("scanovateHoldingRetake").click(), 10_000)
        expect(element.querySelector("canvas")).toBeNull()
        await vi.waitFor(() => button("scanovateHoldingRetake"), 10_000)
        camera.stop()
    })

    test.each([
        [401, "scanovateStartAgainTitle"],
        [500, "scanovateUploadProblemTitle"],
    ])("that is refused with %i leads to %s", async (status, title) => {
        const camera = holdStill()
        receivePhotos(status)
        const {button, heading, answers} = await reachPhoto()
        await vi.waitFor(() => button("scanovateHoldingUse").click(), 10_000)
        await heading(title)
        expect(answers).toEqual([])
        camera.stop()
    })

    test("needs a camera", async () => {
        vi.spyOn(navigator.mediaDevices, "getUserMedia").mockRejectedValue(new Error("no"))
        const {heading} = await reachPhoto()
        await heading("scanovateCameraProblemTitle")
    })

    test("may come from a file if the server says so", async () => {
        vi.spyOn(navigator.mediaDevices, "getUserMedia").mockRejectedValue(new Error("no"))
        const photos = receivePhotos(200)
        const {element, button} = await reachPhoto({file: true})
        const input = await vi.waitFor(() => {
            const found = element.querySelector<HTMLInputElement>("input[type=file]")
            if (found === null) throw new Error("There is no field")
            return found
        }, 5000)
        const canvas = document.createElement("canvas")
        Object.assign(canvas, {width: 4000, height: 3000})
        const blob = await new Promise<Blob | null>((done) => canvas.toBlob(done, "image/png"))
        const files = new DataTransfer()
        files.items.add(new File([blob!], "me.png", {type: "image/png"}))
        input.files = files.files
        input.dispatchEvent(new Event("change"))
        await vi.waitFor(() => button("scanovateHoldingUse").click(), 5000)
        // Smaller, and without anything that the file says about the place it was taken at.
        await vi.waitFor(() => expect(photos).toHaveLength(1))
        expect(photos[0]?.type).toBe("image/jpeg")
    })

    const livenessResult = {url: "/result", token: "other"}
    const refuseFace = () =>
        vi.spyOn(window, "fetch").mockImplementation(async () => Response.json({result: "failed"}))

    test("is not asked for if the face was not confirmed: the server says what comes next", async () => {
        const asked = refuseFace()
        const {answers} = await reachPhoto({livenessResult})
        await vi.waitFor(() => expect(answers).toHaveLength(1))
        expect(answers[0]).toMatchObject({action: "capture"})
        expect(asked).toHaveBeenCalledExactlyOnceWith(
            "/result",
            expect.objectContaining({headers: {[TOKEN_HEADER]: "other"}, credentials: "omit"})
        )
    })

    test("is not waited for by a page that is gone", async () => {
        let reply = (_: Response) => {}
        vi.spyOn(window, "fetch").mockReturnValue(new Promise((resolve) => (reply = resolve)))
        const {element, answers, heading} = await reachPhoto({livenessResult})
        await heading("scanovateCheckingTitle")
        element.remove()
        reply(Response.json({result: "failed"}))
        await new Promise((resolve) => setTimeout(resolve, 50))
        expect(answers).toEqual([])
        expect(element.childElementCount).toBe(0)
    })

    test("comes after another try with the face on an iPad, or a start on a phone", async () => {
        refuseFace()
        vi.spyOn(navigator, "platform", "get").mockReturnValue("MacIntel")
        vi.spyOn(navigator, "maxTouchPoints", "get").mockReturnValue(5)
        const clientBaseUrl = "https://vote.test/tenant/a/event/b/login"
        const {element, answers, button, heading, press} = showCapture({
            holding: {...holding, livenessResult},
            clientBaseUrl,
        })
        await press("ocr", "done")
        await heading("scanovateFaceStepTitle")
        expect(element.querySelector("[role=note]")?.textContent).toContain("scanovateIPadTip")
        await press("liveness", "done")
        await heading("scanovateFaceRetryTitle")
        expect(element.querySelector("details")?.textContent).toContain(
            "https://vote.test/tenant/a/event/b/enroll"
        )
        button("scanovateTryAgain").click()
        await heading("scanovateFaceStepTitle")
        expect(answers).toEqual([])
    })
})
