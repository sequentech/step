// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

const path = require("path")

const ESLintPlugin = require("eslint-webpack-plugin")
const {ProgressPlugin} = require("webpack")
const HtmlWebpackPlugin = require("html-webpack-plugin")
const CopyWebpackPlugin = require("copy-webpack-plugin")

class InterpolateHtmlPlugin {
    // Replaces %VARIABLE% with the corresponding variable from the replacements object
    constructor(replacements) {
        this.replacements = replacements
    }

    apply(compiler) {
        compiler.hooks.compilation.tap("InterpolateHtmlPlugin", (compilation) => {
            HtmlWebpackPlugin.getHooks(compilation).beforeEmit.tapAsync(
                "InterpolateHtmlPlugin", // The name of this plugin
                (data, cb) => {
                    // Use the variable values to replace the placeholders
                    Object.keys(this.replacements).forEach((key) => {
                        const value = this.replacements[key]
                        // Create a global regular expression to find all instances
                        data.html = data.html.replace(new RegExp(`%${key}%`, "g"), value)
                    })
                    cb(null, data)
                }
            )
        })
    }
}

const PRODUCTION_MODE = "production"
const VOTING_PORTAL = "voting-portal"
const PUBLIC_BALLOT_LOCATOR = "public-ballot-locator"

const UI_CORE_SOURCES = path.resolve(__dirname, "../ui-core/src")
const UI_ESSENTIALS_SOURCES = path.resolve(__dirname, "../ui-essentials/src")

/**
 * The public ballot check, which anyone with a Ballot ID may open: possibly many
 * more people than vote in the portal. It is built apart so that they download
 * none of the voters' application, and from the sources of the shared libraries,
 * whose bundles can only be included whole.
 */
const publicBallotLocator = ({mode, devtool, output, module, resolve}) => ({
    name: PUBLIC_BALLOT_LOCATOR,
    // The voting portal's build empties the folder that both write to.
    dependencies: [VOTING_PORTAL],
    mode,
    entry: path.resolve(__dirname, "src/publicBallotLocator.tsx"),
    output: {
        filename: `${PUBLIC_BALLOT_LOCATOR}.js`,
        path: output.path,
        publicPath: output.publicPath,
    },
    devtool,
    module: {
        rules: [
            ...module.rules,
            {
                include: [UI_CORE_SOURCES, UI_ESSENTIALS_SOURCES],
                sideEffects: false,
            },
        ],
    },
    resolve: {
        ...resolve,
        alias: {
            ...resolve.alias,
            // Its other build brings along a second copy of the MUI libraries.
            "@mui/icons-material": "@mui/icons-material/esm",
            "@sequentech/ui-core$": UI_CORE_SOURCES,
            "@sequentech/ui-essentials$": UI_ESSENTIALS_SOURCES,
        },
    },
    plugins: [
        new HtmlWebpackPlugin({
            template: path.resolve(__dirname, `public/${PUBLIC_BALLOT_LOCATOR}.html`),
            filename: `${PUBLIC_BALLOT_LOCATOR}.html`,
        }),
    ],
    // Fails the build when an import makes the page much larger.
    performance:
        mode === PRODUCTION_MODE
            ? {hints: "error", maxAssetSize: 870_000, maxEntrypointSize: 870_000}
            : false,
})

module.exports = function (env, argv) {
    const votingPortal = {
        name: VOTING_PORTAL,
        mode: argv.mode,
        entry: path.resolve(__dirname, "src/index.tsx"),
        output: {
            filename: "index.js",
            path: path.resolve(__dirname, "dist"),
            publicPath: "/", // Set to empty string to ensure correct base path
            clean: true,
        },
        devtool: "source-map",
        module: {
            rules: [
                {
                    test: /\.css$/i,
                    include: [
                        path.resolve(__dirname, "src"),
                        path.resolve(__dirname, "../node_modules/@mui/x-data-grid"),
                    ],
                    use: ["style-loader", "css-loader", "postcss-loader"],
                },
                {
                    test: /\.(js|ts)x?$/,
                    // Workspace packages are symlinked, so webpack resolves them
                    // to real paths outside node_modules. Their dist/ bundles are
                    // already built and must not be transpiled again.
                    exclude: /node_modules|[\\/]dist[\\/]/,
                    use: [
                        "babel-loader",
                        {
                            loader: "ts-loader",
                            options: {
                                transpileOnly: true,
                            },
                        },
                    ],
                },
                {
                    type: "asset",
                    test: /\.(png|jpe?g|gif|ico|svg)$/i,
                },
            ],
        },
        externals: {},
        resolve: {
            alias: {
                "@root": path.resolve(__dirname, "src"),
                "@": path.resolve(__dirname, "src"),
            },
            extensions: [".js", ".jsx", ".ts", ".tsx"],
        },
        plugins: [
            new InterpolateHtmlPlugin({
                PUBLIC_URL: "", // Provide replacements for variables
            }),
            new HtmlWebpackPlugin({
                template: path.resolve(__dirname, "public/index.html"),
                filename: "./index.html",
                // pass variables to the template
                templateParameters: {
                    PUBLIC_URL: "", // Replace %PUBLIC_URL% with an empty string
                },
            }),

            // Configure CopyWebpackPlugin to include a list of files from 'public/' into 'dist/'
            new CopyWebpackPlugin({
                patterns: [
                    {
                        from: path.resolve(__dirname, "public"), // Source folder
                        to: path.resolve(__dirname, "dist"), // Destination folder
                        globOptions: {
                            ignore: ["**/index.html", `**/${PUBLIC_BALLOT_LOCATOR}.html`],
                        },
                    },
                ],
            }),
            new ProgressPlugin(),
            new ESLintPlugin(),
        ],
        devServer: {
            static: {
                directory: path.resolve(__dirname, "dist"),
            },
            compress: true, // Enable gzip compression
            port: 3000, // Run on port 3000
            open: true, // Automatically open the browser
            historyApiFallback: {
                // As the web server does in production (packages/default.conf).
                rewrites: [
                    {
                        from: /^\/tenant\/[^/]+\/event\/[^/]+\/election\/[^/]+\/public-ballot-locator\/?$/,
                        to: `/${PUBLIC_BALLOT_LOCATOR}.html`,
                    },
                ],
            },
        },
    }

    return [votingPortal, publicBallotLocator(votingPortal)]
}
