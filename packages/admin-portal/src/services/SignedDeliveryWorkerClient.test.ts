/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {
    CREDENTIALS_DELIVERY_VERSION,
    secureUnwrapEndpoint,
    signedDeliveryVersion,
    unwrapOnServer,
    type SealedPackageTransfer,
} from "./SignedDeliveryWorkerClient"

/** fetch's options, derived from fetch itself (no DOM global for lint). */
type FetchInit = NonNullable<Parameters<typeof globalThis.fetch>[1]>

const PASSWORD = "synthetic transfer password"
const SEALED = "header..iv.ciphertext.tag" as SealedPackageTransfer
const SHA = "ab".repeat(32)
const DOCUMENT = "00000000-0000-4000-8000-000000000007"
const PORTAL = "https://admin.example.invalid"
const HASURA = "https://api.example.invalid/v1/graphql"
const action = (result: {sha256: string | null; failure: string | null}) => ({
    data: {unwrap_configuration_package: result},
})

const envelope = (version: number) =>
    new File(
        [new Uint8Array([...Array.from("SEQUENT-EZIP", (c) => c.charCodeAt(0)), version, 1, 2])],
        "x.ezip"
    )

const answer = (status: number, body: unknown) =>
    ({ok: status >= 200 && status < 300, status, json: async () => body}) as unknown as Response

