<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->
# Shared template renderer

Pure Handlebars HTML generation extracted from `sequent-core::services::reports`. The `template_rendering` feature exposes it without PDF/network dependencies; the production `reports` feature includes it. This crate has no database, networking, Chromium or private repository dependency. A standalone Cargo workspace keeps browser/server WASM builds independent of platform services and native crypto tooling.

`studio_execute(JSON) -> JSON` and native `execute(Value) -> Value` support `catalog`, `render`, `import_v10`, `export_v10`, `import_zip`, `export_zip` and `validate_assets`. The old `import`/`export` CSV operations remain available for migration. The version 1 catalog contains all 28 template families shipped by `release/10.0`, pinned to `4c97c734f67f648cb7fca93556fdb34ccdc7df38`: eight database report types and 20 legacy public-asset families. User/system sources, original hashes, configuration, schemas and synthetic scenarios are generated with `catalog/generate_release_catalog.py`. Documented sample corrections fix image bindings, empty placeholders and legacy QR scripts; provenance records each difference. New catalog entries use the v10 HTML/PDF path. Older pre-render projects remain supported by the authoring engine.

`export_v10` emits the exact ten-column release CSV for database templates and a MinIO public-assets ZIP for legacy assets or explicit system-template deployment. Mixed selections contain both. It rejects runtime features absent in v10, including attached files, enabled pre-rendering and newer localization helpers. Scalar translation keys compile to literal wording while runtime bindings remain intact. `import_v10` accepts CSV or public-assets ZIP. See the companion Studio [v10 guide](https://github.com/sequentech/beyond/blob/feat/meta-13383-template-studio/main/docs/docusaurus/docs/engineering/template-studio/v10-compatibility.md).

Rendering composes user HTML into `rendered_user_template` in the system wrapper. Existing helpers remain unchanged; additional `studio_translate`, `studio_number` and `studio_date` helpers support compiled multilingual exports. Authoring helpers `t`, `number` and `date` resolve exact → base → default language catalogs without replacing runtime data expressions. Plural rules use CLDR data through `intl_pluralrules`; dates use deterministic input calendar dates, and decimal formatting uses locale separators.

The Studio archive ZIP codec is shared with the newer Windmill import/export tasks in this branch; unmodified release/10.0 uses CSV and does not accept that archive format. A versioned manifest points to UTF-8 Handlebars sources and real binary files; ordinary template settings and typed metadata remain JSON. Imports validate every path and reference and never extract an archive to the filesystem. Windmill binds imported records to the selected tenant. See [the bundle format and rendering contract](../../docs/docusaurus/docs/05-reference/template-renderer.md).

A template's optional `assets` map stores relative paths with `{ "mime": "…", "base64": "…" }` values in its existing JSON column. The pure renderer validates it and carries it in an inert HTML comment envelope. Native PDF transports consume the envelope in `sequent-core::services::template_pdf`; browser clients must not enable scripts in an authenticated application iframe. The legacy CSV decoder remains available for migration, and the explicit v10 operations preserve the release CSV/public-assets boundary.

```sh
cargo test --locked --manifest-path packages/template-renderer/Cargo.toml
cargo build --locked --manifest-path packages/template-renderer/Cargo.toml --release --target wasm32-unknown-unknown
wasm-bindgen --target web --out-dir /tmp/studio-web packages/template-renderer/target/wasm32-unknown-unknown/release/sequent_template_renderer.wasm
wasm-bindgen --target nodejs --out-dir /tmp/studio-node packages/template-renderer/target/wasm32-unknown-unknown/release/sequent_template_renderer.wasm
cargo run --locked --manifest-path packages/template-renderer/Cargo.toml --example parity
```

Use wasm-bindgen **0.2.104**. Beyond's companion package compares native parity vectors with both WASM targets and runs real PostgreSQL/MCP/browser tests. Inputs and HTML output are bounded; consumers run untrusted renders in workers with deadlines. HTML is untrusted: consumers must sandbox it and restrict network/script execution. The optional `template_pdf` feature exposes isolated native file rendering without the production AWS dependencies.

Related: https://github.com/sequentech/meta/issues/13383. Based on Step #3087; the private Studio implementation is in Beyond.

## Committed browser build (`pkg/`)

The Election Architect previews report templates with `pkg/` (wasm-bindgen `--target web`), which is committed so that the EMS and the Architect image build it from the pinned step's `packages/` with no Rust toolchain and no crate downloads (Meta #15597). After changing `src/`, `catalog/v1/`, `Cargo.toml` or `Cargo.lock`, run `./build-pkg.sh` and commit `pkg/`; CI runs `./build-pkg.sh --check`, which compares `pkg/SOURCE_SHA256` with the sources.
