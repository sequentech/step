// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

const path = require("path")

const sqlitePackage = path.dirname(require.resolve("@sqlite.org/sqlite-wasm/package.json"))

/** @type {import('jest').Config} */
module.exports = {
    collectCoverageFrom: [
        "src/**/*.{ts,tsx}",
        "!src/**/*.d.ts",
        "!src/**/*.test.{ts,tsx}",
        "!src/**/*.stories.{ts,tsx}",
        "!src/**/__stories__/**",
    ],
    coverageProvider: "babel",
    coverageReporters: ["text", "html", "lcov", "json", "json-summary"],
    testEnvironment: "node",
    testMatch: ["<rootDir>/src/**/*.test.{ts,tsx}"],
    moduleNameMapper: {
        "^@sqlite.org/sqlite-wasm$": path.join(sqlitePackage, "node.mjs"),
        "^@/(.*)$": "<rootDir>/src/$1",
        "^@sequentech/ui-core$": "<rootDir>/../ui-core/src/types/VotingChannel.ts",
    },
    transformIgnorePatterns: ["/node_modules/(?!@sqlite.org/)"],
    transform: {
        "^.+\\.(mjs|[jt]sx?)$": [
            "babel-jest",
            {
                compact: false,
                plugins: [path.join(__dirname, "jest.importMeta.cjs")],
                presets: [
                    ["@babel/preset-env", {targets: {node: "current"}}],
                    ["@babel/preset-react", {runtime: "automatic"}],
                    "@babel/preset-typescript",
                ],
            },
        ],
    },
}
