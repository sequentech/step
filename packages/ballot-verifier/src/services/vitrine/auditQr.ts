// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// The audit QR code (v43 plan, section 3.7): what the audit screen gives a
// second device so that a hub's ballot verifier can open the audited ballot
// there. Payload v1 is 145 bytes:
//
//   0x01 || tenant UUID (16) || event UUID (16) || election UUID (16)
//        || ballot ID (32) || seed (32) || policy hash (32)
//
// and the QR holds `<verifier base>audit#v1.<base64url, no padding>`. The
// seed derives every ciphertext's randomness, so whoever holds the code can
// open the ballot: it is shown only on the audit screen, after the audit,
// when the ballot can no longer be cast. This is the ballot verifier's twin of
// packages/voting-portal/src/services/vitrine/auditQr.ts: keep them the same.

export const AUDIT_QR_VERSION = 1
export const AUDIT_PAYLOAD_LENGTH = 145
/** The ballot verifier's route that opens an audit code. */
export const AUDIT_SCAN_ROUTE = "audit"

export interface IAuditPayload {
    tenantId: string
    eventId: string
    electionId: string
    /** The 32-byte ballot ID (the Tracking ID's digest). */
    ballotId: Uint8Array
    /** The 32-byte audit seed. */
    seed: Uint8Array
    /** The 32-byte SHA-256 of the sealed policy (`sha256:<hex>` without the prefix). */
    policyHash: Uint8Array
}

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/

export const hexToBytes = (hex: string, length?: number): Uint8Array => {
    const clean = hex.trim().toLowerCase()
    if (!/^([0-9a-f]{2})*$/.test(clean)) throw new TypeError("not hex")
    const out = new Uint8Array(clean.length / 2)
    for (let i = 0; i < out.length; i++) out[i] = parseInt(clean.slice(2 * i, 2 * i + 2), 16)
    if (length !== undefined && out.length !== length) throw new TypeError(`not ${length} bytes`)
    return out
}

export const bytesToHex = (bytes: Uint8Array): string =>
    Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("")

const uuidBytes = (uuid: string): Uint8Array => {
    const id = uuid.trim().toLowerCase()
    if (!UUID.test(id)) throw new TypeError("not a UUID")
    return hexToBytes(id.replace(/-/g, ""), 16)
}

const uuidText = (bytes: Uint8Array): string => {
    const h = bytesToHex(bytes)
    return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`
}

const B64URL = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"

export const base64url = (bytes: Uint8Array): string => {
    let out = ""
    for (let i = 0; i < bytes.length; i += 3) {
        const n = (bytes[i] << 16) | ((bytes[i + 1] ?? 0) << 8) | (bytes[i + 2] ?? 0)
        const chars = Math.min(4, Math.ceil(((bytes.length - i) * 8) / 6))
        for (let j = 0; j < chars; j++) out += B64URL[(n >> (18 - 6 * j)) & 63]
    }
    return out
}

export const fromBase64url = (text: string): Uint8Array => {
    if (!/^[A-Za-z0-9_-]*$/.test(text) || text.length % 4 === 1)
        throw new TypeError("not base64url")
    const out: number[] = []
    for (let i = 0; i < text.length; i += 4) {
        const chunk = text.slice(i, i + 4)
        let n = 0
        for (let j = 0; j < 4; j++) n = (n << 6) | (j < chunk.length ? B64URL.indexOf(chunk[j]) : 0)
        const bytes = chunk.length - 1
        for (let j = 0; j < bytes; j++) out.push((n >> (16 - 8 * j)) & 255)
    }
    return Uint8Array.from(out)
}

/** The 145-byte payload v1. Throws on malformed input. */
export const encodeAuditPayload = (p: IAuditPayload): Uint8Array => {
    if (p.ballotId.length !== 32 || p.seed.length !== 32 || p.policyHash.length !== 32) {
        throw new TypeError("ballot ID, seed and policy hash are 32 bytes each")
    }
    const out = new Uint8Array(AUDIT_PAYLOAD_LENGTH)
    out[0] = AUDIT_QR_VERSION
    out.set(uuidBytes(p.tenantId), 1)
    out.set(uuidBytes(p.eventId), 17)
    out.set(uuidBytes(p.electionId), 33)
    out.set(p.ballotId, 49)
    out.set(p.seed, 81)
    out.set(p.policyHash, 113)
    return out
}

/** The fragment the QR's URL ends with, without `#`: `v1.<base64url>`. */
export const auditFragment = (p: IAuditPayload): string =>
    `v${AUDIT_QR_VERSION}.${base64url(encodeAuditPayload(p))}`

/** The QR's text: the ballot verifier's audit route with the fragment. The
 * fragment never reaches the verifier's server. */
export const auditQrUrl = (verifier: string, p: IAuditPayload): string => {
    const base = verifier.endsWith("/") ? verifier : `${verifier}/`
    return `${base}${AUDIT_SCAN_ROUTE}#${auditFragment(p)}`
}

export enum EAuditCodeProblem {
    /** A later version of the code than this verifier reads. */
    NEWER = "newer",
    /** Not an audit code. */
    INVALID = "invalid",
}

export type TAuditCode =
    | {ok: true; payload: IAuditPayload}
    | {ok: false; problem: EAuditCodeProblem}

/** Reads a fragment (with or without `#`) or a whole audit URL. */
export const parseAuditFragment = (text: string): TAuditCode => {
    const fragment = (text.includes("#") ? text.slice(text.indexOf("#") + 1) : text).trim()
    const match = /^v(\d{1,4})\.(.*)$/.exec(fragment)
    if (!match) return {ok: false, problem: EAuditCodeProblem.INVALID}
    if (Number(match[1]) !== AUDIT_QR_VERSION) {
        return {
            ok: false,
            problem:
                Number(match[1]) > AUDIT_QR_VERSION
                    ? EAuditCodeProblem.NEWER
                    : EAuditCodeProblem.INVALID,
        }
    }
    try {
        const bytes = fromBase64url(match[2])
        if (bytes.length !== AUDIT_PAYLOAD_LENGTH || bytes[0] !== AUDIT_QR_VERSION) {
            return {ok: false, problem: EAuditCodeProblem.INVALID}
        }
        return {
            ok: true,
            payload: {
                tenantId: uuidText(bytes.slice(1, 17)),
                eventId: uuidText(bytes.slice(17, 33)),
                electionId: uuidText(bytes.slice(33, 49)),
                ballotId: bytes.slice(49, 81),
                seed: bytes.slice(81, 113),
                policyHash: bytes.slice(113, 145),
            },
        }
    } catch {
        return {ok: false, problem: EAuditCodeProblem.INVALID}
    }
}

/** The save-file fallback (`ballot-audit-<short ID>.json`). */
export const auditFile = (p: IAuditPayload): string =>
    `${JSON.stringify({version: AUDIT_QR_VERSION, qr: auditFragment(p)})}\n`

export const auditFileName = (shortId: string): string =>
    `ballot-audit-${shortId.replace(/[^0-9A-Za-z-]/g, "")}.json`

/** `sha256:<hex>` → the 32 bytes. */
export const policyHashOf = (policyId: string): Uint8Array =>
    hexToBytes(policyId.replace(/^sha256:/, ""), 32)
