// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

// Where the face and the document go in the photo holding the ID: an oval for
// the face and, next to it, the outline of the document, in millimetres of a
// real face and document. A document held next to a face that fills the oval
// then fills its own outline.

export enum DocumentShape {
    // The photo page of an open passport (ICAO 9303 TD3).
    PassportPage = "passportPage",
    // A card the size of a bank card (ID-1).
    Card = "card",
}

// The document types that are cards. The others are booklets, like the
// passport that the OCR service reads by default.
const CARDS = new Set(["driversLicense", "philSysID", "iBP"])

export function documentShape(documentType: string | undefined): DocumentShape {
    return documentType !== undefined && CARDS.has(documentType)
        ? DocumentShape.Card
        : DocumentShape.PassportPage
}

type Box = {x: number; y: number; width: number; height: number}
type Line = {x1: number; x2: number; y: number}

type DocumentOutline = {
    width: number
    height: number
    radius: number
    // The holder's photo, and lines for the text: from the document's corner.
    photo: Box
    lines: Line[]
}

const DOCUMENTS: Record<DocumentShape, DocumentOutline> = {
    // The photo on the left, the holder's details to its right, and the two
    // lines of the machine-readable zone at the bottom.
    [DocumentShape.PassportPage]: {
        width: 125,
        height: 88,
        radius: 4,
        photo: {x: 6, y: 14, width: 32, height: 42},
        lines: [
            {x1: 46, x2: 110, y: 22},
            {x1: 46, x2: 98, y: 32},
            {x1: 46, x2: 104, y: 42},
            {x1: 6, x2: 119, y: 70},
            {x1: 6, x2: 119, y: 79},
        ],
    },
    [DocumentShape.Card]: {
        width: 85.6,
        height: 53.98,
        radius: 3.18,
        photo: {x: 5, y: 11, width: 22, height: 28},
        lines: [
            {x1: 32, x2: 79, y: 17},
            {x1: 32, x2: 70, y: 25},
            {x1: 32, x2: 75, y: 33},
        ],
    },
}

// A face from ear to ear and from the top of the forehead to the chin.
const FACE_WIDTH = 150
const FACE_HEIGHT = 200
// Between the face and the document.
const GAP = 25
// How far below the middle of the face the middle of the document is held.
const DOCUMENT_DROP = 20

export type HoldingGuideLayout = {
    width: number
    height: number
    face: {cx: number; cy: number; rx: number; ry: number}
    document: Box & {radius: number}
    photo: Box
    lines: Line[]
}

/** The outlines for a document, side by side with the face. */
export function holdingGuide(shape: DocumentShape): HoldingGuideLayout {
    const outline = DOCUMENTS[shape]
    const x = FACE_WIDTH + GAP
    const y = FACE_HEIGHT / 2 + DOCUMENT_DROP - outline.height / 2
    return {
        width: x + outline.width,
        height: FACE_HEIGHT,
        face: {cx: FACE_WIDTH / 2, cy: FACE_HEIGHT / 2, rx: FACE_WIDTH / 2, ry: FACE_HEIGHT / 2},
        document: {x, y, width: outline.width, height: outline.height, radius: outline.radius},
        photo: {...outline.photo, x: x + outline.photo.x, y: y + outline.photo.y},
        lines: outline.lines.map((line) => ({
            x1: x + line.x1,
            x2: x + line.x2,
            y: y + line.y,
        })),
    }
}
