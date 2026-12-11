// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// The v43 vectors (Tracking ID v3 and the audit QR code), from the Vitrine
// handoff's spike/vectors-v43.json and spike/vectors-qr.json.

import type {BallotTrackingV3, Policy} from "@vitrine/verify"
import {hexToBytes} from "../services/vitrine/auditQr"

export const V43 = {
    eventId: "6f1d2c3b-4a59-4e87-9d10-2b3c4d5e6f70",
    electionId: "0a1b2c3d-4e5f-4061-8273-8495a6b7c8d9",
    /** The ballot's hash (suite 1's digest). */
    ballotHash: "42e75541f9c3129cf4294bfa5c67dbad77d9d31176e532517f30523023c02e2f",
    voterKeyDerB64: "MCowBQYDK2VwAyEA6kpsY+KcUgq+9VB7Ey7F+ZVHdq6+vnuSQh7qaRRG0iw=",
    vrfPublicKeyHex:
        "8e036c05bb770e07af2b57c4a65958430027939094b332574208c430750a5609554e4adb683f771581da15204e0b966d",
    origin: "example.org/ballots",
    logTimeKeyHex: "fd1724385aa0c75b64fb78cd602fa1d991fdebf76b13c58ed702eac835e9f618",
    /** The log's own key (seed 0x0b * 32), which signs head0's body. */
    logKeyHex: "66be7e332c7a453332bd9d0a7f7db055f5c5ef1a06ada66d98b39fb6810c473a",
    headTime: 1793001700,
    headLogSigHex:
        "71004a90daac5d0b586f4689931bd68cf189968f4c5adb14dd93bc316678f74af4f660a60a9edd54067bfa13c8672e27139f96bd291121a0574e33a621879101",
    /** The ballots/v2 entries (13 fields) and their leaf hashes. */
    receivedAcceptedAt: 1793001705,
    castAcceptedAt: 1793001710,
    receivedEntryHex:
        "1b76697472696e652f656c656374696f6e2f62616c6c6f74732f763201d700002436663164326333622d346135392d346538372d396431302d32623363346435653666373000002430613162326333642d346535662d343036312d383237332d38343935613662376338643900000872656365697665640000206f25e9b07214c1eeb08f611bea1e8d83232657c09e871b54e4f33b12e1b47b92000008000000006adf08e90000080000000000000001000020f33d64c79be7dd93dcdb6bfeb294ad49ea2b7e49226549e109caa3022255ec2a00000800000000000004d200002095f23ff119d0dd0ad4f0201aa43cd2fe9de892e214e45f6ab2a4cd7f3655b3fd000008000000006adf08e40000401e41cba010d81d9b0b9134d778e6fdcc74256b42d9535f3988c87d80d42b37e03f261f613ebbbfce611628cc9fd6f1ba3d69ae0a669362ef470566196a6fc60d0000608ab0970270a6e6fd2cbe168ff9a534eb531ea081aadacb8174d53b9964429d95453d36b10998f7ceb417c9156bc81e071632261f5d2e3d6d5c475e623ff80db4e8722feb5e7bedf31744c080e0f3644132cb8bde0aeec0c6d6c97d233a59f94700004071004a90daac5d0b586f4689931bd68cf189968f4c5adb14dd93bc316678f74af4f660a60a9edd54067bfa13c8672e27139f96bd291121a0574e33a621879101",
    receivedLeafHex: "b5aa904f2adf0165dfed3ac373733b3c4d7ab3e813172cd04cab3093b0ae8a08",
    castEntryHex:
        "1b76697472696e652f656c656374696f6e2f62616c6c6f74732f7632009b00002436663164326333622d346135392d346538372d396431302d32623363346435653666373000002430613162326333642d346535662d343036312d383237332d383439356136623763386439000004636173740000206f25e9b07214c1eeb08f611bea1e8d83232657c09e871b54e4f33b12e1b47b92000008000000006adf08ee000000000000000000000000000000000000000000000000",
    castLeafHex: "eefb130c78ffc2c6fb62472b874dd7d21496ad59a8e75abcc31f8d6c7aff6466",
    headSize: BigInt(1234),
    headRootHex: "95f23ff119d0dd0ad4f0201aa43cd2fe9de892e214e45f6ab2a4cd7f3655b3fd",
    commitHex: "f33d64c79be7dd93dcdb6bfeb294ad49ea2b7e49226549e109caa3022255ec2a",
    proofHex:
        "8ab0970270a6e6fd2cbe168ff9a534eb531ea081aadacb8174d53b9964429d95453d36b10998f7ceb417c9156bc81e071632261f5d2e3d6d5c475e623ff80db4e8722feb5e7bedf31744c080e0f3644132cb8bde0aeec0c6d6c97d233a59f947",
    idHex: "6f25e9b07214c1eeb08f611bea1e8d83232657c09e871b54e4f33b12e1b47b92",
    trackingId: "DWJY-KC3J-2K0Y-XC4F-C4DY-M7MD-GCHJ-CNY0-KT3H-PN74-YCXH-5RDM-FE90",
    short8: "DWJY-KC3J",
} as const

