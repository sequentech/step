// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {describe, expect, it} from "vitest"
import {
    GRACE_MS,
    SAMPLE_HEIGHT,
    SAMPLE_WIDTH,
    STILL,
    STILL_THRESHOLD,
    difference,
    grayscale,
    sampler,
    secondsLeft,
    shrink,
    trackStillness,
    type Stillness,
} from "./stillness"

const flat = (value: number) => new Float32Array(16).fill(value)
// A sample whose left half differs from `flat(50)` by `by`: something moved.
const moved = (by: number) => flat(50).map((value, i) => (i < 8 ? value + by : value))

describe("grayscale", () => {
    it("weighs the channels of each pixel and drops alpha", () => {
        const rgba = new Uint8ClampedArray([
            255, 0, 0, 255, 0, 255, 0, 0, 0, 0, 255, 255, 10, 10, 10, 1,
        ])
        expect([...grayscale(rgba)]).toEqual([76, 150, 29, 10])
    })
})

describe("shrink", () => {
    it("averages each block", () => {
        const gray = new Uint8Array([0, 2, 10, 10, 4, 6, 20, 30])
        expect([...shrink(gray, 4, 2)]).toEqual([3, 17.5])
    })

    it("leaves out the pixels past the last whole block", () => {
        const gray = new Uint8Array([8, 8, 99, 8, 8, 99, 99, 99, 99])
        expect([...shrink(gray, 3, 2)]).toEqual([8])
    })
})

describe("difference", () => {
    it("is the mean absolute difference of the samples", () => {
        expect(difference(flat(10), flat(10))).toBe(0)
        expect(difference(new Float32Array([0, 100]), new Float32Array([100, 0]))).toBe(100)
        expect(difference(flat(50), moved(20))).toBe(10)
    })

    it("leaves out a change of the whole image's brightness, as of the exposure", () => {
        expect(difference(flat(10), flat(30))).toBe(0)
        expect(
            difference(
                flat(50),
                moved(20).map((value) => value + 7)
            )
        ).toBe(10)
    })

    it("is nothing for empty samples", () => {
        expect(difference(new Float32Array(0), new Float32Array(0))).toBe(0)
    })
})

