// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// What the ballot tracker says of an audited ballot (v43): nothing it decodes.
// The secret that opens an audited ballot never leaves the voter's device, so
// the public record holds only the encrypted ballot, and the tracker points
// at the ballot verifier's scan route, where the voter's audit code opens it.

import {ERecordKind, TRecord} from "./ballotTracker"

export enum EAuditOutcome {
    /** Audited: it can only be opened on the voter's device, from its code. */
    ON_DEVICE = "on-device",
}

export type TAudit = {outcome: EAuditOutcome.ON_DEVICE}

/** The audit of a record that holds an audited ballot; none for any other. */
export const auditOf = (record: TRecord): TAudit | undefined =>
    record.kind === ERecordKind.AUDITED ? {outcome: EAuditOutcome.ON_DEVICE} : undefined
