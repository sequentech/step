// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {webcrypto} from "node:crypto"
import {
    browserVoterKey,
    forgetBrowserVoterKey,
    holdsBrowserVoterKey,
    signCastWithBrowserVoterKey,
    signWithBrowserVoterKey,
} from "./BrowserVoterKey"

const BYTES = btoa("what the voter signs")

const decode = (text: string) => Uint8Array.from(atob(text), (char) => char.charCodeAt(0))

const verifies = async (publicKey: string, signature: string, bytes: string) => {
    const key = await webcrypto.subtle.importKey(
        "raw",
        decode(publicKey),
        {name: "ECDSA", namedCurve: "P-256"},
        false,
        ["verify"]
    )
    return webcrypto.subtle.verify(
        {name: "ECDSA", hash: "SHA-256"},
        key,
        decode(signature),
        decode(bytes)
    )
}

beforeAll(() => {
    Object.defineProperty(globalThis, "crypto", {value: webcrypto, configurable: true})
})
afterEach(() => {
    forgetBrowserVoterKey("election-1")
    forgetBrowserVoterKey("election-2")
    jest.restoreAllMocks()
})

it("makes one non-extractable P-256 key per election", async () => {
    const generateKey = jest.spyOn(webcrypto.subtle, "generateKey")
    const [first, again] = await Promise.all([
        browserVoterKey("election-1"),
        browserVoterKey("election-1"),
    ])
    expect(again).toBe(first)
    expect(await browserVoterKey("election-2")).not.toBe(first)
    expect(generateKey).toHaveBeenCalledTimes(2)
    expect(generateKey).toHaveBeenCalledWith({name: "ECDSA", namedCurve: "P-256"}, false, [
        "sign",
        "verify",
    ])
    const point = decode(first)
    expect(point).toHaveLength(65)
    expect(point[0]).toBe(4)
})

it("signs with the election's key, as r and s", async () => {
    const publicKey = await browserVoterKey("election-1")
    expect(await holdsBrowserVoterKey("election-1", publicKey)).toBe(true)
    const signature = await signWithBrowserVoterKey("election-1", publicKey, BYTES)
    expect(decode(signature)).toHaveLength(64)
    expect(await verifies(publicKey, signature, BYTES)).toBe(true)
    expect(await verifies(publicKey, signature, btoa("something else"))).toBe(false)
})

it("does not sign for another key or once the key is forgotten", async () => {
    const publicKey = await browserVoterKey("election-1")
    const otherKey = await browserVoterKey("election-2")
    expect(await holdsBrowserVoterKey("election-1", otherKey)).toBe(false)
    await expect(signWithBrowserVoterKey("election-1", otherKey, BYTES)).rejects.toThrow()
    forgetBrowserVoterKey("election-1")
    expect(await holdsBrowserVoterKey("election-1", publicKey)).toBe(false)
    await expect(signWithBrowserVoterKey("election-1", publicKey, BYTES)).rejects.toThrow()
    expect(await browserVoterKey("election-1")).not.toBe(publicKey)
})

it("signs the cast of a Ballot ID once", async () => {
    const publicKey = await browserVoterKey("election-1")
    const cast = await signCastWithBrowserVoterKey("election-1", publicKey, "FTBE-MHRX", BYTES)
    expect(await verifies(publicKey, cast, BYTES)).toBe(true)
    expect(await signCastWithBrowserVoterKey("election-1", publicKey, "FTBE-MHRX", BYTES)).toBe(
        cast
    )
    expect(await signCastWithBrowserVoterKey("election-1", publicKey, "G3JK-MHRX", BYTES)).not.toBe(
        cast
    )
})

it("makes a new key after a failed one", async () => {
    jest.spyOn(webcrypto.subtle, "generateKey").mockRejectedValueOnce(new Error("no key"))
    await expect(browserVoterKey("election-1")).rejects.toThrow("no key")
    const publicKey = await browserVoterKey("election-1")
    expect(await holdsBrowserVoterKey("election-1", publicKey)).toBe(true)
})
