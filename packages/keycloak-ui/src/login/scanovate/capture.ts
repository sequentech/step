// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {
    CaptureProblem,
    CaptureStage,
    ScanovateErrorCode,
    ScanovateMessageKind,
    type ScanovateMessage,
} from "./types"

// The verdict never comes from the browser: Scanovate posts its results to
// Keycloak server to server. The page only follows the steps.

/** Reads what a Scanovate page posted to its parent; null for what the page ignores. */
export function parseScanovateMessage(data: unknown): ScanovateMessage | null {
    if (typeof data !== "object" || data === null || !("type" in data)) {
        return null
    }
    switch (data.type) {
        case "done":
            return {kind: ScanovateMessageKind.Done}
        case "error":
            return {
                kind: ScanovateMessageKind.Error,
                code: "error_code" in data ? errorCode(data.error_code) : null,
            }
        default:
            return null
    }
}

function errorCode(value: unknown): number | null {
    const code = typeof value === "string" && value.trim() !== "" ? Number(value) : value
    return typeof code === "number" && Number.isInteger(code) ? code : null
}

const PROBLEMS: Partial<Record<number, CaptureProblem>> = {
    [ScanovateErrorCode.CameraPermissionBlocked]: CaptureProblem.Camera,
    [ScanovateErrorCode.CameraNotFound]: CaptureProblem.Camera,
    [ScanovateErrorCode.CouldNotOpenCamera]: CaptureProblem.Camera,
    [ScanovateErrorCode.CameraPermissionDismissed]: CaptureProblem.CameraDismissed,
    [ScanovateErrorCode.SessionExpired]: CaptureProblem.Expired,
    [ScanovateErrorCode.InvalidToken]: CaptureProblem.InvalidToken,
    [ScanovateErrorCode.UserPressedClose]: CaptureProblem.Closed,
}

export function problemFor(code: number | null): CaptureProblem {
    return (code === null ? undefined : PROBLEMS[code]) ?? CaptureProblem.Generic
}

/** What the page does around the face check, by device. */
export enum FaceCheckPolicy {
    // Straight to the face check; a failed one goes to Keycloak's verdict.
    Direct = "DIRECT",
    // A step with the device's advice before the face check, and the face
    // check once more after a failed one (iPads: Center Stage).
    Guided = "GUIDED",
}

/**
 * How many more face checks a guided page offers after a failed one. The
 * page opens the face check again with the same token, and Keycloak keeps
 * only the last result of a token: a failure the page sends on to Keycloak is
 * counted, one it retries is not. So once per capture page, and every new
 * attempt comes with a new capture page.
 */
export const FACE_RETRIES = 1

/** The problem as the voter sees it: the dismissed camera has its own card on an iPad only. */
export function shownProblem(problem: CaptureProblem, faceCheck: FaceCheckPolicy): CaptureProblem {
    return problem === CaptureProblem.CameraDismissed && faceCheck !== FaceCheckPolicy.Guided
        ? CaptureProblem.Camera
        : problem
}

export type CaptureState = {
    stage: CaptureStage
    problem: CaptureProblem | null
    // Bumped to mount the step again: a Scanovate token allows a few sessions.
    attempt: number
    // Whether Keycloak asks for the photo of the voter holding their document.
    holding: boolean
    faceCheck: FaceCheckPolicy
    // The face checks the page opened again after a failed one.
    faceRetries: number
}

export type CaptureEvent =
    | {type: "done"}
    | {type: "error"; code: number | null}
    | {type: "problem"; problem: CaptureProblem}
    | {type: "tryAgain"}
    // Keycloak already has a failed face check: straight to its verdict, without
    // the photo holding the document, which could not change it.
    | {type: "faceFailed"}
    // The voter read the step before the face check.
    | {type: "continue"}

export function initialCaptureState(
    holding = false,
    faceCheck: FaceCheckPolicy = FaceCheckPolicy.Direct
): CaptureState {
    return {
        stage: CaptureStage.Document,
        problem: null,
        attempt: 0,
        holding,
        faceCheck,
        faceRetries: 0,
    }
}

