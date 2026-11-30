// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {afterEach, describe, expect, it, vi} from "vitest"
import {CAPTURE_TOKEN_HEADER, takePhoto, uploadHoldingPhoto} from "./holding"
import {CaptureProblem} from "./types"

const upload = {url: "/realms/r/identity-verification/capture/holding", token: "one-time"}
const photo = new Blob([new Uint8Array([0xff, 0xd8, 0xff])], {type: "image/jpeg"})

function respond(status: number) {
    return vi.fn(async () => new Response("{}", {status}))
}

describe("uploadHoldingPhoto", () => {
    it("puts the photo with the page's one-time token", async () => {
        const fetcher = respond(200)

        await expect(uploadHoldingPhoto(upload, photo, fetcher)).resolves.toBeNull()

        expect(fetcher).toHaveBeenCalledTimes(1)
        const [url, init] = fetcher.mock.calls[0] as unknown as [string, RequestInit]
        expect(url).toBe(upload.url)
        expect(init.method).toBe("PUT")
        expect(init.body).toBe(photo)
        expect(init.credentials).toBe("omit")
        expect(init.headers).toEqual({
            [CAPTURE_TOKEN_HEADER]: "one-time",
            "Content-Type": "image/jpeg",
        })
    })

    it("asks for a new page when Keycloak no longer knows the token", async () => {
        await expect(uploadHoldingPhoto(upload, photo, respond(401))).resolves.toBe(
            CaptureProblem.InvalidToken
        )
    })

    it("reports a failed upload otherwise", async () => {
        await expect(uploadHoldingPhoto(upload, photo, respond(413))).resolves.toBe(
            CaptureProblem.Upload
        )
        const offline = vi.fn(async () => {
            throw new TypeError("Failed to fetch")
        })
        await expect(uploadHoldingPhoto(upload, photo, offline)).resolves.toBe(
            CaptureProblem.Upload
        )
    })
})

describe("takePhoto", () => {
    const videos: HTMLVideoElement[] = []
    afterEach(() => {
        for (const video of videos.splice(0)) {
            ;(video.srcObject as MediaStream).getTracks().forEach((track) => track.stop())
            video.remove()
        }
    })

    // A camera that sees red on its left and blue on its right.
    async function redThenBlue() {
        const canvas = document.createElement("canvas")
        canvas.width = 64
        canvas.height = 32
        const context = canvas.getContext("2d")!
        context.fillStyle = "#ff0000"
        context.fillRect(0, 0, 32, 32)
        context.fillStyle = "#0000ff"
        context.fillRect(32, 0, 32, 32)
        const video = document.createElement("video")
        video.muted = true
        video.srcObject = canvas.captureStream(5)
        document.body.append(video)
        videos.push(video)
        await video.play()
        return video
    }

    async function leftSide(photo: Blob | null) {
        expect(photo).not.toBeNull()
        const bitmap = await createImageBitmap(photo!)
        const canvas = document.createElement("canvas")
        canvas.width = bitmap.width
        canvas.height = bitmap.height
        const context = canvas.getContext("2d")!
        context.drawImage(bitmap, 0, 0)
        const [red, , blue] = context.getImageData(8, 16, 1, 1).data
        return red > blue ? "red" : "blue"
    }

    it("takes the frame as the video draws it", async () => {
        expect(await leftSide(await takePhoto(await redThenBlue()))).toBe("red")
    })

    it("turns back a frame the browser draws mirrored, so that it is sent as the camera sees", async () => {
        expect(await leftSide(await takePhoto(await redThenBlue(), true))).toBe("blue")
    })
})
