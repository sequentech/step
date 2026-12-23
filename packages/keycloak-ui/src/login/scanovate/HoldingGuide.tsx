// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {documentShape, holdingGuide} from "./guide"

// Lines as thin on a phone as on a computer, however big the outlines are.
const THIN = {vectorEffect: "non-scaling-stroke"} as const

/**
 * Faint outlines over the camera of where the face and the document go. They
 * are drawn over the camera only: the photo and the stillness check's samples
 * are taken from the camera, without them. They are placed on the screen, so
 * a mirrored camera leaves them where they are.
 */
export function HoldingGuide({documentType}: {documentType: string | undefined}) {
    const shape = documentShape(documentType)
    const {width, height, face, document, photo, lines} = holdingGuide(shape)
    const shoulders = [
        `M ${photo.x + photo.width * 0.14} ${photo.y + photo.height}`,
        `A ${photo.width * 0.36} ${photo.height * 0.36} 0 0 1`,
        `${photo.x + photo.width * 0.86} ${photo.y + photo.height}`,
    ].join(" ")
    return (
        <svg
            className="scanovate-holding-guide"
            aria-hidden="true"
            focusable="false"
            viewBox={`0 0 ${width} ${height}`}
            preserveAspectRatio="xMidYMid meet"
        >
            <ellipse className="scanovate-holding-guide-face" {...face} {...THIN} />
            <g className="scanovate-holding-guide-document" data-shape={shape}>
                <rect
                    x={document.x}
                    y={document.y}
                    width={document.width}
                    height={document.height}
                    rx={document.radius}
                    {...THIN}
                />
                <g className="scanovate-holding-guide-detail">
                    <rect {...photo} rx={1} {...THIN} />
                    <circle
                        cx={photo.x + photo.width / 2}
                        cy={photo.y + photo.height * 0.42}
                        r={photo.width * 0.22}
                        {...THIN}
                    />
                    <path d={shoulders} {...THIN} />
                    {lines.map((line) => (
                        <line
                            key={`${line.x1}-${line.y}`}
                            x1={line.x1}
                            x2={line.x2}
                            y1={line.y}
                            y2={line.y}
                            {...THIN}
                        />
                    ))}
                </g>
            </g>
        </svg>
    )
}