function next(state: CaptureState): CaptureStage {
    switch (state.stage) {
        case CaptureStage.Document:
            return state.faceCheck === FaceCheckPolicy.Guided
                ? CaptureStage.BeforeFace
                : CaptureStage.Face
        case CaptureStage.BeforeFace:
            return CaptureStage.Face
        case CaptureStage.Face:
            return state.holding ? CaptureStage.Holding : CaptureStage.Checking
        case CaptureStage.Holding:
        case CaptureStage.Checking:
            return CaptureStage.Checking
    }
}

export function captureReducer(state: CaptureState, event: CaptureEvent): CaptureState {
    switch (event.type) {
        case "done":
            // Only the voter moves on from the step before the face check.
            if (
                state.problem !== null ||
                state.stage === CaptureStage.Checking ||
                state.stage === CaptureStage.BeforeFace
            ) {
                return state
            }
            return {...state, stage: next(state)}
        case "error":
            if (state.problem !== null || state.stage === CaptureStage.Checking) return state
            return {...state, problem: problemFor(event.code)}
        case "problem":
            if (state.problem !== null || state.stage === CaptureStage.Checking) return state
            return {...state, problem: event.problem}
        case "tryAgain":
            if (state.problem === null) return state
            return {
                ...state,
                problem: null,
                attempt: state.attempt + 1,
                faceRetries:
                    state.problem === CaptureProblem.FaceNotConfirmed
                        ? state.faceRetries + 1
                        : state.faceRetries,
            }
        case "faceFailed":
            if (state.problem !== null || state.stage !== CaptureStage.Face) return state
            if (state.faceCheck === FaceCheckPolicy.Guided && state.faceRetries < FACE_RETRIES) {
                return {...state, problem: CaptureProblem.FaceNotConfirmed}
            }
            return {...state, stage: CaptureStage.Checking}
        case "continue":
            if (state.problem !== null || state.stage !== CaptureStage.BeforeFace) return state
            return {...state, stage: next(state)}
    }
}

export function captureEvent(message: ScanovateMessage): CaptureEvent {
    return message.kind === ScanovateMessageKind.Done
        ? {type: "done"}
        : {type: "error", code: message.code}
}

/**
 * Only the embedded page that is showing speaks for the capture: its window
 * posted the message, from the page's own origin or the one of its URL.
 */
export function acceptsMessage(
    event: {source: unknown; origin: string},
    frame: Window | null | undefined,
    pageOrigin: string,
    frameUrl: string
): boolean {
    if (frame === null || frame === undefined || event.source !== frame) {
        return false
    }
    if (event.origin === pageOrigin) {
        return true
    }
    try {
        return event.origin === new URL(frameUrl, pageOrigin).origin
    } catch {
        return false
    }
}

// What Keycloak says of the face check: whether it passed, or null when it
// can't tell yet (or can't be asked), and the page goes on as before.
export type FaceVerdict = boolean | null

export type VerdictFetch = (
    url: string,
    init: {headers: Record<string, string>; cache: "no-store"; credentials: "same-origin"}
) => Promise<{ok: boolean; json: () => Promise<unknown>}>

/**
 * Asks Keycloak whether the face check that just ended passed, waiting a little
 * for Liveness Plus's result to reach it (it may come after the page says done).
 * Asking uses nothing up: the attempt is only counted when the form is sent, as
 * before. Any failure to ask is null, and the voter goes on to the next step.
 */
export async function askFaceVerdict(
    fetcher: VerdictFetch,
    url: string,
    token: string,
    {
        tries = 8,
        intervalMs = 500,
        wait = sleep,
    }: {tries?: number; intervalMs?: number; wait?: (ms: number) => Promise<void>} = {}
): Promise<FaceVerdict> {
    for (let attempt = 0; attempt < tries; attempt++) {
        if (attempt > 0) await wait(intervalMs)
        try {
            const response = await fetcher(url, {
                headers: {"X-Capture-Token": token},
                cache: "no-store",
                credentials: "same-origin",
            })
            if (!response.ok) return null
            const body = await response.json()
            const result =
                typeof body === "object" && body !== null && "result" in body ? body.result : null
            if (result === "passed") return true
            if (result === "failed") return false
            if (result !== "pending") return null
        } catch {
            return null
        }
    }
    return null
}

function sleep(ms: number): Promise<void> {
    return new Promise((resolve) => setTimeout(resolve, ms))
}
