// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {describe, expect, it} from "vitest"
import {
    acceptsMessage,
    askFaceVerdict,
    captureReducer,
    FACE_RETRIES,
    FaceCheckPolicy,
    initialCaptureState,
    parseScanovateMessage,
    problemFor,
    shownProblem,
    type CaptureState,
    type VerdictFetch,
} from "./capture"
import {CaptureProblem, CaptureStage, ScanovateErrorCode, ScanovateMessageKind} from "./types"

const done = {
    type: "done",
    service_session_id: "session",
    message: "process completed successfully",
    result_path: "/result",
    session_data: {},
}

const error = (code: unknown) => ({
    type: "error",
    service_session_id: "session",
    message: "error",
    error_code: code,
    error_message: "message",
    result_path: "/result",
})

describe("parseScanovateMessage", () => {
    it("reads done and error messages", () => {
        expect(parseScanovateMessage(done)).toEqual({kind: ScanovateMessageKind.Done})
        expect(parseScanovateMessage(error(1003))).toEqual({
            kind: ScanovateMessageKind.Error,
            code: 1003,
        })
    })

    it("reads error codes sent as text and errors without a code", () => {
        expect(parseScanovateMessage(error("1014"))).toEqual({
            kind: ScanovateMessageKind.Error,
            code: 1014,
        })
        expect(parseScanovateMessage(error(undefined))).toEqual({
            kind: ScanovateMessageKind.Error,
            code: null,
        })
        expect(parseScanovateMessage(error("broken"))).toEqual({
            kind: ScanovateMessageKind.Error,
            code: null,
        })
    })

    it("ignores the loading messages, init and anything else", () => {
        for (const data of [
            "js-load-success",
            "js-load-error",
            "css-load-success",
            "css-load-error",
            "iframe-loaded",
            "ui-loaded",
            "hide-iframe",
            {type: "init", service_session_id: "session", message: "init"},
            {type: "unknown"},
            null,
            undefined,
            42,
            [],
        ]) {
            expect(parseScanovateMessage(data)).toBeNull()
        }
    })
})

describe("problemFor", () => {
    it("maps camera codes to the camera help", () => {
        for (const code of [
            ScanovateErrorCode.CameraPermissionBlocked,
            ScanovateErrorCode.CameraNotFound,
            ScanovateErrorCode.CouldNotOpenCamera,
        ]) {
            expect(problemFor(code)).toBe(CaptureProblem.Camera)
        }
    })

    it("tells a dismissed camera permission apart", () => {
        expect(problemFor(ScanovateErrorCode.CameraPermissionDismissed)).toBe(
            CaptureProblem.CameraDismissed
        )
    })

    it("maps expired sessions, invalid tokens and closing", () => {
        expect(problemFor(ScanovateErrorCode.SessionExpired)).toBe(CaptureProblem.Expired)
        expect(problemFor(ScanovateErrorCode.InvalidToken)).toBe(CaptureProblem.InvalidToken)
        expect(problemFor(ScanovateErrorCode.UserPressedClose)).toBe(CaptureProblem.Closed)
    })

    it("falls back to a generic problem", () => {
        expect(problemFor(ScanovateErrorCode.ServerError)).toBe(CaptureProblem.Generic)
        expect(problemFor(9999)).toBe(CaptureProblem.Generic)
        expect(problemFor(null)).toBe(CaptureProblem.Generic)
    })
})

