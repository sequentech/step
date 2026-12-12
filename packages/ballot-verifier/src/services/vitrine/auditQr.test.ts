// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {QR_VECTOR, V43} from "../../fixtures/vitrineV43"
import {
    AUDIT_PAYLOAD_LENGTH,
    auditFile,
    auditFileName,
    auditFragment,
    auditQrUrl,
    bytesToHex,
    EAuditCodeProblem,
    encodeAuditPayload,
    hexToBytes,
    IAuditPayload,
    parseAuditFragment,
    policyHashOf,
} from "./auditQr"

const payload: IAuditPayload = {
    tenantId: QR_VECTOR.tenantId,
    eventId: V43.eventId,
    electionId: V43.electionId,
    ballotId: hexToBytes(V43.idHex),
    seed: hexToBytes(QR_VECTOR.seedHex),
    policyHash: policyHashOf(`sha256:${QR_VECTOR.policyHashHex}`),
}

test("encodes the vector payload byte for byte", () => {
    const bytes = encodeAuditPayload(payload)
    expect(bytes).toHaveLength(AUDIT_PAYLOAD_LENGTH)
    expect(bytesToHex(bytes)).toBe(QR_VECTOR.payloadHex)
    expect(auditFragment(payload)).toBe(QR_VECTOR.fragment)
    expect(auditQrUrl("http://127.0.0.1:18856", payload)).toBe(QR_VECTOR.url)
    expect(auditQrUrl("http://127.0.0.1:18856/", payload)).toBe(QR_VECTOR.url)
})

test("reads the vector fragment back, from a fragment or a whole URL", () => {
    for (const text of [QR_VECTOR.fragment, `#${QR_VECTOR.fragment}`, QR_VECTOR.url]) {
        const read = parseAuditFragment(text)
        expect(read.ok).toBe(true)
        if (!read.ok) return
        expect(read.payload.tenantId).toBe(QR_VECTOR.tenantId)
        expect(read.payload.eventId).toBe(V43.eventId)
        expect(read.payload.electionId).toBe(V43.electionId)
        expect(bytesToHex(read.payload.ballotId)).toBe(V43.idHex)
        expect(bytesToHex(read.payload.seed)).toBe(QR_VECTOR.seedHex)
        expect(bytesToHex(read.payload.policyHash)).toBe(QR_VECTOR.policyHashHex)
        expect(auditFragment(read.payload)).toBe(QR_VECTOR.fragment)
    }
})

test("tells a newer code from one that is not an audit code", () => {
    expect(parseAuditFragment(QR_VECTOR.fragment.replace(/^v1\./, "v2."))).toEqual({
        ok: false,
        problem: EAuditCodeProblem.NEWER,
    })
    for (const text of ["", "v1.", "v1.AAAA", "v0.AAAA", "hello", `${QR_VECTOR.fragment}AA`]) {
        expect(parseAuditFragment(text)).toEqual({ok: false, problem: EAuditCodeProblem.INVALID})
    }
})

test("saves the code as a small JSON file named after the short ID", () => {
    expect(JSON.parse(auditFile(payload))).toEqual({version: 1, qr: QR_VECTOR.fragment})
    expect(auditFileName(V43.short8)).toBe("ballot-audit-DWJY-KC3J.json")
})
