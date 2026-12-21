// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

const path = require("path")

const ESLintPlugin = require("eslint-webpack-plugin")
const {ProgressPlugin} = require("webpack")

module.exports = function (env, argv) {
    return {
        mode: argv.mode,
        entry: path.resolve(__dirname, "src/index.tsx"),
        output: {
            filename: "index.js",
            library: {
                type: "module", // <-- ES module, no UMD bootstrap
            },
            path: path.resolve(__dirname, "dist"),
            clean: true,
        },
        experiments: {outputModule: true},
        devtool: "source-map",
        module: {
            rules: [
                {
                    test: /\.(js|ts)x?$/,
                    // Workspace packages are symlinked, so webpack resolves them
                    // to real paths outside node_modules. Their dist/ bundles are
                    // already built and must not be transpiled again.
                    exclude: /node_modules|[\\/]dist[\\/]/,
                    use: ["babel-loader", "ts-loader"],
                },
                {
                    type: "asset",
                    test: /\.(png|jpe?g|gif|ico|svg)$/i,
                },
            ],
        },
        // MUI and emotion must stay external including their subpaths
        // (e.g. "@mui/material/Dialog"): bundling a second MUI copy gives the
        // page two ModalManagers whose FocusTraps fight (BUG-CODE-006).
        externals: [
            {
                "react": "react",
                "react-dom": "react-dom",
                "react-router": "react-router",
                "mui-image": "mui-image",
                "react-i18next": "react-i18next",
                "react-apexcharts": "react-apexcharts",
                "@sequentech/ui-core": "@sequentech/ui-core",
            },
            /^@mui\/material(\/.*)?$/,
            /^@mui\/x-data-grid(\/.*)?$/,
            /^@emotion\/(react|styled)(\/.*)?$/,
        ],
        resolve: {
            alias: {
                "@root": path.resolve(__dirname, "src"),
            },
            extensions: [".js", ".jsx", ".ts", ".tsx"],
        },
        plugins: [
            new ProgressPlugin(),
            new ESLintPlugin({
                extensions: [".js", ".jsx", ".ts", ".tsx"],
            }),
        ],
    }
}
