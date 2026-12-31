// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

const path = require("path")

const sqlitePackage = path.dirname(require.resolve("@sqlite.org/sqlite-wasm/package.json"))

/** @type {import('jest').Config} */
module.exports = {
    testEnvironment: "node",
    testMatch: ["<rootDir>/src/**/*.test.ts"],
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
