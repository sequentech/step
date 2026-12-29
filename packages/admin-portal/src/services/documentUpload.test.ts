// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {readFileSync} from "fs"
import {join} from "path"
import ts from "typescript"
import {UploadCheckStatus, UploadPurpose, UploadRefusal} from "@/gql/graphql"
import {DocumentUploadBackend, EUploadFailure, EUploadStage, uploadDocument} from "./documentUpload"

const FILE = {name: "voters.csv", type: "text/csv", size: 12} as File
const OPTIONS = {purpose: UploadPurpose.Import, isPublic: false}

type Check = {status: UploadCheckStatus; refusal?: UploadRefusal}

const backendAnswering = (...checks: Check[]) =>
    ({
        getUploadUrl: jest.fn().mockResolvedValue({url: "https://s3/pending", document_id: "doc"}),
        checkDocument: jest.fn(async (_documentId: string) => checks.shift()),
        putFile: jest.fn().mockResolvedValue(true),
        wait: jest.fn().mockResolvedValue(undefined),
    }) as jest.Mocked<DocumentUploadBackend>

const upload = (backend: DocumentUploadBackend, onStage = jest.fn()) =>
    uploadDocument(backend, FILE, OPTIONS, onStage)

describe("uploadDocument", () => {
    it("gives the document once the check ends", async () => {
        const backend = backendAnswering(
            {status: UploadCheckStatus.Checking},
            {status: UploadCheckStatus.Accepted}
        )
        const onStage = jest.fn()

        await expect(upload(backend, onStage)).resolves.toBe("doc")
        expect(onStage.mock.calls).toEqual([[EUploadStage.UPLOADING], [EUploadStage.CHECKING]])
        expect(backend.getUploadUrl).toHaveBeenCalledWith(
            expect.objectContaining({
                media_type: "text/csv",
                purpose: UploadPurpose.Import,
                is_public: false,
            })
        )
        expect(backend.checkDocument).toHaveBeenCalledTimes(2)
        expect(backend.wait).toHaveBeenCalledTimes(1)
    })

    it.each([
        [UploadRefusal.Malware, EUploadFailure.MALWARE],
        [UploadRefusal.Program, EUploadFailure.PROGRAM],
        [UploadRefusal.TooLarge, EUploadFailure.TOO_LARGE],
        [UploadRefusal.TooLargeToScan, EUploadFailure.TOO_LARGE_TO_SCAN],
        [UploadRefusal.WrongType, EUploadFailure.WRONG_TYPE],
    ])("gives no document for a file refused as %s", async (refusal, failure) => {
        const backend = backendAnswering({status: UploadCheckStatus.Refused, refusal})
        await expect(upload(backend)).rejects.toMatchObject({failure})
    })

    it("tells a scanner that is down from a refusal", async () => {
        const backend = backendAnswering({status: UploadCheckStatus.Unavailable})
        await expect(upload(backend)).rejects.toMatchObject({failure: EUploadFailure.UNAVAILABLE})
    })

    it("gives up on a check that never ends", async () => {
        const backend = backendAnswering()
        backend.checkDocument.mockResolvedValue({status: UploadCheckStatus.Checking})
        await expect(upload(backend)).rejects.toMatchObject({failure: EUploadFailure.UNAVAILABLE})
    })

    it("does not ask for the check of a file the store did not take", async () => {
        const backend = backendAnswering({status: UploadCheckStatus.Accepted})
        backend.putFile.mockResolvedValue(false)
        await expect(upload(backend)).rejects.toMatchObject({failure: EUploadFailure.FAILED})
        expect(backend.checkDocument).not.toHaveBeenCalled()
    })

    it("tells a file over the limit from other errors", async () => {
        const backend = backendAnswering()
        backend.getUploadUrl.mockRejectedValueOnce({
            graphQLErrors: [{extensions: {code: "UploadTooLarge"}}],
        })
        await expect(upload(backend)).rejects.toMatchObject({failure: EUploadFailure.TOO_LARGE})
        backend.getUploadUrl.mockRejectedValueOnce(new Error("network"))
        await expect(upload(backend)).rejects.toMatchObject({failure: EUploadFailure.FAILED})
    })

    it("keeps the reason when compiled to ES5, as the portal is", async () => {
        const path = join(__dirname, "documentUpload.ts")
        const {outputText} = ts.transpileModule(readFileSync(path, "utf8"), {
            compilerOptions: {target: ts.ScriptTarget.ES5, module: ts.ModuleKind.CommonJS},
        })
        const compiled = {} as typeof import("./documentUpload")
        const modules: Record<string, unknown> = {
            "@/gql/graphql": {UploadCheckStatus, UploadPurpose, UploadRefusal},
            "./graphqlActionError": {hasGraphQLActionErrorCode: () => false},
        }
        new Function("exports", "require", outputText)(compiled, (name: string) => modules[name])

        const backend = backendAnswering({
            status: UploadCheckStatus.Refused,
            refusal: UploadRefusal.Program,
        })
        const refused = compiled.uploadDocument(backend, FILE, OPTIONS, jest.fn())
        await expect(refused).rejects.toBeInstanceOf(compiled.DocumentUploadError)
        await expect(refused).rejects.toMatchObject({failure: EUploadFailure.PROGRAM})
    })
})
