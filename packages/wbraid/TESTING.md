<!--
SPDX-FileCopyrightText: 2026 Sequent Tech <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->
# Testing braid v0.6

The v0.6 stack (the `braid` trustee + the `b4` bulletin board) runs in two
environments — **native** and **wasm** — and is tested separately in each. See
`crates/braid/v0.6_spec.md` for the protocol itself.

The two environments also carry the two persistence backends
(`SqlitePersistence` native, `IndexedDbPersistence` wasm); each is covered within
its section below.

## Native

The default build (`default = ["native"]`), driven with `cargo`.

### Unit + integration tests

```sh
# From the repo root (wbraid/). --release because the crypto is slow in debug.
cargo test -p braid --release
```

- **Crate unit tests** — the datalog engine and accumulator, and the board client:
  the anti-rewrite boundary check, the DKG/tally board union, and the
  restart/anti-rewrite persistence test
  (`persisted_predicate_blocks_rewrite_across_restart`), which is what exercises
  `SqlitePersistence` (the native persistence backend).
- **`tests/test_protocol.rs`** (the end-to-end harnesses) — these use
  `NoOpPersistence` (a clean run does not exercise persistence/restart):
  - `test_protocol_memory` — DKG → mix → threshold-decrypt over an in-memory
    mock b4.
  - `test_protocol_memory_union` — one DKG, one tally over a child board unioned
    with it (§8.2).
  - `test_protocol_memory_union_batches` — one DKG reused by several tallies, each
    on its own child board (the union-as-batch mechanism).

### Whole workspace — what CI runs

```sh
# From the repo root (wbraid/). The features are not optional — see below.
cargo test --release --features sqlite,postgres
```

This is the command CI's test job runs (`.github/workflows/wbraid.yml`) and the
one to use before calling a change green: it covers all five crates. The
features matter because `b4`'s server dependencies (`tokio`, `axum`, `sqlx`,
the AWS SDK) sit behind its `native` feature, which has **no default** — so a
plain `cargo test`, or `cargo test -p b4`, fails to compile b4's tests with
"unresolved import `b4::app`" / "cannot find crate `tokio`". That is an
invocation error, not a regression; `sqlite` and `postgres` each imply
`native`. To test b4 on its own: `cargo test -p b4 --release --features sqlite`.

CI's other gates, runnable the same way: `cargo fmt -- --check`;
`cargo clippy --workspace --exclude vsc --features sqlite,postgres --all-targets --no-deps -- -D warnings`;
`cargo clippy -p vsc --no-deps`; and the wasm-core build (Wasm, below). The
Verificatum interop suite is opt-in and documented in `crates/v2v/TESTING.md`.

### Live-b4 tests (opt-in)

Two harnesses talk to a real `b4` over HTTP and are `#[ignore]`d so the default
run stays hermetic. Both need `b4` **and** its S3 storage: b4 stores every message
body in S3, so any live-b4 run touches S3 regardless of the test. They differ in 
the *client* board setup:

- `test_protocol_http` — single board, `NoOpPersistence` (no client-side
  persistence).
- `test_protocol_http_union` — DKG/tally board union with client-side
  `SqlitePersistence`.

```sh
# Terminal 1:  .\localstack.ps1     (S3 storage on :4566)    [bash: ./localstack.sh]
# Terminal 2:  .\b4.ps1             (b4 server on :3005)     [bash: ./b4.sh]
# Terminal 3:
cargo test -p braid --release -- --ignored
```

Each `.ps1` has a bash twin of the same name for the devcontainer; the flags
map one-to-one (`.\b4.ps1 -Reset -NoRun` ⇄ `./b4.sh --reset --no-run`). There,
b4 is the `b4v6` compose service (opt-in `wbraid` profile in
`.devcontainer/docker-compose-base.yml`, next to `localstack`) that `./b4.sh`
brings up by name and `./b4.sh --reset` wipes (its SQLite file lives in the
service's data volume); `.devcontainer/.env.development` (exported into every
devenv shell) points the two live-b4 tests at it via
`WBRAID_B4_URL=http://b4v6:3005` and `b4.sh` at the `localstack` storage service
via `WBRAID_S3_ENDPOINT_URL`. Unset, everything keeps the upstream defaults above.

