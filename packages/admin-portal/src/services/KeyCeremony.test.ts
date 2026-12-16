// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {ETrusteeKeysCustody} from "@/types/ceremonies"
import {
    canTrusteeReconfirmCustody,
    IExecutionStatus,
    IKeysCeremonyExecutionStatus as EStatus,
    IKeysCeremonyTrusteeStatus as TStatus,
    isTrusteeKeysSealed,
} from "./KeyCeremony"

describe("canTrusteeReconfirmCustody", () => {
    it.each([EStatus.IN_PROGRESS, EStatus.SUCCESS])(
        "allows a trustee with checked keys during %s",
        (executionStatus) => {
            expect(
                canTrusteeReconfirmCustody({
                    executionStatus,
                    trusteeStatus: TStatus.CUSTODY_CONFIRMED,
                    isAutomaticCeremony: false,
                })
            ).toBe(true)
        }
    )

    it.each([EStatus.USER_CONFIGURATION, EStatus.STARTED, EStatus.CANCELLED, EStatus.FAILED])(
        "rejects execution status %s",
        (executionStatus) => {
            expect(
                canTrusteeReconfirmCustody({
                    executionStatus,
                    trusteeStatus: TStatus.CUSTODY_CONFIRMED,
                    isAutomaticCeremony: false,
                })
            ).toBe(false)
        }
    )

    it.each([
        undefined,
        TStatus.WAITING,
        TStatus.SHARES_POSTED,
        TStatus.HALTED,
        TStatus.KEY_GENERATED,
        TStatus.CUSTODY_REQUEST_RETRIEVED,
    ])("rejects trustee status %s", (trusteeStatus) => {
        expect(
            canTrusteeReconfirmCustody({
                executionStatus: EStatus.IN_PROGRESS,
                trusteeStatus,
                isAutomaticCeremony: false,
            })
        ).toBe(false)
    })

    it("rejects automatic ceremonies", () => {
        expect(
            canTrusteeReconfirmCustody({
                executionStatus: EStatus.SUCCESS,
                trusteeStatus: TStatus.CUSTODY_CONFIRMED,
                isAutomaticCeremony: true,
            })
        ).toBe(false)
    })
})

describe("isTrusteeKeysSealed", () => {
    const status: IExecutionStatus = {
        logs: [],
        trustees: [
            {
                name: "trustee1",
                status: TStatus.KEY_GENERATED,
                keys_custody: ETrusteeKeysCustody.HSM_SEALED,
            },
            {
                name: "trustee2",
                status: TStatus.KEY_GENERATED,
                keys_custody: ETrusteeKeysCustody.SELF_HELD,
            },
            {name: "trustee3", status: TStatus.KEY_GENERATED},
        ],
    }

    it("finds the trustee whose keys the HSM seals", () => {
        expect(isTrusteeKeysSealed(status, "trustee1")).toBe(true)
    })

    it.each([
        ["keeps its own keys", "trustee2"],
        ["comes from a ceremony stored before keys could be sealed", "trustee3"],
        ["is not in the ceremony", "trustee4"],
    ])("treats a trustee that %s as self-held", (_, trustee) => {
        expect(isTrusteeKeysSealed(status, trustee)).toBe(false)
    })

    it("needs a trustee and a ceremony status", () => {
        expect(isTrusteeKeysSealed(status, undefined)).toBe(false)
        expect(isTrusteeKeysSealed(status, "")).toBe(false)
        expect(isTrusteeKeysSealed(null, "trustee1")).toBe(false)
        expect(isTrusteeKeysSealed({logs: []} as unknown as IExecutionStatus, "trustee1")).toBe(
            false
        )
    })
})