describe("captureReducer", () => {
    const start = initialCaptureState()

    it("starts on the document scan", () => {
        expect(start).toEqual({
            stage: CaptureStage.Document,
            problem: null,
            attempt: 0,
            holding: false,
            faceCheck: FaceCheckPolicy.Direct,
            faceRetries: 0,
        })
    })

    it("moves from the document to the face and then to checking", () => {
        const face = captureReducer(start, {type: "done"})
        expect(face.stage).toBe(CaptureStage.Face)
        const checking = captureReducer(face, {type: "done"})
        expect(checking.stage).toBe(CaptureStage.Checking)
        expect(captureReducer(checking, {type: "done"})).toBe(checking)
    })

    it("shows the problem of an error and stays on the step", () => {
        const failed = captureReducer(start, {
            type: "error",
            code: ScanovateErrorCode.CameraNotFound,
        })
        expect(failed).toEqual({
            ...start,
            stage: CaptureStage.Document,
            problem: CaptureProblem.Camera,
        })
    })

    it("ignores messages while a problem is shown or once checking", () => {
        const failed = captureReducer(start, {type: "error", code: null})
        expect(captureReducer(failed, {type: "done"})).toBe(failed)
        expect(captureReducer(failed, {type: "error", code: 1003})).toBe(failed)
        const checking: CaptureState = {...start, stage: CaptureStage.Checking}
        expect(captureReducer(checking, {type: "error", code: 1003})).toBe(checking)
    })

    it("mounts the same step again on try again", () => {
        const face = captureReducer(start, {type: "done"})
        const failed = captureReducer(face, {
            type: "error",
            code: ScanovateErrorCode.UserPressedClose,
        })
        expect(captureReducer(failed, {type: "tryAgain"})).toEqual({
            ...start,
            stage: CaptureStage.Face,
            attempt: 1,
        })
    })

    it("takes the holding photo after the face when Keycloak asks for it", () => {
        const withHolding = initialCaptureState(true)
        const face = captureReducer(withHolding, {type: "done"})
        expect(face.stage).toBe(CaptureStage.Face)
        const holding = captureReducer(face, {type: "done"})
        expect(holding.stage).toBe(CaptureStage.Holding)
        expect(captureReducer(holding, {type: "done"}).stage).toBe(CaptureStage.Checking)
    })

    it("shows the page's own problems, such as a failed upload, and tries again", () => {
        const holding: CaptureState = {...initialCaptureState(true), stage: CaptureStage.Holding}
        const failed = captureReducer(holding, {type: "problem", problem: CaptureProblem.Upload})
        expect(failed).toEqual({...holding, problem: CaptureProblem.Upload})
        expect(captureReducer(failed, {type: "problem", problem: CaptureProblem.Camera})).toBe(
            failed
        )
        expect(captureReducer(failed, {type: "tryAgain"})).toEqual({
            ...holding,
            attempt: 1,
        })
        const checking: CaptureState = {...holding, stage: CaptureStage.Checking}
        expect(captureReducer(checking, {type: "problem", problem: CaptureProblem.Upload})).toBe(
            checking
        )
    })
})

describe("acceptsMessage", () => {
    const frame = {} as Window
    const other = {} as Window
    const page = "https://keycloak.example"
    const url = "https://keycloak.example/biometric/ocr/?token=t&case_id=c"

    it("accepts the current frame on the page's origin or the frame's", () => {
        expect(acceptsMessage({source: frame, origin: page}, frame, page, url)).toBe(true)
        expect(
            acceptsMessage(
                {source: frame, origin: "https://scan.example"},
                frame,
                page,
                "https://scan.example/ocr/"
            )
        ).toBe(true)
    })

    it("resolves relative frame URLs against the page", () => {
        expect(
            acceptsMessage({source: frame, origin: page}, frame, page, "/biometric/liveness/")
        ).toBe(true)
    })

    it("rejects other windows, other origins and missing frames", () => {
        expect(acceptsMessage({source: other, origin: page}, frame, page, url)).toBe(false)
        expect(
            acceptsMessage({source: frame, origin: "https://evil.example"}, frame, page, url)
        ).toBe(false)
        expect(acceptsMessage({source: null, origin: page}, null, page, url)).toBe(false)
        expect(acceptsMessage({source: frame, origin: page}, frame, page, "http://[")).toBe(true)
        expect(
            acceptsMessage({source: frame, origin: "https://scan.example"}, frame, page, "http://[")
        ).toBe(false)
    })
})

describe("fail fast after a failed face check", () => {
    const face: CaptureState = {...initialCaptureState(true), stage: CaptureStage.Face}

    it("goes straight to Keycloak's verdict, never to the holding step", () => {
        const failed = captureReducer(face, {type: "faceFailed"})
        expect(failed.stage).toBe(CaptureStage.Checking)
        // The same single submit as before: no try again, no new attempt here.
        expect(failed.attempt).toBe(face.attempt)
        expect(failed.problem).toBeNull()
    })

    it("still reaches the holding step after a passing face check", () => {
        expect(captureReducer(face, {type: "done"}).stage).toBe(CaptureStage.Holding)
    })

    it("only applies to the face check", () => {
        const document = initialCaptureState(true)
        expect(captureReducer(document, {type: "faceFailed"})).toBe(document)
        const holding: CaptureState = {...face, stage: CaptureStage.Holding}
        expect(captureReducer(holding, {type: "faceFailed"})).toBe(holding)
        const problem: CaptureState = {...face, problem: CaptureProblem.Generic}
        expect(captureReducer(problem, {type: "faceFailed"})).toBe(problem)
    })
})