In CI the same two tests run in the `live-b4` job of
`.github/workflows/wbraid.yml` — LocalStack as a service container, `b4v6`
built and started on the runner — opt-in via the `wbraid-live-b4` pull-request
label, since a release build plus two full protocol runs is slow.

### Prerequisites

- A stable Rust toolchain (for the default build).
- For the live-b4 tests: **Docker** + the **AWS CLI** — `localstack.ps1` starts
  the S3 storage and creates the `wbraid-messages` bucket when it is missing —
  and the **`b4`** server (`b4.ps1` sets the S3 endpoint/credentials and points
  `DATABASE_URL` at a repo-root `b4.db` sqlite db). In the devcontainer, 
  `localstack.sh` starts the `localstack` compose service instead (opt-in `wbraid`
  profile in `.devcontainer/docker-compose-base.yml`) and `b4.sh` the `b4v6` one; 
  the S3 endpoint is `http://localstack:4566` on the project network — `b4.sh`
  picks the right endpoint automatically, and falls back to the `amazon/aws-cli`
  docker image when the AWS CLI is not installed.
- The storage is MinIO (the pinned `pgsty/silo` image the stack's `minio`
  service runs) on LocalStack's port 4566, with its data in the
  `wbraid_storage` volume, so message bodies survive restarts and rebuilds.
  LocalStack kept them only until it restarted, which left every older board
  unreadable. The scripts keep their `localstack` names. Its dev-only
  credentials are `wbraid-dev` / `wbraid-dev-storage`; MinIO allows browsers'
  CORS requests from any origin, so there are no CORS rules to apply.
  `docker volume rm wbraid_storage` (`docker compose down -v` in the
  devcontainer) removes the bodies; reset b4's database with them
  (`b4.sh --reset`).

## Wasm

The trustee also compiles to `wasm32-unknown-unknown` and runs in the browser.
Three things are tested: the IndexedDB persistence backend and the peer-message
regressions (headless), and the full protocol running under wasm (interactively).

The protocol itself **cannot** be tested headless. The crypto is rayon-parallel,
so a wasm build that runs it needs the `wasm-bindgen-rayon` thread pool → the
atomics / shared-memory build → an async executor that needs `Atomics.waitAsync`
on `SharedArrayBuffer` (cross-origin isolation via COOP/COEP). The `wasm-bindgen`
headless test runner serves plain HTTP without that isolation, so the atomics
build's async tests can't run there (they fail with `memory access out of
bounds`). So the headless tests are restricted to I/O and single steps, and the
protocol-under-wasm is validated interactively in a real browser (which can
provide COOP/COEP) — backed by the native protocol tests above.

### Headless tests (persistence, peer-message regressions)

```sh
# From the repo root (wbraid/), NOT crates/braid.
.\test-wasm.ps1         # bash: ./test-wasm.sh
```

Runs, in headless Chrome:

