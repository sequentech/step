// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

const path = require("path")
// webpack.config.js
const webpack = require("webpack")
const dotenv = require("dotenv")

// this will update the process.env with environment variables in .env file
dotenv.config()

const ESLintPlugin = require("eslint-webpack-plugin")
const {ProgressPlugin} = require("webpack")
const HtmlWebpackPlugin = require("html-webpack-plugin")
const CopyWebpackPlugin = require("copy-webpack-plugin")
const {withPortalDevelopment} = require("../ui-essentials/webpack.portal.cjs")
const {sequentCoreWebpackAlias} = require("../ui-core/sequent-core-dev.cjs")
const {devProxy} = require("./dev-proxy.cjs")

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

module.exports = function (env, argv) {
    const isProduction = argv.mode === "production"
    return withPortalDevelopment(__dirname, {
        mode: argv.mode,
        entry: {
            "index": path.resolve(__dirname, "src/index.tsx"),
            "historical-import-worker": path.resolve(
                __dirname,
                "src/services/HistoricalImportWorker.ts"
            ),
            "signed-delivery-worker": path.resolve(
                __dirname,
                "src/services/SignedDeliveryWorker.ts"
            ),
        },
        output: {
            // Production files carry a content hash and live under assets/,
            // so nginx can mark them immutable (see ../default.conf) and a
            // deploy can never be served a stale cached bundle. The worker
            // entries keep their name: they are loaded by a fixed URL.
            filename: (pathData) =>
                isProduction && pathData.chunk.name === "index"
                    ? "assets/[name].[contenthash].js"
                    : "[name].js",
            chunkFilename: isProduction ? "assets/[name].[contenthash].js" : "[name].chunk.js",
            assetModuleFilename: "assets/[hash][ext][query]",
            path: path.resolve(__dirname, "dist"),
            publicPath: "/", // Set to empty string to ensure correct base path
            clean: true,
        },
        devtool: "source-map",
        module: {
            rules: [
                {
                    test: /\.css$/i,
                    include: [path.resolve(__dirname, "src"), /node_modules/],
                    use: ["style-loader", "css-loader", "postcss-loader"],
                },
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
        externals: {},
        resolve: {
            fallback: {
                fs: false,
                path: require.resolve("path-browserify"),
                crypto: require.resolve("crypto-browserify"),
                vm: require.resolve("vm-browserify"),
                stream: require.resolve("stream-browserify"),
            },
            alias: {
                "@root": path.resolve(__dirname, "src"),
                "@": path.resolve(__dirname, "src"),
                ...sequentCoreWebpackAlias(argv.mode),
            },
            extensions: [".js", ".jsx", ".ts", ".tsx"],
        },
        ignoreWarnings: [
            // Silence the wasm-bindgen-rayon dynamic importScripts warning
            {
                module: /workerHelpers\.no-bundler\.js/,
                message: /Critical dependency: the request of a dependency is an expression/,
            },
        ],
        plugins: [
            new InterpolateHtmlPlugin({
                PUBLIC_URL: "", // Provide replacements for variables
            }),
            new HtmlWebpackPlugin({
                chunks: ["index"],
                template: path.resolve(__dirname, "public/index.html"),
                favicon: path.resolve(__dirname, "public/favicon.ico"),
                filename: "./index.html",
                favicon: "./public/favicon.ico",
                // pass variables to the template
                templateParameters: {
                    PUBLIC_URL: "", // Replace %PUBLIC_URL% with an empty string
                },
            }),

            // Configure CopyWebpackPlugin to include a list of files from 'public/' into 'dist/'
            new CopyWebpackPlugin({
                patterns: [
                    // Optional converter: deployed locally, fetched only when configured.
                    {
                        from: require.resolve("sequent-election-config/index.js"),
                        to: "wasm/election_event_import_converter.js",
                    },
                    {
                        from: require.resolve("sequent-election-config/index_bg.wasm"),
                        to: "wasm/election_event_import_converter_bg.wasm",
                    },
                    {
                        from: path.resolve(__dirname, "public"), // Source folder
                        to: path.resolve(__dirname, "dist"), // Destination folder
                        globOptions: {
                            ignore: [
                                // Ignore all .html and .ico files (as examples, you can modify as needed)
                                "**/index.html",
                                "**/favicon.ico",
                            ],
                        },
                    },
                ],
            }),
            new ProgressPlugin(),
            new ESLintPlugin({
                extensions: [".js", ".jsx", ".ts", ".tsx"],
            }),
            new webpack.DefinePlugin({
                "process.env.PUBLIC_URL": JSON.stringify(process.env.PUBLIC_URL ?? ""),
                "process.env.MAX_DIFF_LINES": JSON.stringify(process.env.MAX_DIFF_LINES),
                "process.env.SECONDS_TO_SHOW_COUNTDOWN": JSON.stringify(
                    process.env.SECONDS_TO_SHOW_COUNTDOWN
                ),
                "process.env.SECONDS_TO_SHOW_ALERT": JSON.stringify(
                    process.env.SECONDS_TO_SHOW_ALERT
                ),
            }),
        ],
        watchOptions: {
            ignored: /node_modules/,
        },
        devServer: {
            static: [
                {directory: path.resolve(__dirname, "dist")},
                {
                    directory: path.resolve(
                        __dirname,
                        "../../beyond/packages/ivr-emulator-wasm/web/wasm"
                    ),
                    publicPath: "/wasm",
                },
            ],
            compress: true, // Enable gzip compression
            port: 3002,
            open: true, // Automatically open the browser
            historyApiFallback: true,
            // Same-origin forwards to Harvest, as the deployed web servers do:
            // /b4/ for browser trustees, and the exact package intake path.
            proxy: devProxy(process.env.HARVEST_DOMAIN),
            headers: {
                // Required together for SharedArrayBuffer/Atomics support,
                // used by browser worker builds.
                "Cross-Origin-Opener-Policy": "same-origin",
                "Cross-Origin-Embedder-Policy": "require-corp",
                "Cross-Origin-Resource-Policy": "cross-origin",
            },
        },
    })
}
