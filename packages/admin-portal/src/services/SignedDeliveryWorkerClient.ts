// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

const MAGIC = "SEQUENT-EZIP"
export type SignedDeliveryReply =
    | {ok: true; bytes: Uint8Array<ArrayBuffer>; sha256: string}
    | {ok: false; reason: "size" | "decrypt" | "unavailable"}

export const isEncryptedSignedDeliveryFile = async (file: File): Promise<boolean> => {
    // Named encrypted input never falls through to the ordinary ZIP path, even
    // if its magic is damaged or it was produced by the legacy election importer.
    if (/\.ezip$/i.test(file.name)) return true
    const prefix = await new Promise<ArrayBuffer>((resolve, reject) => {
        const reader = new FileReader()
        reader.onload = () => resolve(reader.result as ArrayBuffer)
        reader.onerror = () => reject(new Error("Could not read configuration package"))
        reader.readAsArrayBuffer(file.slice(0, MAGIC.length))
    })
    const bytes = new Uint8Array(prefix)
    return bytes.length === MAGIC.length && bytes.every((byte, i) => byte === MAGIC.charCodeAt(i))
}

/** Version byte of a V2 envelope: messaging credentials travel beside the
 * signed ZIP and are unwrapped only by the server, never in this browser. */
export const CREDENTIALS_DELIVERY_VERSION = 2

/** The envelope version byte, or undefined when this is not an envelope. */
export const signedDeliveryVersion = async (file: File): Promise<number | undefined> => {
    const prefix = await new Promise<ArrayBuffer>((resolve, reject) => {
        const reader = new FileReader()
        reader.onload = () => resolve(reader.result as ArrayBuffer)
        reader.onerror = () => reject(new Error("Could not read configuration package"))
        reader.readAsArrayBuffer(file.slice(0, MAGIC.length + 1))
    })
    const bytes = new Uint8Array(prefix)
    if (bytes.length !== MAGIC.length + 1) return undefined
    if (!Array.from(MAGIC).every((char, i) => bytes[i] === char.charCodeAt(0))) return undefined
    return bytes[MAGIC.length]
}

const LOOPBACK_HOSTS = new Set(["localhost", "127.0.0.1", "[::1]"])

/** Only the installation-configured Hasura GraphQL URL; never a new hostname
 * from a package, an upload reply or a redirect. Permit HTTP only on loopback. */
export const secureUnwrapEndpoint = (
    endpoint: string | undefined,
    secure: boolean = globalThis.isSecureContext === true,
    origin: string = globalThis.location?.origin ?? ""
): URL | undefined => {
    if (!secure || !endpoint?.trim()) return
    try {
        const portal = new URL(origin)
        const target = new URL(endpoint, portal)
        const allowed = (url: URL) =>
            url.protocol === "https:" ||
            (url.protocol === "http:" && LOOPBACK_HOSTS.has(url.hostname))
        if (
            allowed(portal) &&
            allowed(target) &&
            (portal.protocol !== "https:" || target.protocol === "https:") &&
            !target.username &&
            !target.password &&
            !target.search &&
            !target.hash &&
            target.pathname.endsWith("/v1/graphql")
        ) {
            return target
        }
    } catch {
        // A malformed installation endpoint is not a fallback.
    }
}

export type ServerUnwrapReply =
    | {ok: true; sha256: string}
    | {ok: false; reason: "insecure" | "decrypt" | "mismatch" | "refused" | "unavailable"}

// A plain fetch, not Apollo: no cache, automatic replay or operation state
// captures the transfer password. Only this mutation receives the password.
const UNWRAP_MUTATION = `
    mutation UnwrapConfigurationPackage(
        $documentId: String!
        $password: String!
        $expectedSha256: String
    ) {
        unwrap_configuration_package(
            document_id: $documentId
            password: $password
            expected_sha256: $expectedSha256
        ) {
            sha256
            failure
        }
    }
`

/** Ask Hasura to make one synchronous internal request to Harvest. The
 * decrypted package, credential sidecar and password never come back. */
export const unwrapOnServer = async (
    hasuraUrl: string | undefined,
    documentId: string,
    password: string,
    token: string | undefined,
    signal: AbortSignal,
    expectedSha256?: string,
    fetchImpl: typeof fetch = (...args) => fetch(...args),
    secure: boolean = globalThis.isSecureContext === true,
    origin: string = globalThis.location?.origin ?? ""
): Promise<ServerUnwrapReply> => {
    const target = secureUnwrapEndpoint(hasuraUrl, secure, origin)
    if (!target) return {ok: false, reason: "insecure"}
    if (!token) return {ok: false, reason: "refused"}
    try {
        const response = await fetchImpl(target.href, {
            method: "POST",
            headers: {
                "Authorization": `Bearer ${token}`,
                "Content-Type": "application/json",
                "x-hasura-role": "tenant-write",
            },
            body: JSON.stringify({
                operationName: "UnwrapConfigurationPackage",
                query: UNWRAP_MUTATION,
                variables: {documentId, password, expectedSha256},
            }),
            credentials: "omit",
            cache: "no-store",
            redirect: "error",
            referrerPolicy: "no-referrer",
            signal,
        })
        if (response.status === 401 || response.status === 403)
            return {ok: false, reason: "refused"}
        if (!response.ok) return {ok: false, reason: "unavailable"}
        const {
            data,
            errors,
        }: {
            data?: {unwrap_configuration_package?: {sha256?: unknown; failure?: unknown}}
            errors?: {extensions?: {code?: unknown}}[]
        } = await response.json()
        // Never expose Hasura messages: some server or proxy errors can
        // describe an offending input. Only closed categories reach the UI.
        if (errors?.length) {
            const code = errors[0]?.extensions?.code
            return {
                ok: false,
                reason:
                    code === "access-denied" || code === "invalid-jwt" ? "refused" : "unavailable",
            }
        }
        const result = data?.unwrap_configuration_package
        if (
            result?.failure === null &&
            typeof result.sha256 === "string" &&
            /^[a-f0-9]{64}$/.test(result.sha256)
        ) {
            return {ok: true, sha256: result.sha256}
        }
        const reason = result?.failure
        if (reason === "decrypt" || reason === "mismatch" || reason === "refused")
            return {ok: false, reason}
    } catch {
        // Includes network errors, malformed JSON and attempted redirects.
    }
    return {ok: false, reason: "unavailable"}
}

export const unlockSignedDelivery = (
    file: File,
    password: string,
    signal: AbortSignal
): Promise<SignedDeliveryReply> =>
    new Promise((resolve) => {
        if (signal.aborted) return resolve({ok: false, reason: "unavailable"})
        const worker = new Worker(new URL("/signed-delivery-worker.js", document.baseURI), {
            type: "module",
        })
        const finish = (outcome: SignedDeliveryReply) => {
            worker.terminate()
            signal.removeEventListener("abort", abort)
            resolve(outcome)
        }
        const abort = () => finish({ok: false, reason: "unavailable"})
        signal.addEventListener("abort", abort, {once: true})
        worker.onmessage = (event: MessageEvent<SignedDeliveryReply>) => finish(event.data)
        worker.onerror = abort
        worker.onmessageerror = abort
        // The immutable input file is cloned, not buffered on the UI thread.
        // The transient password never goes to the upload or GraphQL request.
        try {
            worker.postMessage({file, password})
        } catch {
            abort()
        }
    })