describe("trackStillness", () => {
    const hold = 2000
    type Step = ReturnType<typeof trackStillness>
    // Feeds samples at the given times, from a still image of `flat(50)`.
    const run = (state: Stillness, samples: [number, Float32Array][]) => {
        let step: Step = {state, progress: 0, captured: false}
        for (const [now, sample] of samples) step = trackStillness(step.state, sample, now, hold)
        return step
    }
    const stillFor = (ms: number) =>
        run(STILL, [
            [0, flat(50)],
            [100, flat(50)],
            [100 + ms, flat(50)],
        ])
    // A sample every 100 ms from `from` to `to`, each unlike the one before.
    const shaking = (from: number, to: number) => {
        const samples: [number, Float32Array][] = []
        for (let now = from; now <= to; now += 100) {
            samples.push([now, (now / 100) % 2 === 0 ? moved(2 * STILL_THRESHOLD) : flat(50)])
        }
        return samples
    }

    it("needs two frames before it can tell the image is still", () => {
        const first = trackStillness(STILL, flat(50), 0, hold)
        expect(first.progress).toBe(0)
        expect(first.captured).toBe(false)
    })

    it("fills up while the image stays still and captures once the hold time passed", () => {
        let step = trackStillness(STILL, flat(50), 0, hold)
        step = trackStillness(step.state, flat(50), 100, hold)
        expect(step.progress).toBe(0)
        step = trackStillness(step.state, flat(51), 1100, hold)
        expect(step.progress).toBeCloseTo(0.5)
        expect(step.captured).toBe(false)
        step = trackStillness(step.state, flat(50), 2100, hold)
        expect(step.progress).toBe(1)
        expect(step.captured).toBe(true)
    })

    it("counts a difference under the threshold as still", () => {
        const step = run(stillFor(1000).state, [[1200, moved(2 * STILL_THRESHOLD - 1)]])
        expect(step.progress).toBeCloseTo(0.55)
    })

    it("pauses the count for a short movement, and takes no photo while it lasts", () => {
        const settled = stillFor(1800)
        expect(settled.progress).toBeCloseTo(0.9)
        const jolt = run(settled.state, shaking(2000, 1900 + GRACE_MS))
        expect(jolt.progress).toBeCloseTo(0.9)
        expect(jolt.captured).toBe(false)
        const last = jolt.state.previous!
        const after = run(jolt.state, [
            [2000 + GRACE_MS, last],
            [2100 + GRACE_MS, last],
        ])
        expect(after.progress).toBeCloseTo(0.95)
        expect(after.captured).toBe(false)
        const done = run(after.state, [[2200 + GRACE_MS, last]])
        expect(done.captured).toBe(true)
    })

    it("starts again when the image keeps moving for the grace period", () => {
        const settled = stillFor(1800)
        expect(run(settled.state, shaking(2000, 1900 + GRACE_MS)).progress).toBeCloseTo(0.9)
        const moving = run(settled.state, shaking(2000, 2000 + GRACE_MS))
        expect(moving.progress).toBe(0)
        const again = run(moving.state, shaking(2100 + GRACE_MS, 5000 + GRACE_MS))
        expect(again.progress).toBe(0)
        expect(again.captured).toBe(false)
    })

    it("starts again when the image moves before it settled", () => {
        const step = run(stillFor(GRACE_MS - 100).state, [[GRACE_MS + 100, moved(20)]])
        expect(step.progress).toBe(0)
    })

    it("never fills up while the image keeps moving", () => {
        let step = trackStillness(STILL, flat(50), 0, hold)
        for (let now = 100; now <= 5000; now += 100) {
            step = trackStillness(step.state, now % 200 === 0 ? flat(50) : moved(20), now, hold)
            expect(step.progress).toBe(0)
        }
        expect(step.captured).toBe(false)
    })

    it("treats a change of size as movement", () => {
        const settled = stillFor(1000)
        const resized = trackStillness(settled.state, new Float32Array(8).fill(50), 1200, hold)
        expect(resized.progress).toBe(0)
    })
})

describe("secondsLeft", () => {
    it("counts down whole seconds of the hold time", () => {
        expect(secondsLeft(0, 5)).toBe(5)
        expect(secondsLeft(0.5, 5)).toBe(3)
        expect(secondsLeft(0.99, 5)).toBe(1)
        expect(secondsLeft(1, 5)).toBe(0)
    })
})

// Frames of the size the page asks the camera for, of a voter holding their ID
// next to their face, with the fine detail of print and clothes, and the noise
// of a camera indoors: shifted as a hand holding the device or a voter in
// front of a stand moves them, and as the device or the voter moves.
const WIDTH = 1280
const HEIGHT = 720

function random(seed: number) {
    let state = seed >>> 0
    return () => {
        state = (state + 0x6d2b79f5) >>> 0
        let t = Math.imul(state ^ (state >>> 15), state | 1)
        t ^= t + Math.imul(t ^ (t >>> 7), t | 61)
        return ((t ^ (t >>> 14)) >>> 0) / 4294967296
    }
}

function layer(paint: (context: CanvasRenderingContext2D) => void) {
    const canvas = document.createElement("canvas")
    canvas.width = WIDTH
    canvas.height = HEIGHT
    paint(canvas.getContext("2d")!)
    return canvas
}

// Rows of short bars, as print looks from a distance.
function print(
    context: CanvasRenderingContext2D,
    x: number,
    y: number,
    rows: number,
    gap: number,
    size: number
) {
    for (let row = 0; row < rows; row++) {
        for (let column = 0; column < 24; column++) {
            context.fillRect(x + column * size * 2, y + row * gap, size + (column % 3), size)
        }
    }
}

const room = layer((context) => {
    const light = context.createLinearGradient(0, 0, 0, HEIGHT)
    light.addColorStop(0, "#8a8f96")
    light.addColorStop(1, "#4b4f55")
    context.fillStyle = light
    context.fillRect(0, 0, WIDTH, HEIGHT)
    context.fillStyle = "#c9c2b0"
    context.fillRect(80, 60, 260, 520)
    context.fillStyle = "#2c3e50"
    context.fillRect(980, 90, 220, 160)
})

