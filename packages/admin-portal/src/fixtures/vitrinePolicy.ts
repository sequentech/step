// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// Vitrine objects for the Transparency tab's tests: keys from fixed seeds, the
// draft trust policy Harvest makes for an event, the policy the Electoral
// Board seals and signs from it, and what the sidecar reports about the
// event's logs. Policies are encoded with @vitrine/verify's own formatters,
// so the tab checks real ones.

import {ml_dsa44} from "@noble/post-quantum/ml-dsa.js"
import {bytes, encoding, hashes, notes} from "@vitrine/verify/pure"

const EVENTS_TAG = "vitrine/election/events/v1"
/** The meaning hash of `vitrine/election/ballots/v3` (Vitrine format v2). */
const MEANING_HASH = "sha256:b2862934e825cae982318f043a689df43f08dcc2327764fc1850e38d8b4d7d02"
/** The ballots log's VRF key (the Tracking ID v3 vectors' key): policy/v2
 * requires a `vrf` line for a ballots/v3 log. */
const VRF_PUBLIC_KEY_B64 = "jgNsBbt3DgevK1fEpllYQwAnk5CUszJXQgjEMHUKVglVTkrbaD93FYHaFSBOC5Zt"
const EVENTS_MEANING_HASH =
    "sha256:a76f20437d3846a9cb930a379fe545c218e9e80f35c186fff6dd79e870b5ba51"

export const EVENT_ID = "0b6c4f53-8c0b-4cbb-9b7a-6c8a3a5c2f10"
export const OTHER_EVENT_ID = "7e0c1d2b-3a4f-4b5c-8d6e-9f0a1b2c3d4e"
export const ELECTION_IDS = [
    "4f1d2e3c-5b6a-4789-8a9b-0c1d2e3f4a5b",
    "9a8b7c6d-5e4f-4a3b-9c2d-1e0f9a8b7c6d",
]
export const LOG_URLS = {
    ballots: "https://logs.acme.example/e/ballots/",
    events: "https://logs.acme.example/e/events/",
}
const MIRROR_URL = "https://mirror.example/ballots/"
export const HUB_EXPLORERS = {h1: "https://explorer1.example/", h2: "https://explorer2.example/"}
export const NOW = 1_800_000_000

interface ITestKey {
    name: string
    vkey: string
    keyId: number
    sign(message: Uint8Array): Uint8Array
}

/** An ML-DSA-44 key from a fixed seed: a note key (type T) by default, or a
 * 0x06 cosigner key. Signatures are deterministic. */
const testKey = (name: string, seed: number, type: number = notes.SIG_MLDSA44_NOTE): ITestKey => {
    const {publicKey, secretKey} = ml_dsa44.keygen(new Uint8Array(32).fill(seed))
    const context =
        type === notes.SIG_MLDSA44_NOTE ? bytes.utf8(notes.NOTE_CONTEXT) : new Uint8Array(0)
    return {
        name,
        vkey: notes.formatVkey(name, type, publicKey),
        keyId: notes.keyId(name, type, publicKey),
        sign: (message) => ml_dsa44.sign(message, secretKey, {context, extraEntropy: false}),
    }
}

const COSIG = notes.SIG_MLDSA44_COSIG

const PRIVATE_PSEUDO = encoding.hexEncode(
    hashes.sha256("vitrine/origin/v1", "logs.acme.example/e/ballots", new Uint8Array(32).fill(0x5a))
)

