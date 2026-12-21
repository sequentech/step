// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// In events whose voter signing policy is with-credential, the voter signs
// with an ECDSA P-256 key the browser makes non-extractable: page scripts can
// sign with it but cannot read it. Each election has one, kept in memory
// until the ballot is cast or the page is left.

const KEY_ALGORITHM: EcKeyGenParams = {name: "ECDSA", namedCurve: "P-256"}
const SIGNATURE_ALGORITHM: EcdsaParams = {name: "ECDSA", hash: "SHA-256"}

interface IBrowserVoterKey {
    privateKey: CryptoKey
    // Base64 of the raw (uncompressed) public point, as ballots carry it.
    publicKey: string
    // The Cast signature of each Ballot ID, so that a retried cast sends the
    // signature the ballot box may already have stored.
    castSignatures: Map<string, string>
}

const keys = new Map<string, Promise<IBrowserVoterKey>>()

const toBase64 = (bytes: ArrayBuffer): string =>
    btoa(Array.from(new Uint8Array(bytes), (byte) => String.fromCharCode(byte)).join(""))

const fromBase64 = (text: string): Uint8Array<ArrayBuffer> =>
    Uint8Array.from(atob(text), (char) => char.charCodeAt(0))

const generateKey = async (): Promise<IBrowserVoterKey> => {
    const {privateKey, publicKey} = await crypto.subtle.generateKey(KEY_ALGORITHM, false, [
        "sign",
        "verify",
    ])
    return {
        privateKey,
        publicKey: toBase64(await crypto.subtle.exportKey("raw", publicKey)),
        castSignatures: new Map(),
    }
}

/** The base64 public key of the election's key, made on first use. */
export const browserVoterKey = async (electionId: string): Promise<string> => {
    let key = keys.get(electionId)
    if (!key) {
        key = generateKey()
        keys.set(electionId, key)
        key.catch(() => {
            if (keys.get(electionId) === key) keys.delete(electionId)
        })
    }
    return (await key).publicKey
}

const heldKey = async (
    electionId: string,
    voterSigningPk: string
): Promise<IBrowserVoterKey | undefined> => {
    const key = await keys.get(electionId)?.catch(() => undefined)
    return key?.publicKey === voterSigningPk ? key : undefined
}

/** Whether this page holds the election's key with that public key. */
export const holdsBrowserVoterKey = async (
    electionId: string,
    voterSigningPk: string
): Promise<boolean> => (await heldKey(electionId, voterSigningPk)) !== undefined

const sign = async (key: IBrowserVoterKey, bytes: string): Promise<string> =>
    toBase64(await crypto.subtle.sign(SIGNATURE_ALGORITHM, key.privateKey, fromBase64(bytes)))

const requireKey = async (electionId: string, voterSigningPk: string) => {
    const key = await heldKey(electionId, voterSigningPk)
    if (!key) {
        throw new Error("This page no longer holds the key that signed the ballot")
    }
    return key
}

/**
 * Signs base64 bytes with the election's key, which must have that public
 * key. Returns the base64 of the signature's r and s.
 */
export const signWithBrowserVoterKey = async (
    electionId: string,
    voterSigningPk: string,
    bytes: string
): Promise<string> => sign(await requireKey(electionId, voterSigningPk), bytes)

/** Signs the cast of a Ballot ID once, and gives that signature again after. */
export const signCastWithBrowserVoterKey = async (
    electionId: string,
    voterSigningPk: string,
    ballotId: string,
    bytes: string
): Promise<string> => {
    const key = await requireKey(electionId, voterSigningPk)
    const signed = key.castSignatures.get(ballotId)
    if (signed) return signed
    const signature = await sign(key, bytes)
    key.castSignatures.set(ballotId, signature)
    return signature
}

export const forgetBrowserVoterKey = (electionId: string): void => {
    keys.delete(electionId)
}