- `tests/wasm_indexeddb.rs`: the `IndexedDbPersistence` round-trip + idempotency.
- braid's unit tests marked `wasm_bindgen_test` (`--lib`): malformed peer
  messages (a copied dealing, copied partial decryptions, a dealing without the
  trustee's share) return errors. The browser build aborts on panic, so
  `catch_unwind` cannot isolate a board there; a panic fails the run.

- Builds `--release`, as `build-wasm` does: a debug build of `compute_public_key`
  overflows wasm's 1 MiB stack (no guard page) and traps as `index out of bounds`.
- Uses the **`wasm-core`** feature (no `wasm-bindgen-rayon`, hence no atomics), so
  it runs in plain headless Chrome with no SharedArrayBuffer / COOP setup.
- **Run from the repo root**, so the atomics `.cargo/config.toml` under
  `crates/braid` is not applied. Also ensure `RUSTFLAGS` is empty — a leftover
  `-C target-feature=+atomics…` from a prior production build silently produces a
  shared-memory binary that then fails here (`$env:RUSTFLAGS=""`).
- Set `NO_HEADLESS=1` to watch the browser.

### Interactive emulator (full protocol under wasm)

`emulator.html` runs browser-hosted trustees against a live `b4`, driving the full
protocol a round at a time — the production-shaped setting and the primary
validation that the protocol runs correctly under wasm.

```sh
# Terminal 1:
.\localstack.ps1        # S3 storage in docker + creates the bucket
# Terminal 2:
.\b4.ps1                # b4 server on :3005 (SQLite + S3)
# Terminal 3:
.\serve.ps1             # clears RUSTFLAGS, builds the wasm client (build-wasm.ps1,
                        # nightly + atomics + wasm-bindgen-rayon), then serves on
                        # :8085 with COOP/COEP (server.py)

# bash: ./localstack.sh / ./b4.sh / ./serve.sh. In the devcontainer serve.sh
# listens on WBRAID_SERVE_PORT (8085 by default) and b4 is the b4v6 compose
# service, forwarded to the host as 127.0.0.1:3005, so open
# http://127.0.0.1:8085/emulator.html and set its URL field to
# http://127.0.0.1:3005.
```

In the devcontainer, the presigned S3 URLs that b4 hands the browser point at
`http://localhost:4566`; the port itself is forwarded by `.devcontainer/devcontainer.json`.

Then open <http://127.0.0.1:8085/emulator.html> and:

1. **Create new board** — set trustees, threshold and width, then create: generates
   the committee, creates the DKG board on b4, posts the configuration.
2. **Step to fixpoint** — runs the DKG. (**Step once**, and the per-trustee **Step**
   buttons, advance one round or one trustee at a time instead.)
3. **New tally** → **Step to fixpoint** → **Verify plaintexts** — mixes and
   threshold-decrypts a fresh ciphertext set on a child board unioned with the DKG;
   Verify confirms the plaintexts match the encrypted inputs.
4. **New tally** again — reuses the same DKG (the batch mechanism, §8.2). The
   Tallies panel lists every tally started; **Open** on an earlier one reconnects to
   its board and stores.
5. **Refresh the page** — nothing to export or paste: the setup (keys and
   `Configuration`) is kept in `localStorage`, and on load the page reconnects by
   itself, reloading the board contents, the committed sets and the DKG public key
   from b4 and IndexedDB and resuming an in-progress tally. This is the
   persistence-across-refresh test — the committed set surviving the reload is what
   the anti-rewrite guarantee (§6.2) rests on. (Moving a setup to a *different*
   browser is a separate, API-only path — `Emulator::export`/`import` — not exposed
   on the page.)

Validates the full DKG → mix → threshold-decrypt under wasm; live b4 + S3;
per-trustee IndexedDB persistence; the DKG/tally board union and multiple tallies
over one DKG; and automatic reconnect across a page refresh. Manual by design (see
the note above).

### Prerequisites

- The `wasm32-unknown-unknown` target (`rustup target add wasm32-unknown-unknown`).
- **`wasm-bindgen-test-runner`** (ships with `wasm-bindgen-cli`, version-matched to
  the pinned `wasm-bindgen`) and a WebDriver on `PATH` — **Chrome +
  `chromedriver`**, or **Firefox + `geckodriver`** — for the headless test. The
  devcontainer ships geckodriver and Firefox, and its `devenv.nix` pins the
  matching `wasm-bindgen-cli` (both Cargo workspaces in the repository pin the
  same `wasm-bindgen`); `test-wasm.sh` and `build-wasm.sh` check the match.
- A **nightly** toolchain — for the production wasm build (`build-wasm.ps1` sets a
  nightly override under `crates/braid`, whose `.cargo/config.toml` forces the
  atomics target-features), plus **Python** for `server.py` (the COOP/COEP dev
  server). `build-wasm.sh` instead stays on stable and uses `RUSTC_BOOTSTRAP=1`
  (the toolchain must ship `rust-src`; the devcontainer's does).
- For the emulator: **Docker** (the S3 storage) + **`b4`**, as in the Native live-b4
  prerequisites.
- **`RUSTFLAGS` caveat** — clear any inherited `RUSTFLAGS` before the headless test
  (and run it from the repo root); `serve.ps1` clears it itself before the
  production build.