/** The ballot box's answer for the vector ballot, with `head_log_sig`
 * (contract change of 2026-12-12 07:19). */
export const V43_ANSWER: BallotTrackingV3 & {head_log_sig: string} = {
    suite: 1,
    tracking_id: "DWJYKC3J2K0YXC4FC4DYM7MDGCHJCNY0KT3HPN74YCXH5RDMFE90",
    commit: "f33d64c79be7dd93dcdb6bfeb294ad49ea2b7e49226549e109caa3022255ec2a",
    head_size: "1234",
    head_root: "95f23ff119d0dd0ad4f0201aa43cd2fe9de892e214e45f6ab2a4cd7f3655b3fd",
    head_time: "1793001700",
    head_sig:
        "HkHLoBDYHZsLkTTXeOb9zHQla0LZU185iMh9gNQrN+A/Jh9hPru/zmEWKMyf1vG6PWmuCmaTYu9HBWYZam/GDQ==",
    vrf_proof:
        "8ab0970270a6e6fd2cbe168ff9a534eb531ea081aadacb8174d53b9964429d95453d36b10998f7ceb417c9156bc81e071632261f5d2e3d6d5c475e623ff80db4e8722feb5e7bedf31744c080e0f3644132cb8bde0aeec0c6d6c97d233a59f947",
    short_len: 8,
    head_log_sig:
        "cQBKkNqsXQtYb0aJkxvWjPGJlo9MWtsU3ZO8MWZ490r09mCmCp7dVAZ7+hPIZy4nE5+WvSkRIaBXTjOmIYeRAQ==",
}

/** What `verifyTrackingAnswer` reads of a policy: the ballots log's origin,
 * log-time key and VRF key. */
export const v43Policy = (withVrf = true): Policy =>
    ({
        id: `sha256:${"08f91679dbb2a83f986f5500149a388b167a45310cd1584458329e5cda36e80c"}`,
        logs: new Map([
            [
                "ballots",
                {
                    name: "ballots",
                    origin: V43.origin,
                    vkey: {name: V43.origin, key: hexToBytes(V43.logKeyHex)},
                    logTime: {name: V43.origin, key: hexToBytes(V43.logTimeKeyHex)},
                    ...(withVrf
                        ? {vrf: {scheme: "bls12-381", key: hexToBytes(V43.vrfPublicKeyHex)}}
                        : {}),
                    profiles: [],
                },
            ],
        ]),
        hubs: new Map(),
    }) as unknown as Policy

export const QR_VECTOR = {
    tenantId: "90505c8a-23a9-4cdf-a26b-4e19f6a097d5",
    seedHex: "12051bccf79222601e3c9a3998ab5339a4651237d66079461351a1c05310aeb5",
    policyHashHex: "08f91679dbb2a83f986f5500149a388b167a45310cd1584458329e5cda36e80c",
    payloadHex:
        "0190505c8a23a94cdfa26b4e19f6a097d56f1d2c3b4a594e879d102b3c4d5e6f700a1b2c3d4e5f406182738495a6b7c8d96f25e9b07214c1eeb08f611bea1e8d83232657c09e871b54e4f33b12e1b47b9212051bccf79222601e3c9a3998ab5339a4651237d66079461351a1c05310aeb508f91679dbb2a83f986f5500149a388b167a45310cd1584458329e5cda36e80c",
    fragment:
        "v1.AZBQXIojqUzfomtOGfagl9VvHSw7SllOh50QKzxNXm9wChssPU5fQGGCc4SVprfI2W8l6bByFMHusI9hG-oejYMjJlfAnocbVOTzOxLhtHuSEgUbzPeSImAePJo5mKtTOaRlEjfWYHlGE1GhwFMQrrUI-RZ527KoP5hvVQAUmjiLFnpFMQzRWERYMp5c2jboDA",
    url: "http://127.0.0.1:18856/audit#v1.AZBQXIojqUzfomtOGfagl9VvHSw7SllOh50QKzxNXm9wChssPU5fQGGCc4SVprfI2W8l6bByFMHusI9hG-oejYMjJlfAnocbVOTzOxLhtHuSEgUbzPeSImAePJo5mKtTOaRlEjfWYHlGE1GhwFMQrrUI-RZ527KoP5hvVQAUmjiLFnpFMQzRWERYMp5c2jboDA",
} as const
