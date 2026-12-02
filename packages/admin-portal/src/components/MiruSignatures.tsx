// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React, {useMemo} from "react"
import {useTranslation} from "react-i18next"
import HourglassEmptyIcon from "@mui/icons-material/HourglassEmpty"
import Table from "@mui/material/Table"
import TableBody from "@mui/material/TableBody"
import TableCell from "@mui/material/TableCell"
import TableContainer from "@mui/material/TableContainer"
import TableHead from "@mui/material/TableHead"
import TableRow from "@mui/material/TableRow"
import Paper from "@mui/material/Paper"
import {WizardStyles} from "@/components/styles/WizardStyles"
import {IMiruSignature} from "@/types/miru"

const AREA_SBEI_ANNOTATION = "miru:area-trustee-users"

/** An area, as the live record or the tally's snapshot of it holds it. */
interface IAreaWithAnnotations {
    id?: string | null
    annotations?: unknown
}

/** Decodes a value that may be stored as a JSON string; undefined when it cannot. */
const decoded = (value: unknown): unknown => {
    if (typeof value !== "string") {
        return value
    }
    try {
        return JSON.parse(value)
    } catch {
        return undefined
    }
}

/**
 * The SBEI members (Miru ids) an area lists, whether its annotations or the roster
 * itself are stored as JSON strings (the tally snapshot serializes both). Null when
 * the area has no readable roster; blank, non-text and repeated members are dropped.
 */
export function areaSbeiRoster(area: IAreaWithAnnotations | null | undefined): string[] | null {
    const annotations = decoded(area?.annotations)
    if (!annotations || typeof annotations !== "object" || Array.isArray(annotations)) {
        return null
    }
    const roster = decoded((annotations as Record<string, unknown>)[AREA_SBEI_ANNOTATION])
    if (!Array.isArray(roster)) {
        return null
    }
    const members = roster.filter(
        (member): member is string => typeof member === "string" && member.trim() !== ""
    )
    return Array.from(new Set(members))
}

/**
 * The SBEI roster of the selected package's area. The live area is authoritative
 * once it is the selected one (a previous package's area, still loaded after
 * navigating, is not); only while it is not at hand does the tally's snapshot of
 * the same area stand in for it.
 */
export function resolveAreaSbeiRoster(
    selectedAreaId: string | null | undefined,
    liveArea: IAreaWithAnnotations | null | undefined,
    snapshotArea: IAreaWithAnnotations | null | undefined
): string[] | null {
    if (!selectedAreaId) {
        return null
    }
    if (liveArea?.id === selectedAreaId) {
        return areaSbeiRoster(liveArea)
    }
    if (snapshotArea?.id === selectedAreaId) {
        return areaSbeiRoster(snapshotArea)
    }
    return null
}

/** Whether `sbeiMiruId` signed: an entry of theirs with both a signature and a public key. */
export function hasSbeiSigned(
    signatures: ReadonlyArray<IMiruSignature> | null | undefined,
    sbeiMiruId: string
): boolean {
    return (signatures ?? []).some(
        (signature) =>
            !!signature &&
            signature.sbei_miru_id === sbeiMiruId &&
            !!signature.signature &&
            !!signature.pub_key
    )
}

interface MiruSignaturesProps {
    /** The area's SBEI roster; when left out, it is read from `area`. */
    roster?: string[] | null
    area?: IAreaWithAnnotations | null
    /** The latest package document's signatures. */
    signatures: IMiruSignature[]
}

export const MiruSignatures: React.FC<MiruSignaturesProps> = (props) => {
    const {signatures, area, roster} = props
    const {t} = useTranslation()

    const areaTrustees = useMemo(
        (): Array<string> => (roster !== undefined ? roster : areaSbeiRoster(area)) ?? [],
        [roster, area]
    )

    const hasSigned = (trusteeName: string) => hasSbeiSigned(signatures, trusteeName)

    return (
        <>
            <TableContainer sx={{marginTop: 3}} component={Paper}>
                <Table aria-label="simple table">
                    <TableHead>
                        <TableRow>
                            <TableCell sx={{width: "25%"}}>
                                {t("tally.transmissionPackage.signatures.table.trusteeName")}
                            </TableCell>
                            <TableCell align="center">
                                {t("tally.transmissionPackage.signatures.table.signed")}
                            </TableCell>
                        </TableRow>
                    </TableHead>
                    <TableBody>
                        {areaTrustees.map((trustee) => {
                            return (
                                <TableRow
                                    key={trustee}
                                    sx={{
                                        "&:last-child td, &:last-child th": {border: 0},
                                    }}
                                >
                                    <TableCell sx={{width: "25%"}} component="th" scope="row">
                                        {trustee}
                                    </TableCell>
                                    <TableCell align="center">
                                        {hasSigned(trustee) ? (
                                            <WizardStyles.DoneIcon />
                                        ) : (
                                            <HourglassEmptyIcon />
                                        )}
                                    </TableCell>
                                </TableRow>
                            )
                        })}
                    </TableBody>
                </Table>
            </TableContainer>
        </>
    )
}
