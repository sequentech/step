// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {
    createHash,
    createPublicKey,
    generateKeyPairSync,
    sign,
    verify,
    type KeyObject,
} from "node:crypto"
import {IDS, type Portal} from "./fixtures"

const CREDENTIAL_DOMAIN = "sequent-voter-credential-v1"
const SUBJECT_DOMAIN = "sequent-voter-subject-v1"
const LIFETIME_SECONDS = 1800
// A P-256 SubjectPublicKeyInfo's DER before the uncompressed point.
const P256_SPKI_PREFIX = Buffer.from("3059301306072a8648ce3d020106082a8648ce3d030107034200", "hex")

export interface VoterCredential {
    statement: {
        tenant_id: string
        election_event_id: string
        voter_subject: string
        voter_signing_pk: string
        issued_at: number
        expires_at: number
        issuer_key_id: string
        issuer_key_version: number
    }
    signature: string
}

const sha256 = (bytes: Buffer) => createHash("sha256").update(bytes).digest()

const lengthPrefixed = (fields: Buffer[]) =>
    Buffer.concat(
        fields.flatMap((field) => {
            const length = Buffer.alloc(8)
            length.writeBigUInt64LE(BigInt(field.length))
            return [length, field]
        })
    )

const integer = (bytes: number, value: number) => {
    const buffer = Buffer.alloc(bytes)
    if (bytes === 8) buffer.writeBigInt64LE(BigInt(value))
    else buffer.writeUInt32LE(value)
    return buffer
}

export const voterSubject = (tenantId: string, electionEventId: string, ballotIdentity: string) =>
    sha256(
        lengthPrefixed(
            [SUBJECT_DOMAIN, tenantId, electionEventId, ballotIdentity].map((text) =>
                Buffer.from(text)
            )
        )
    ).toString("hex")

const signingMessage = ({statement}: Pick<VoterCredential, "statement">) =>
    Buffer.concat([
        Buffer.from(CREDENTIAL_DOMAIN),
        Buffer.from([0]),
        sha256(
            lengthPrefixed([
                Buffer.from(CREDENTIAL_DOMAIN),
                Buffer.from(statement.tenant_id),
                Buffer.from(statement.election_event_id),
                Buffer.from(statement.voter_subject),
                Buffer.concat([
                    P256_SPKI_PREFIX,
                    Buffer.from(statement.voter_signing_pk, "base64"),
                ]),
                integer(8, statement.issued_at),
                integer(8, statement.expires_at),
                Buffer.from(statement.issuer_key_id),
                integer(4, statement.issuer_key_version),
            ])
        ),
    ])

const borshString = (text: string) => {
    const bytes = Buffer.from(text)
    return Buffer.concat([integer(4, bytes.length), bytes])
}

export interface CastContent {
    version: number
    issue_date: string
    contests: string[]
    config: string
    ballot_style_hash: string
}

/**
 * What the voter's key signs for a single-contest ballot, from the content
 * cast: the Ballot ID, the election and the Borsh record of the ballot, each
 * preceded by its length as an 8-byte little-endian integer.
 */
export const ballotSigningBytes = (ballotId: string, electionId: string, content: CastContent) =>
    lengthPrefixed([
        Buffer.from(ballotId),
        Buffer.from(electionId),
        Buffer.concat([
            integer(4, content.version),
            borshString(content.issue_date),
            integer(4, content.contests.length),
            ...content.contests.map(borshString),
            borshString(content.config),
            borshString(content.ballot_style_hash),
        ]),
    ])

/** Checks an ECDSA P-256 signature, in base64 as ballots carry it. */
export const verifiesVoterSignature = (
    voterSigningPk: string,
    signature: string,
    message: Buffer
) =>
    verify(
        "sha256",
        message,
        {
            key: createPublicKey({
                key: Buffer.concat([P256_SPKI_PREFIX, Buffer.from(voterSigningPk, "base64")]),
                format: "der",
                type: "spki",
            }),
            dsaEncoding: "ieee-p1363",
        },
        Buffer.from(signature, "base64")
    )

const rawPublicKey = (key: KeyObject) =>
    key.export({format: "der", type: "spki"}).subarray(-32).toString("base64")

/**
 * Turns the voter credential policy on in the portal's election event, as the
 * Election Architect does, with an Ed25519 key of the test in place of the
 * HSM's: every ballot style publishes its public key, and the credential
 * mutation answers with credentials it signs. `hold` keeps each answer back
 * until it resolves. With `published: "another key"`, the ballot styles
 * publish a key that signs nothing.
 */
export function withVoterCredentials(
    portal: Portal,
    {
        hold,
        published = "the signing key",
    }: {hold?: Promise<void>; published?: "the signing key" | "another key"} = {}
) {
    const {publicKey, privateKey} = generateKeyPairSync("ed25519")
    const issuer = {
        key_id: "voter-credential/issuer",
        key_version: 1,
        public_key: rawPublicKey(
            published === "another key" ? generateKeyPairSync("ed25519").publicKey : publicKey
        ),
    }
    const issued: VoterCredential[] = []
    Object.assign(portal.data.event.presentation, {voter_signing_policy: "with-credential"})
    Object.assign(portal.data.ballot, {voter_credential_issuer: issuer})
    portal.data.style.ballot_eml = JSON.stringify(portal.data.ballot)
    portal.publish()
    portal.graphql.on("IssueVoterCredential", async ({variables, headers}) => {
        const bearer = headers.authorization?.replace(/^Bearer /, "")
        if (!bearer || !portal.oidc.verifyAccessToken(bearer))
            portal.violations.add("IssueVoterCredential without an issued bearer token")
        if (variables.electionId !== IDS.election)
            portal.violations.add("IssueVoterCredential for another election")
        await hold
        const issuedAt = Math.floor(portal.now / 1000)
        const statement = {
            tenant_id: IDS.tenant,
            election_event_id: IDS.event,
            voter_subject: voterSubject(IDS.tenant, IDS.event, IDS.voter),
            voter_signing_pk: String(variables.voterSigningPk),
            issued_at: issuedAt,
            expires_at: issuedAt + LIFETIME_SECONDS,
            issuer_key_id: issuer.key_id,
            issuer_key_version: issuer.key_version,
        }
        const credential = {
            statement,
            signature: sign(null, signingMessage({statement}), privateKey).toString("base64"),
        }
        issued.push(credential)
        return {data: {issue_voter_credential: {voter_credential: credential}}}
    })
    return {issuer, issued}
}
