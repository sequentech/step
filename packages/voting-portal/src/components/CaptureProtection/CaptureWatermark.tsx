// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {useTranslation} from "react-i18next"
import {styled} from "@mui/material/styles"

// One watermark is on a page at a time, and a fixed id keeps its markup the same for
// every voter.
const PATTERN_ID = "capture-watermark-pattern"
const FONT_SIZE = 18
// Each character gets this much room; `textLength` fits the line to it, so a long
// translation doesn't run into the next one.
const CHARACTER_WIDTH = 10
const GAP = 72
const ROW_HEIGHT = 96

const Layer = styled("svg")(({theme}) => ({
    position: "fixed",
    inset: 0,
    width: "100%",
    height: "100%",
    pointerEvents: "none",
    // Over the ballot and the header, under dialogs and reminders.
    zIndex: theme.zIndex.drawer,
    color: theme.palette.text.primary,
    opacity: 0.1,
}))

/**
 * A repeated diagonal line over the ballot, saying that it is secret and not to be
 * captured. It says only that: the voter's name, a ballot ID or a time in it would make a
 * capture better proof of how someone voted, which is what a vote buyer asks for.
 */
export const CaptureWatermark: React.FC = () => {
    const {t} = useTranslation()
    const text = t("captureProtection.watermark")
    const textLength = Math.max(text.length, 1) * CHARACTER_WIDTH
    const width = textLength + GAP
    const line = (x: number, y: number) => (
        <text
            className="capture-watermark-text"
            x={x}
            y={y}
            textLength={textLength}
            lengthAdjust="spacingAndGlyphs"
        >
            {text}
        </text>
    )

    return (
        <Layer
            className="capture-watermark"
            data-testid="capture-watermark"
            aria-hidden="true"
            focusable="false"
        >
            <defs className="capture-watermark-defs">
                <pattern
                    className="capture-watermark-pattern"
                    id={PATTERN_ID}
                    width={width}
                    height={ROW_HEIGHT * 2}
                    patternUnits="userSpaceOnUse"
                    patternTransform="rotate(-30)"
                >
                    <g
                        className="capture-watermark-lines"
                        fill="currentColor"
                        fontSize={FONT_SIZE}
                        fontWeight={600}
                    >
                        {line(0, ROW_HEIGHT / 2)}
                        {/* The second row is offset by half a line; the copy on the left
                            completes the part the tile's right edge cuts off. */}
                        {line(width / 2, ROW_HEIGHT * 1.5)}
                        {line(-width / 2, ROW_HEIGHT * 1.5)}
                    </g>
                </pattern>
            </defs>
            <rect
                className="capture-watermark-fill"
                width="100%"
                height="100%"
                fill={`url(#${PATTERN_ID})`}
            />
        </Layer>
    )
}
