// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {
    checkBallotInclusion,
    inclusionOf,
    normalizeBallotReference,
    normalizeFullBallotHash,
    normalizeShortBallotId,
    noInclusionEvidence,
    type InclusionLookup,
} from "./TallyBallotInclusion"

describe("normalizeShortBallotId", () => {
    it("reads a printed Ballot ID the way the ballot box reads one", () => {
        expect(normalizeShortBallotId("FTBE-MHRX")).toBe("FTBE-MHRX")
        expect(normalizeShortBallotId("ftbemhrx")).toBe("FTBE-MHRX")
        expect(normalizeShortBallotId(" ftbe - mhrx ")).toBe("FTBE-MHRX")
        // O reads as 0, I and L as 1.
        expect(normalizeShortBallotId("OILO-0110")).toBe("0110-0110")
    })

    it("refuses what is not eight characters of Crockford's base32", () => {
        expect(normalizeShortBallotId("")).toBeNull()
        expect(normalizeShortBallotId("FTBE-MHR")).toBeNull()
        expect(normalizeShortBallotId("FTBE-MHRXX")).toBeNull()
        // U is not in the alphabet.
        expect(normalizeShortBallotId("FTBE-MHRU")).toBeNull()
        expect(normalizeShortBallotId("FTBE_MHRX")).toBeNull()
    })

    it("does not take a long ballot hash, or a prefix of one, as a Ballot ID", () => {
        const hash = "a".repeat(64)
        expect(normalizeShortBallotId(hash)).toBeNull()
        expect(normalizeShortBallotId(hash.slice(0, 10))).toBeNull()
    })
})

describe("normalizeBallotReference", () => {
    it("reads a full ballot hash strictly, in lowercase", () => {
        const hash = "Ab".repeat(32)
        expect(normalizeFullBallotHash(` ${hash}\n`)).toBe("ab".repeat(32))
        expect(normalizeBallotReference(hash)).toBe("ab".repeat(32))
        for (const typed of [
            "ab".repeat(31),
            "ab".repeat(33),
            `${"ab".repeat(31)}zz`,
            `${"ab".repeat(16)} ${"a".repeat(31)}`,
            `0x${"ab".repeat(31)}`,
        ]) {
            expect(normalizeFullBallotHash(typed)).toBeNull()
        }
    })

    it("keeps the short Ballot ID a separate path", () => {
        expect(normalizeBallotReference("ftbe-mhrx")).toBe("FTBE-MHRX")
        // A hash prefix is neither a hash nor a Ballot ID.
        expect(normalizeBallotReference("abcd1234ef")).toBeNull()
    })
})

describe("inclusionOf", () => {
    it("takes only the status and a known reason from the platform's answer", () => {
        expect(inclusionOf({status: "included"})).toEqual({status: "included"})
        expect(inclusionOf({status: "absent"})).toEqual({status: "absent"})
        expect(inclusionOf({status: "unavailable", reason: "unresolved"})).toEqual({
            status: "unavailable",
            reason: "unresolved",
        })
    })

    it("keeps no ballot data the answer might carry", () => {
        const answer = {
            status: "included",
            voter_id: "synthetic-voter",
            ballot_hash: "b".repeat(64),
            choices: ["synthetic-choice"],
            contest_id: "synthetic-contest",
        }
        expect(inclusionOf(answer)).toEqual({status: "included"})
    })

    it("fails closed on anything it does not recognize", () => {
        for (const answer of [
            null,
            undefined,
            "included",
            {},
            {status: "INCLUDED"},
            {status: "maybe"},
            {status: true},
        ]) {
            expect(inclusionOf(answer)).toEqual({status: "unavailable", reason: "error"})
        }
        expect(inclusionOf({status: "unavailable", reason: "anything"})).toEqual({
            status: "unavailable",
            reason: "error",
        })
    })
})

describe("checkBallotInclusion", () => {
    const scope = {electionEventId: "event", tallySessionId: "session"}

    it("asks only for a well-formed Ballot ID, normalized", async () => {
        const lookup = jest.fn<ReturnType<InclusionLookup>, Parameters<InclusionLookup>>(
            async () => ({status: "absent"})
        )
        await expect(checkBallotInclusion(lookup, scope, "ftbemhrx")).resolves.toEqual({
            status: "absent",
        })
        expect(lookup).toHaveBeenCalledWith({...scope, ballotId: "FTBE-MHRX"})

        lookup.mockClear()
        await checkBallotInclusion(lookup, scope, ` ${"AB".repeat(32)} `)
        expect(lookup).toHaveBeenCalledWith({...scope, ballotId: "ab".repeat(32)})

        lookup.mockClear()
        await expect(checkBallotInclusion(lookup, scope, "not an id")).resolves.toEqual({
            status: "malformed",
        })
        expect(lookup).not.toHaveBeenCalled()
    })

    it("reports a lookup that fails as unavailable, never as included or absent", async () => {
        const lookup: InclusionLookup = async () => {
            throw new Error("network")
        }
        await expect(checkBallotInclusion(lookup, scope, "FTBE-MHRX")).resolves.toEqual({
            status: "unavailable",
            reason: "error",
        })
    })

    it("knows every reason the platform gives", () => {
        for (const reason of [
            "sealed",
            "partial",
            "not_cast",
            "not_electoral",
            "incomplete",
            "inconsistent",
            "no_evidence",
        ]) {
            expect(inclusionOf({status: "unavailable", reason})).toEqual({
                status: "unavailable",
                reason,
            })
        }
    })

    it("has a lookup that never affirms nor denies inclusion", async () => {
        await expect(checkBallotInclusion(noInclusionEvidence, scope, "FTBE-MHRX")).resolves.toEqual(
            {status: "unavailable", reason: "no_evidence"}
        )
    })
})