const KEYS = {
    board: testKey("board.acme.example", 1),
    ballots: testKey("logs.acme.example/e/ballots", 3, COSIG),
    events: testKey("logs.acme.example/e/events", 4, COSIG),
    witnesses: [
        testKey("witness-1.example", 5, COSIG),
        testKey("witness-2.example", 6, COSIG),
        testKey("witness-3.example", 7, COSIG),
    ],
    blinded: testKey(PRIVATE_PSEUDO, 17),
    blindedEvents: testKey(
        encoding.hexEncode(
            hashes.sha256(
                "vitrine/origin/v1",
                "logs.acme.example/e/events",
                new Uint8Array(32).fill(0x5a)
            )
        ),
        18
    ),
    monitor: testKey("monitor.example", 8),
    monitor2: testKey("monitor2.example", 12),
    hub1: testKey("hub1.example", 13, COSIG),
    hub2: testKey("hub2.example", 14, COSIG),
    hub3: testKey("hub3.example", 19, COSIG),
    hubWitness1: testKey("hub-witness1.example", 15, COSIG),
    hubWitness2: testKey("hub-witness2.example", 16, COSIG),
    hubWitness3: testKey("hub-witness3.example", 20, COSIG),
    auditor: testKey("auditor.example", 9),
}

export type TVisibility = "public" | "private"

export interface IPolicyOptions {
    visibility?: TVisibility
    /** The event its `ballots` log names. */
    eventId?: string
    /** The policy's `name`. */
    name?: string
    /** Adds the bootstrap hub h3, in which the app hubs anchor. */
    bootstrap?: boolean
    /** Gives hubs h1 and h2 a `hub-explorer` site. */
    hubExplorers?: boolean
    /** Adds a `platform` line naming that party. */
    platform?: string
    /** Adds the recommended `anchor-hubs 2 1` rule. */
    anchorHubs?: boolean
}

/** The policy's lines without the seal: the draft the Board seals. */
const policyLines = (o: IPolicyOptions): string[] => {
    const isPrivate = o.visibility === "private"
    return [
        "vitrine/policy/v2",
        `name ${o.name ?? "acme-2026"}`,
        `visibility ${o.visibility ?? "public"}`,
        ...(isPrivate ? [`policy-salt ${"5a".repeat(32)}`] : []),
        "operator sequent",
        ...(o.platform ? [`platform ${o.platform}`] : []),
        `authority board ${KEYS.board.vkey}`,
        "sign 1 board",
        ...(isPrivate ? [`auditor auditors ${KEYS.auditor.vkey}`] : []),
        "mmd 60",
        "required on",
        `log ballots ${KEYS.ballots.vkey} ${LOG_URLS.ballots}`,
        `vrf ballots bls12-381 ${VRF_PUBLIC_KEY_B64}`,
        `mirror ballots ${MIRROR_URL}`,
        `mirror-party ballots ${MIRROR_URL} mirror-co`,
        `profile ballots vitrine/election/ballots/v3 ${MEANING_HASH}`,
        ...(isPrivate ? [`blinded ballots ${PRIVATE_PSEUDO} ${KEYS.blinded.vkey}`] : []),
        ...(isPrivate ? [`opens ${NOW - 3600}`, `closes ${NOW + 3600}`] : []),
        `param ballots event-id ${o.eventId ?? EVENT_ID}`,
        `param ballots election-ids ${ELECTION_IDS.join(" ")}`,
        `log events ${KEYS.events.vkey} ${LOG_URLS.events}`,
        `profile events ${EVENTS_TAG} ${EVENTS_MEANING_HASH}`,
        ...(isPrivate
            ? [`blinded events ${KEYS.blindedEvents.vkey.split("+")[0]} ${KEYS.blindedEvents.vkey}`]
            : []),
        ...KEYS.witnesses.map((w, i) => `witness w${i + 1} ${w.vkey}`),
        "witness-party w2 observers",
        "group witnesses 2 w1 w2 w3",
        "quorum witnesses",
        `monitor observers ${KEYS.monitor.vkey} https://monitor.example/`,
        `hub h1 ${KEYS.hub1.vkey} https://hub1.example/`,
        "hub-operator h1 hubco1",
        `hub-witness h1 w ${KEYS.hubWitness1.vkey}`,
        "hub-witness-party h1 w hub-witness-party1",
        "hub-quorum h1 w",
        ...(o.hubExplorers ? [`hub-explorer h1 ${HUB_EXPLORERS.h1}`] : []),
        `hub h2 ${KEYS.hub2.vkey} https://hub2.example/`,
        "hub-operator h2 hubco2",
        `hub-witness h2 w ${KEYS.hubWitness2.vkey}`,
        "hub-witness-party h2 w hub-witness-party2",
        "hub-quorum h2 w",
        ...(o.hubExplorers ? [`hub-explorer h2 ${HUB_EXPLORERS.h2}`] : []),
        ...(o.bootstrap
            ? [
                  `hub h3 ${KEYS.hub3.vkey} https://hub3.example/`,
                  "hub-operator h3 hubco3",
                  `hub-witness h3 w ${KEYS.hubWitness3.vkey}`,
                  "hub-witness-party h3 w hub-witness-party3",
                  "hub-quorum h3 w",
                  "bootstrap h3",
              ]
            : []),
        `monitor observers2 ${KEYS.monitor2.vkey} https://monitor2.example/`,
        "monitor-party observers monitorco1",
        "monitor-party observers2 monitorco2",
        "monitor-quorum 2",
        ...(o.anchorHubs ? ["anchor-hubs 2 1"] : []),
    ]
}

