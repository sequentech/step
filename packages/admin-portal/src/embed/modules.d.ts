// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// The portal's GraphQL introspection, minified, which vite.embed.config.ts provides.
declare module "virtual:admin-preview-schema" {
    const introspection: string
    export default introspection
}

// An asset's URL, a `data:` URL in the embed's single-file build.
declare module "*.wasm?url" {
    const url: string
    export default url
}