const voter = layer((context) => {
    context.fillStyle = "#3a3d44"
    context.fillRect(380, 470, 520, 250)
    context.fillStyle = "#e8e8e8"
    print(context, 470, 520, 3, 30, 9)
    context.fillStyle = "#c68e6a"
    context.beginPath()
    context.ellipse(640, 330, 120, 160, 0, 0, Math.PI * 2)
    context.fill()
    context.fillStyle = "#1d1410"
    context.beginPath()
    context.ellipse(640, 220, 130, 80, 0, Math.PI, Math.PI * 2)
    context.fill()
    context.fillRect(585, 310, 30, 10)
    context.fillRect(665, 310, 30, 10)
    context.fillRect(610, 410, 60, 8)
    context.fillStyle = "#f2efe6"
    context.fillRect(820, 260, 300, 190)
    context.fillStyle = "#7a6a5a"
    context.fillRect(840, 290, 80, 100)
    context.fillStyle = "#222222"
    print(context, 935, 292, 9, 15, 3)
    context.fillStyle = "#c68e6a"
    context.fillRect(800, 300, 30, 120)
})

type Shot = {
    // Of the whole image, as the device moves; of the voter, in front of the room.
    device?: [number, number]
    voter?: [number, number]
    exposure?: number
}

function frame(shot: Shot, noise: number, next: () => number): HTMLCanvasElement {
    const [dx, dy] = shot.device ?? [0, 0]
    const [vx, vy] = shot.voter ?? [0, 0]
    const gain = shot.exposure ?? 1
    return layer((context) => {
        context.drawImage(room, dx, dy)
        context.drawImage(voter, dx + vx, dy + vy)
        const image = context.getImageData(0, 0, WIDTH, HEIGHT)
        const pixels = image.data
        for (let i = 0; i < pixels.length; i += 4) {
            const grain =
                noise *
                Math.sqrt(-2 * Math.log(Math.max(next(), 1e-9))) *
                Math.cos(2 * Math.PI * next())
            for (let channel = 0; channel < 3; channel++) {
                pixels[i + channel] = pixels[i + channel] * gain + grain
            }
        }
        context.putImageData(image, 0, 0)
    })
}

describe("camera frames", () => {
    const sample = sampler()!
    const next = random(15425)
    // How much the sample changes from a still frame to the shot, both with
    // the camera's noise.
    const change = (shot: Shot, noise = 4) =>
        difference(sample(frame({}, noise, next)), sample(frame(shot, noise, next)))

    it("are reduced to samples of the sample's size", () => {
        expect(sample(frame({}, 0, next))).toHaveLength(SAMPLE_WIDTH * SAMPLE_HEIGHT)
    })

    it("stay still with the noise of a dim room", () => {
        expect(change({}, 10)).toBeLessThan(STILL_THRESHOLD / 5)
    })

    it("stay still in a hand holding the device", () => {
        expect(change({device: [2, 1]})).toBeLessThan(STILL_THRESHOLD / 2)
        expect(change({device: [8, 3]})).toBeLessThan(STILL_THRESHOLD)
    })

    it("stay still with a voter in front of a tablet on a stand", () => {
        expect(change({voter: [6, 2]})).toBeLessThan(STILL_THRESHOLD / 2)
        expect(change({voter: [10, 3]})).toBeLessThan(STILL_THRESHOLD)
    })

    it("stay still while the camera adjusts its exposure", () => {
        expect(change({exposure: 1.06})).toBeLessThan(STILL_THRESHOLD * 0.6)
    })

    it("move when the device moves", () => {
        expect(change({device: [24, 8]})).toBeGreaterThan(STILL_THRESHOLD * 1.4)
    })

    it("move when the voter moves", () => {
        expect(change({voter: [40, 12]})).toBeGreaterThan(STILL_THRESHOLD * 1.2)
    })
})