/** The draft Harvest makes: the policy lines without the seal, unsigned. */
export const draftPolicyText = (o: IPolicyOptions = {}): string => `${policyLines(o).join("\n")}\n`

/** The policy sealed from that draft, without the Board's signature. */
export const sealedPolicyBody = (o: IPolicyOptions = {}): string => {
    const lines = policyLines(o)
    const seal = encoding.b64encode(hashes.sha256(`seal ${lines.join(" ")}`).slice(0, 16))
    return `${[...lines, `seal board ${seal}`].join("\n")}\n`
}

/** The sealed policy, signed by the Board, as it uploads it. */
export const policyText = (o: IPolicyOptions = {}): string => {
    const body = sealedPolicyBody(o)
    return notes.formatNote(body, [
        {name: KEYS.board.name, keyId: KEYS.board.keyId, sig: KEYS.board.sign(bytes.utf8(body))},
    ])
}

/** A signed policy's ID as the sidecar reports it: the hex of SHA-256 of its
 * text. */
export const policyHexOf = (note: string): string =>
    encoding.hexEncode(hashes.sha256(notes.parseNote(note).textBytes))

/** The sidecar's `GET /admin/logs` entries for the event's two logs. */
export const sidecarLogs = (policyHex: string): unknown[] => [
    {
        name: `${EVENT_ID}-ballots`,
        origin: KEYS.ballots.name,
        visibility: "public",
        frozen: false,
        size: 12,
        policy: policyHex,
        alert: null,
        queue: {rows: 2, oldest_seconds: 4.5},
    },
    {
        name: `${EVENT_ID}-events`,
        origin: KEYS.events.name,
        visibility: "public",
        frozen: false,
        size: 3,
        policy: policyHex,
        alert: "witness-quorum-late",
        queue: {rows: 0},
    },
]

/** The sidecar's `GET <log>/status` of each log, by the event's name for it. */
export const sidecarStatus = (policyHex: string): Record<string, unknown> => ({
    ballots: {
        name: `${EVENT_ID}-ballots`,
        origin: KEYS.ballots.name,
        visibility: "public",
        size: 12,
        checkpoint: {size: 10, time: NOW - 30},
        policy: policyHex,
        frozen: false,
        witnesses: [
            {name: "w1", current: true, size: 10, cosigned_age_seconds: 30.2, alert: false},
            {
                name: "w2",
                current: false,
                size: 7,
                cosigned_age_seconds: 4000,
                last_error: "connection refused",
                alert: true,
            },
            {name: "w3", current: false},
        ],
        hubs: {
            h1: {origin: "hub1.example", size: 8, entry_index: 41, hub_size: 50, time: NOW - 90},
            h2: {origin: "hub2.example", size: null, entry_index: null, hub_size: null, time: null},
        },
    },
    events: {
        name: `${EVENT_ID}-events`,
        origin: KEYS.events.name,
        visibility: "public",
        size: 3,
        checkpoint: null,
        policy: policyHex,
        frozen: false,
        witnesses: [],
        hubs: {},
    },
})
