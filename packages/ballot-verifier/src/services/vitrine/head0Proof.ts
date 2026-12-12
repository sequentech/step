// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// head0, the checkpoint a Tracking ID v3 was made against (ballots/v3),
// must be one the log extends: its size and root sit in the `received`
// entry, and a consistency proof from them to the checkpoint that proves the
// entry shows that the log's tree at head0 is a prefix of the proven one. A
// head0 the log never had can't pass. The SDK's provePinnedHeadExtends does the
// proof; this finds the proven checkpoint in the receipt chain.

import {logUrls} from "./check"
import {FetchLike, sdkFetch} from "./http"
import type {IPolicyView} from "./policies"
import type {IVitrineSdk} from "./sdk"

/** A checkpoint's parsed text, as the SDK reads it. */
export type TCheckpoint = ReturnType<IVitrineSdk["pure"]["checkpoints"]["parseCheckpointText"]>

export interface ITreeHead {
    size: bigint
    root: Uint8Array
}

export enum EHead0Proof {
    /** The proven checkpoint extends head0. */
    EXTENDS = "extends",
    /** It doesn't: head0 is not a checkpoint of this log. */
    FAILED = "failed",
    /** Nothing was proven either way: the log didn't answer. */
    UNAVAILABLE = "unavailable",
}

/** The checkpoint that proves the chain's entry: the record's, else the one
 * issued. Undefined when the chain has neither. */
export const provenCheckpoint = (sdk: IVitrineSdk, chain: string): TCheckpoint | undefined => {
    try {
        const parsed = sdk.pure.parseChain(chain)
        const block = parsed.record ?? parsed.issued
        if (!block) return undefined
        const proof = sdk.pure.proofs.parseTlogProof(block)
        const note = sdk.pure.notes.parseNote(proof.checkpoint)
        return sdk.pure.checkpoints.parseCheckpointText(note.text)
    } catch {
        return undefined
    }
}

/** Whether the proven checkpoint extends head0, by a consistency proof the
 * policy's ballots log serves, asked of the log alone. */
export const provePinnedHeadExtends = async (
    sdk: IVitrineSdk,
    view: IPolicyView,
    head0: ITreeHead,
    proven: TCheckpoint,
    opts: {fetch?: FetchLike; signal?: AbortSignal} = {}
): Promise<EHead0Proof> => {
    // A head0 past the proven checkpoint can't be one the entry was made
    // after; the SDK calls it unproven, here it fails.
    if (head0.size > proven.size) return EHead0Proof.FAILED
    const answer = await sdk.verify.provePinnedHeadExtends({
        policy: view.policy,
        head: head0,
        checkpoint: proven,
        fetch: sdkFetch(opts.fetch, logUrls(view)),
        ...(opts.signal ? {signal: opts.signal} : {}),
    })
    if (answer === "ok") return EHead0Proof.EXTENDS
    return answer === "split" ? EHead0Proof.FAILED : EHead0Proof.UNAVAILABLE
}
