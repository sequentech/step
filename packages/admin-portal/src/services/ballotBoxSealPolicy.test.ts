// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {effectiveSealRecordPolicy, isSealAtClose} from "./ballotBoxSealPolicy"

it("is false only for an event set not to seal", () => {
    expect(isSealAtClose({ballot_box_seal_policy: "do-not-seal"})).toBe(false)
    expect(isSealAtClose(JSON.stringify({ballot_box_seal_policy: "do-not-seal"}))).toBe(false)
    expect(isSealAtClose({ballot_box_seal_policy: "seal-at-close"})).toBe(true)
    expect(isSealAtClose(JSON.stringify({ballot_box_seal_policy: "seal-at-close"}))).toBe(true)
    expect(isSealAtClose({ballot_box_seal_policy: null})).toBe(true)
    expect(isSealAtClose({ballot_box_seal_policy: "other"})).toBe(true)
    expect(isSealAtClose({})).toBe(true)
    expect(isSealAtClose(null)).toBe(true)
    expect(isSealAtClose(undefined)).toBe(true)
    expect(isSealAtClose("not json")).toBe(true)
})

it("reads the seal record policy as public only when set to public", () => {
    expect(effectiveSealRecordPolicy({ballot_box_seal_record_policy: "public"})).toBe("public")
    expect(effectiveSealRecordPolicy({ballot_box_seal_record_policy: "restricted"})).toBe(
        "restricted"
    )
    expect(effectiveSealRecordPolicy({ballot_box_seal_record_policy: null})).toBe("restricted")
    expect(effectiveSealRecordPolicy({ballot_box_seal_record_policy: "other"})).toBe("restricted")
    expect(effectiveSealRecordPolicy({})).toBe("restricted")
    expect(effectiveSealRecordPolicy(undefined)).toBe("restricted")
})