describe("server unwrap of packages with messaging credentials", () => {
    it("reads the envelope version without reading the payload", async () => {
        expect(await signedDeliveryVersion(envelope(CREDENTIALS_DELIVERY_VERSION))).toBe(2)
        expect(await signedDeliveryVersion(envelope(1))).toBe(1)
        expect(
            await signedDeliveryVersion(new File([new Uint8Array([80, 75, 3, 4])], "a.zip"))
        ).toBe(undefined)
    })

    it("accepts the configured HTTPS GraphQL endpoint or same-machine HTTP in local development", () => {
        expect(secureUnwrapEndpoint(HASURA, true, PORTAL)?.href).toBe(HASURA)
        expect(secureUnwrapEndpoint("/v1/graphql", true, PORTAL)?.href).toBe(PORTAL + "/v1/graphql")
        for (const host of ["localhost", "127.0.0.1", "[::1]"]) {
            const localGraph = `http://${host}:8080/v1/graphql`
            expect(secureUnwrapEndpoint(localGraph, true, "http://localhost:3002")?.href).toBe(
                localGraph
            )
            expect(secureUnwrapEndpoint(localGraph, true, PORTAL)).toBeUndefined()
        }
        for (const refused of [
            "http://localhost.example.invalid/v1/graphql",
            "http://192.168.8.11/v1/graphql",
            "https://admin.example.invalid/configuration-package-intake/unwrap",
            "https://user:pass@api.example.invalid/v1/graphql",
            HASURA + "?query=leak",
            HASURA + "#fragment",
            "ftp://localhost/v1/graphql",
            "",
            undefined,
        ]) {
            expect(secureUnwrapEndpoint(refused, true, PORTAL)).toBeUndefined()
        }
        expect(secureUnwrapEndpoint(HASURA, false, PORTAL)).toBeUndefined()
        expect(secureUnwrapEndpoint(HASURA, true, "")).toBeUndefined()
    })

    it("does not send the password without a token or secure configured endpoint", async () => {
        const fetchImpl = jest.fn()
        const signal = new AbortController().signal
        expect(
            await unwrapOnServer(HASURA, DOCUMENT, SEALED, "t", signal, fetchImpl, false, PORTAL)
        ).toEqual({ok: false, reason: "insecure"})
        expect(
            await unwrapOnServer(
                HASURA,
                DOCUMENT,
                SEALED,
                undefined,
                signal,
                fetchImpl,
                true,
                PORTAL
            )
        ).toEqual({ok: false, reason: "refused"})
        expect(fetchImpl).not.toHaveBeenCalled()
    })

    it("never fetches when its input is not a compact JWE", async () => {
        const fetchImpl = jest.fn()
        expect(
            await unwrapOnServer(
                HASURA,
                DOCUMENT,
                PASSWORD as SealedPackageTransfer,
                "t",
                new AbortController().signal,
                fetchImpl,
                true,
                PORTAL
            )
        ).toEqual({ok: false, reason: "decrypt"})
        expect(fetchImpl).not.toHaveBeenCalled()
    })

    it("posts one mutation to configured Hasura with the bearer and without cookies or redirect", async () => {
        const fetchImpl = jest.fn(async () => answer(200, action({sha256: SHA, failure: null})))
        const signal = new AbortController().signal
        const reply = await unwrapOnServer(
            HASURA,
            DOCUMENT,
            SEALED,
            "token",
            signal,
            fetchImpl,
            true,
            PORTAL
        )
        expect(reply).toEqual({ok: true, sha256: SHA})
        expect(fetchImpl).toHaveBeenCalledTimes(1)
        const [url, init] = fetchImpl.mock.calls[0] as unknown as [string, FetchInit]
        expect(url).toBe(HASURA)
        expect(init).toMatchObject({
            method: "POST",
            credentials: "omit",
            cache: "no-store",
            redirect: "error",
            referrerPolicy: "no-referrer",
            headers: {
                "Authorization": "Bearer token",
                "Content-Type": "application/json",
                "x-hasura-role": "tenant-write",
            },
        })
        expect(init.signal).toBe(signal)
        expect(JSON.parse(init.body as string)).toMatchObject({
            operationName: "UnwrapConfigurationPackage",
            query: expect.stringContaining("unwrap_configuration_package"),
            variables: {documentId: DOCUMENT, sealedTransfer: SEALED},
        })
        expect(init.body).not.toContain(PASSWORD)
        expect(JSON.parse(init.body as string).query).not.toContain("$password")
    })

    it("stops on a redirect without a second request or direct-route fallback", async () => {
        const fetchImpl = jest.fn(async (_url: string, init?: FetchInit) => {
            if (init?.redirect === "error") throw new TypeError("redirect")
            return answer(302, {})
        })
        expect(
            await unwrapOnServer(
                HASURA,
                DOCUMENT,
                SEALED,
                "t",
                new AbortController().signal,
                fetchImpl as unknown as typeof fetch,
                true,
                PORTAL
            )
        ).toEqual({ok: false, reason: "unavailable"})
        expect(fetchImpl).toHaveBeenCalledTimes(1)
    })

    it("maps action and transport failures to fixed reasons and never echoes a response body", async () => {
        const signal = new AbortController().signal
        const cases: [Response | Error, string][] = [
            [answer(200, action({sha256: null, failure: "mismatch"})), "mismatch"],
            [answer(200, action({sha256: null, failure: "decrypt"})), "decrypt"],
            [answer(200, action({sha256: null, failure: "refused"})), "refused"],
            [answer(200, action({sha256: null, failure: "unavailable"})), "unavailable"],
            [answer(200, action({sha256: null, failure: PASSWORD})), "unavailable"],
            [
                answer(200, {errors: [{message: PASSWORD, extensions: {code: "access-denied"}}]}),
                "refused",
            ],
            [
                answer(200, {
                    errors: [{message: PASSWORD, extensions: {code: "validation-failed"}}],
                }),
                "unavailable",
            ],
            [answer(200, action({sha256: "not-a-digest", failure: null})), "unavailable"],
            [answer(403, {message: PASSWORD}), "refused"],
            [answer(500, {message: PASSWORD}), "unavailable"],
            [new Error(PASSWORD), "unavailable"],
        ]
        for (const [result, reason] of cases) {
            const fetchImpl = jest.fn(async () => {
                if (result instanceof Error) throw result
                return result
            })
            const reply = await unwrapOnServer(
                HASURA,
                DOCUMENT,
                SEALED,
                "t",
                signal,
                fetchImpl,
                true,
                PORTAL
            )
            expect(reply).toEqual({ok: false, reason})
            expect(JSON.stringify(reply)).not.toContain(PASSWORD)
        }
    })
})
