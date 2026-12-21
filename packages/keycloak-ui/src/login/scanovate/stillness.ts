// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

// The holding photo is taken once the camera image has been still for the
// realm's holding time: small grayscale samples of successive frames are
// compared. A short movement pauses the count; a longer one starts it again.

// Size of the samples the camera image is reduced to.
export const SAMPLE_WIDTH = 32
export const SAMPLE_HEIGHT = 24

// The image is drawn at this many times the sample's size, and each point of
// the sample is the mean of the block of pixels it covers. A browser drawing
// it at the sample's size can read only a few pixels for each point, and then
// fine detail, such as print on a document or on clothes, changes the sample
// as much when a hand holding the device shifts the image by a pixel or two
// as when the voter moves.
export const SAMPLE_BLOCK = 4
export const DRAWN_WIDTH = SAMPLE_WIDTH * SAMPLE_BLOCK
export const DRAWN_HEIGHT = SAMPLE_HEIGHT * SAMPLE_BLOCK

// The difference between two samples (0–255, see `difference`) from which the
// image counts as moving. Measured on 1280×720 frames sampled as the page does
// (stillness.test.ts): a dim room's sensor noise gives under 0.5; a hand
// holding the device, or a voter in front of a tablet on a stand, shifting the
// image by up to 1% of its width between samples, under 4.5; the device
// moving by 2% of the width between samples, or the voter by 3%, above 7.
export const STILL_THRESHOLD = 5

// A movement shorter than this pauses the count of an image that had been
// still for at least as long: a jolt of the hand, or a frame the camera gets
// wrong, doesn't start the holding time again. No photo is taken while the
// image moves.
export const GRACE_MS = 500

export type Stillness = {
    previous: Float32Array | null
    // How long the image has been still, short movements left out.
    stillMs: number
    // When the previous sample was taken, if the image was still then.
    stillAt: number | null
    // When the image started to move, while it moves.
    movingSince: number | null
}

export const STILL: Stillness = {previous: null, stillMs: 0, stillAt: null, movingSince: null}

/** Luma of each RGBA pixel. */
export function grayscale(rgba: Uint8ClampedArray): Uint8Array {
    const gray = new Uint8Array(rgba.length / 4)
    for (let pixel = 0; pixel < gray.length; pixel++) {
        const i = pixel * 4
        gray[pixel] = Math.round(0.299 * rgba[i] + 0.587 * rgba[i + 1] + 0.114 * rgba[i + 2])
    }
    return gray
}

/** The mean of each `block`×`block` block of an image `width` pixels wide. */
export function shrink(gray: Uint8Array, width: number, block: number): Float32Array {
    const columns = Math.floor(width / block)
    const rows = Math.floor(gray.length / width / block)
    const sample = new Float32Array(columns * rows)
    for (let y = 0; y < rows * block; y++) {
        for (let x = 0; x < columns * block; x++) {
            sample[Math.floor(y / block) * columns + Math.floor(x / block)] += gray[y * width + x]
        }
    }
    return sample.map((total) => total / (block * block))
}

/**
 * Samples whatever a source shows, such as a video's current frame; null
 * where the browser can't draw one.
 */
export function sampler(): ((source: CanvasImageSource) => Float32Array) | null {
    const canvas = document.createElement("canvas")
    canvas.width = DRAWN_WIDTH
    canvas.height = DRAWN_HEIGHT
    const context = canvas.getContext("2d", {willReadFrequently: true})
    if (context === null) return null
    context.imageSmoothingQuality = "high"
    return (source) => {
        context.drawImage(source, 0, 0, DRAWN_WIDTH, DRAWN_HEIGHT)
        const drawn = context.getImageData(0, 0, DRAWN_WIDTH, DRAWN_HEIGHT).data
        return shrink(grayscale(drawn), DRAWN_WIDTH, SAMPLE_BLOCK)
    }
}

/**
 * How much two samples of the same size differ: the mean absolute difference
 * of their points, once the change of the whole image's brightness is taken
 * out. A camera adjusting its exposure changes that with nothing moving.
 */
export function difference(a: ArrayLike<number>, b: ArrayLike<number>): number {
    if (a.length === 0) return 0
    let brighter = 0
    for (let i = 0; i < a.length; i++) brighter += b[i] - a[i]
    brighter /= a.length
    let total = 0
    for (let i = 0; i < a.length; i++) total += Math.abs(b[i] - a[i] - brighter)
    return total / a.length
}

/**
 * Takes the next sample of the camera image: how much of the holding time the
 * image has been still for (0 to 1), and whether it is time to take the photo.
 */
export function trackStillness(
    state: Stillness,
    sample: Float32Array,
    now: number,
    holdMs: number
): {state: Stillness; progress: number; captured: boolean} {
    const previous = state.previous
    const comparable = previous !== null && previous.length === sample.length
    const moving = !comparable || difference(previous, sample) >= STILL_THRESHOLD
    let next: Stillness
    if (moving) {
        const movingSince = state.movingSince ?? now
        const paused = comparable && state.stillMs >= GRACE_MS && now - movingSince < GRACE_MS
        next = {previous: sample, stillMs: paused ? state.stillMs : 0, stillAt: null, movingSince}
    } else {
        const stillMs = state.stillMs + (state.stillAt === null ? 0 : now - state.stillAt)
        next = {previous: sample, stillMs, stillAt: now, movingSince: null}
    }
    const progress = Math.min(next.stillMs / holdMs, 1)
    return {state: next, progress, captured: progress >= 1}
}

/** Whole seconds left of the holding time. */
export function secondsLeft(progress: number, seconds: number): number {
    return Math.max(0, Math.ceil((1 - progress) * seconds - 1e-9))
}
