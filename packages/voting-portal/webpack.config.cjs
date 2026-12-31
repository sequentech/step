// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

const path = require("path")

const ESLintPlugin = require("eslint-webpack-plugin")
const {ProgressPlugin} = require("webpack")
const HtmlWebpackPlugin = require("html-webpack-plugin")
const CopyWebpackPlugin = require("copy-webpack-plugin")
const {withPortalDevelopment} = require("../ui-essentials/webpack.portal.cjs")
const {sequentCoreWebpackAlias} = require("../ui-core/sequent-core-dev.cjs")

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
        entry: path.resolve(__dirname, "src/index.tsx"),
        output: {
            // Production files carry a content hash and live under assets/,
            // so nginx can mark them immutable (see ../default.conf) and a
            // deploy can never be served a stale cached bundle.
            filename: isProduction ? "assets/[name].[contenthash].js" : "index.js",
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
                ...sequentCoreWebpackAlias(argv.mode),
            },
            extensions: [".js", ".jsx", ".ts", ".tsx"],
        },
        plugins: [
            new InterpolateHtmlPlugin({
                PUBLIC_URL: "", // Provide replacements for variables
            }),
            new HtmlWebpackPlugin({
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
            new ESLintPlugin(),
        ],
        devServer: {
            static: {
                directory: path.resolve(__dirname, "dist"),
            },
            compress: true, // Enable gzip compression
            port: 3000,
            open: true, // Automatically open the browser
            historyApiFallback: true,
            headers: {
                // Required together for SharedArrayBuffer/Atomics support,
                // needed by multi-threaded wasm builds.
                "Cross-Origin-Opener-Policy": "same-origin",
                "Cross-Origin-Embedder-Policy": "require-corp",
                "Cross-Origin-Resource-Policy": "cross-origin",
                // As the production image sends it: the portal never captures the screen.
                "Permissions-Policy": "display-capture=()",
            },
        },
        watchOptions: {
            ignored: /node_modules/,
        },
    })
}
