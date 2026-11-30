// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {describe, expect, it} from "vitest"
import {DocumentShape, documentShape, holdingGuide} from "./guide"

describe("documentShape", () => {
    it("draws a card for the documents that are cards", () => {
        for (const type of ["driversLicense", "philSysID", "iBP"]) {
            expect(documentShape(type)).toBe(DocumentShape.Card)
        }
    })

    it("draws a passport's photo page for the booklets", () => {
        for (const type of ["philippinePassport", "seamanBook"]) {
            expect(documentShape(type)).toBe(DocumentShape.PassportPage)
        }
    })

    it("draws a passport's photo page when the type is unknown, as OCR reads by default", () => {
        for (const type of [undefined, "", "default", "somethingElse"]) {
            expect(documentShape(type)).toBe(DocumentShape.PassportPage)
        }
    })
})

describe("holdingGuide", () => {
    it("puts the document next to the face, at the size of the real one", () => {
        const {width, height, face, document} = holdingGuide(DocumentShape.PassportPage)
        expect(document.x).toBeGreaterThan(face.cx + face.rx)
        expect(document.width / (2 * face.rx)).toBeCloseTo(125 / 150)
        expect(document.height / (2 * face.ry)).toBeCloseTo(88 / 200)
        expect([face.cx - face.rx, face.cy - face.ry, face.cy + face.ry]).toEqual([0, 0, height])
        expect(document.x + document.width).toBe(width)
    })

    it("holds the document at the height of the lower half of the face", () => {
        for (const shape of Object.values(DocumentShape)) {
            const {face, document} = holdingGuide(shape)
            const middle = document.y + document.height / 2
            expect(middle).toBeGreaterThan(face.cy)
            expect(document.y).toBeGreaterThan(face.cy - face.ry)
            expect(document.y + document.height).toBeLessThan(face.cy + face.ry)
        }
    })

    it("draws the document's photo and lines inside it", () => {
        for (const shape of Object.values(DocumentShape)) {
            const {document, photo, lines} = holdingGuide(shape)
            const inside = (x: number, y: number) =>
                x > document.x &&
                x < document.x + document.width &&
                y > document.y &&
                y < document.y + document.height
            expect(inside(photo.x, photo.y)).toBe(true)
            expect(inside(photo.x + photo.width, photo.y + photo.height)).toBe(true)
            expect(lines.length).toBeGreaterThan(0)
            for (const line of lines) {
                expect(inside(line.x1, line.y)).toBe(true)
                expect(inside(line.x2, line.y)).toBe(true)
            }
        }
    })

    it("draws a card smaller than a passport's page next to the same face", () => {
        const card = holdingGuide(DocumentShape.Card)
        const passport = holdingGuide(DocumentShape.PassportPage)
        expect(card.face).toEqual(passport.face)
        expect(card.document.width).toBeLessThan(passport.document.width)
        expect(card.document.width / card.document.height).toBeCloseTo(85.6 / 53.98)
    })
})