describe("face check on an iPad", () => {
    const guided = initialCaptureState(true, FaceCheckPolicy.Guided)
    const face: CaptureState = {...guided, stage: CaptureStage.Face}

    it("waits on a step before the face check until the voter continues", () => {
        const before = captureReducer(guided, {type: "done"})
        expect(before.stage).toBe(CaptureStage.BeforeFace)
        // The finished document page saying done again moves nothing on.
        expect(captureReducer(before, {type: "done"})).toBe(before)
        const continued = captureReducer(before, {type: "continue"})
        // In the same frame: the step is not mounted again.
        expect(continued).toEqual({...before, stage: CaptureStage.Face})
    })

    it("only continues from the step before the face check", () => {
        expect(captureReducer(guided, {type: "continue"})).toBe(guided)
        expect(captureReducer(face, {type: "continue"})).toBe(face)
        const before: CaptureState = {
            ...guided,
            stage: CaptureStage.BeforeFace,
            problem: CaptureProblem.Generic,
        }
        expect(captureReducer(before, {type: "continue"})).toBe(before)
    })

    it("offers the face check once more after a failed one", () => {
        expect(FACE_RETRIES).toBe(1)
        const failed = captureReducer(face, {type: "faceFailed"})
        expect(failed).toEqual({...face, problem: CaptureProblem.FaceNotConfirmed})
        expect(captureReducer(failed, {type: "tryAgain"})).toEqual({
            ...face,
            attempt: 1,
            faceRetries: 1,
        })
    })

    it("sends the second failed face check to Keycloak's verdict, which counts it", () => {
        const failed = captureReducer(face, {type: "faceFailed"})
        const again = captureReducer(failed, {type: "tryAgain"})
        const second = captureReducer(again, {type: "faceFailed"})
        expect(second).toEqual({...again, stage: CaptureStage.Checking})
    })

    it("keeps the count through other problems on the way", () => {
        const again: CaptureState = {...face, attempt: 1, faceRetries: 1}
        const closed = captureReducer(again, {
            type: "error",
            code: ScanovateErrorCode.UserPressedClose,
        })
        const reopened = captureReducer(closed, {type: "tryAgain"})
        expect(reopened.faceRetries).toBe(1)
        expect(captureReducer(reopened, {type: "faceFailed"}).stage).toBe(CaptureStage.Checking)
    })
})

describe("face check on other devices", () => {
    const direct = initialCaptureState(true)

    it("goes straight from the document to the face check", () => {
        expect(captureReducer(direct, {type: "done"}).stage).toBe(CaptureStage.Face)
    })

    it("never offers another face check after a failed one", () => {
        const face: CaptureState = {...direct, stage: CaptureStage.Face}
        const failed = captureReducer(face, {type: "faceFailed"})
        expect(failed).toEqual({...face, stage: CaptureStage.Checking})
    })
})

describe("shownProblem", () => {
    it("shows a dismissed camera permission as its own card on an iPad", () => {
        expect(shownProblem(CaptureProblem.CameraDismissed, FaceCheckPolicy.Guided)).toBe(
            CaptureProblem.CameraDismissed
        )
    })

    it("shows it as the camera card elsewhere, as before", () => {
        expect(shownProblem(CaptureProblem.CameraDismissed, FaceCheckPolicy.Direct)).toBe(
            CaptureProblem.Camera
        )
    })

    it("leaves every other problem as it is", () => {
        for (const problem of Object.values(CaptureProblem)) {
            if (problem === CaptureProblem.CameraDismissed) continue
            expect(shownProblem(problem, FaceCheckPolicy.Direct)).toBe(problem)
            expect(shownProblem(problem, FaceCheckPolicy.Guided)).toBe(problem)
        }
    })
})

describe("askFaceVerdict", () => {
    const answers = (...results: (string | Error | number)[]) => {
        const calls: {url: string; token: string}[] = []
        const fetcher: VerdictFetch = async (url, init) => {
            calls.push({url, token: init.headers["X-Capture-Token"]})
            const next = results.shift()
            if (next instanceof Error) throw next
            if (typeof next === "number") return {ok: false, json: async () => ({})}
            return {ok: true, json: async () => ({result: next})}
        }
        return {fetcher, calls}
    }
    const noWait = {wait: async () => {}}

    it("tells a failed face check", async () => {
        const {fetcher, calls} = answers("failed")
        expect(await askFaceVerdict(fetcher, "/r/liveness", "tok", noWait)).toBe(false)
        expect(calls).toEqual([{url: "/r/liveness", token: "tok"}])
    })

    it("tells a passing face check", async () => {
        const {fetcher} = answers("passed")
        expect(await askFaceVerdict(fetcher, "/r/liveness", "tok", noWait)).toBe(true)
    })

    it("waits for a result still on its way", async () => {
        const {fetcher, calls} = answers("pending", "pending", "failed")
        expect(await askFaceVerdict(fetcher, "/r/liveness", "tok", noWait)).toBe(false)
        expect(calls).toHaveLength(3)
    })

    it("gives up, and the voter goes on, when no result comes", async () => {
        const {fetcher, calls} = answers("pending", "pending", "pending")
        expect(
            await askFaceVerdict(fetcher, "/r/liveness", "tok", {...noWait, tries: 3})
        ).toBeNull()
        expect(calls).toHaveLength(3)
    })

    it("goes on as before when Keycloak can't be asked", async () => {
        expect(
            await askFaceVerdict(answers(new Error("offline")).fetcher, "/u", "t", noWait)
        ).toBeNull()
        expect(await askFaceVerdict(answers(500).fetcher, "/u", "t", noWait)).toBeNull()
        expect(await askFaceVerdict(answers("weird").fetcher, "/u", "t", noWait)).toBeNull()
    })
})
