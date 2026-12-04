// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Plugins as WebAssembly components of the `notifier-plugin` world
//! (`wit/notifier.wit`). Each call runs in a new instance with no network,
//! file or environment access, and is interrupted if it runs too long.

use crate::plugin::{NotifierPlugin, Outcome, Refused, Request, Response, Signer};
use anyhow::{anyhow, Context, Result};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use wasmtime::component::{Component, HasSelf, Linker, ResourceTable};
use wasmtime::{Config, Engine, Store};
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};

mod bindings {
    wasmtime::component::bindgen!({
        path: "wit/notifier.wit",
        world: "notifier-plugin",
    });
}

use bindings::sequent::notifier::signing;
use bindings::sequent::notifier::types as wit;
use bindings::{NotifierPlugin as Guest, NotifierPluginPre};

const WASM_EXTENSION: &str = "wasm";
/// How often the engine's clock advances.
const EPOCH_TICK: Duration = Duration::from_millis(100);
/// Ticks a plugin call may run for: five seconds.
const CALL_DEADLINE_TICKS: u64 = 50;

struct HostState {
    wasi: WasiCtx,
    table: ResourceTable,
    signer: Option<Arc<dyn Signer>>,
}

impl WasiView for HostState {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi,
            table: &mut self.table,
        }
    }
}

impl signing::Host for HostState {
    fn jws_sign(&mut self, payload: String, typ: Option<String>) -> Result<String, String> {
        let signer = self
            .signer
            .as_ref()
            .ok_or_else(|| "Signing is not available in this call".to_string())?;
        signer
            .jws_sign(&payload, typ.as_deref())
            .map_err(|err| format!("{err:#}"))
    }
}

/// The engine plugins run in, with the clock that bounds their calls.
pub fn engine() -> Result<Engine> {
    let mut config = Config::new();
    config.epoch_interruption(true);
    let engine = Engine::new(&config).map_err(|err| anyhow!("{err:#}"))?;
    let clock = engine.weak();
    std::thread::spawn(move || {
        while let Some(engine) = clock.upgrade() {
            engine.increment_epoch();
            drop(engine);
            std::thread::sleep(EPOCH_TICK);
        }
    });
    Ok(engine)
}

pub struct WasmPlugin {
    name: String,
    engine: Engine,
    pre: NotifierPluginPre<HostState>,
}

impl WasmPlugin {
    pub fn from_file(engine: &Engine, path: &Path) -> Result<Self> {
        let bytes =
            std::fs::read(path).with_context(|| format!("Error reading {}", path.display()))?;
        Self::from_bytes(engine, &bytes)
            .with_context(|| format!("Error loading plugin {}", path.display()))
    }

    pub fn from_bytes(engine: &Engine, bytes: &[u8]) -> Result<Self> {
        let component = Component::new(engine, bytes).map_err(|err| anyhow!("{err:#}"))?;
        let mut linker = Linker::<HostState>::new(engine);
        wasmtime_wasi::p2::add_to_linker_sync(&mut linker).map_err(|err| anyhow!("{err:#}"))?;
        signing::add_to_linker::<_, HasSelf<_>>(&mut linker, |state| state)
            .map_err(|err| anyhow!("{err:#}"))?;
        let pre = NotifierPluginPre::new(
            linker
                .instantiate_pre(&component)
                .map_err(|err| anyhow!("{err:#}"))?,
        )
        .map_err(|err| anyhow!("{err:#}"))?;
        let mut plugin = Self {
            name: String::new(),
            engine: engine.clone(),
            pre,
        };
        plugin.name = plugin.call(None, |guest, store| guest.call_name(store))?;
        Ok(plugin)
    }

    fn call<T>(
        &self,
        signer: Option<Arc<dyn Signer>>,
        hook: impl FnOnce(&Guest, &mut Store<HostState>) -> wasmtime::Result<T>,
    ) -> Result<T> {
        let mut store = Store::new(
            &self.engine,
            HostState {
                wasi: WasiCtx::builder().build(),
                table: ResourceTable::new(),
                signer,
            },
        );
        store.set_epoch_deadline(CALL_DEADLINE_TICKS);
        let guest = self
            .pre
            .instantiate(&mut store)
            .map_err(|err| anyhow!("{err:#}"))?;
        hook(&guest, &mut store).map_err(|err| anyhow!("{err:#}"))
    }
}

/// Loads every `.wasm` component of a directory, in name order.
pub fn load_directory(engine: &Engine, directory: &Path) -> Result<Vec<WasmPlugin>> {
    let mut paths: Vec<_> = std::fs::read_dir(directory)
        .with_context(|| format!("Error reading {}", directory.display()))?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == WASM_EXTENSION)
        })
        .collect();
    paths.sort();
    paths
        .iter()
        .map(|path| WasmPlugin::from_file(engine, path))
        .collect()
}

impl WasmPlugin {
    fn refused(&self, reason: String) -> anyhow::Error {
        Refused {
            plugin: self.name.clone(),
            reason,
        }
        .into()
    }
}

impl NotifierPlugin for WasmPlugin {
    fn name(&self) -> &str {
        &self.name
    }

    fn notification_key(&self, event: &str, config: &str) -> Result<Option<String>> {
        self.call(None, |guest, store| {
            guest.call_notification_key(store, event, config)
        })?
        .map_err(|reason| self.refused(reason))
    }

    fn build_request(
        &self,
        notification_id: &str,
        event: &str,
        config: &str,
        signer: Arc<dyn Signer>,
    ) -> Result<Request> {
        let request = self
            .call(Some(signer), |guest, store| {
                guest.call_build_request(store, notification_id, event, config)
            })?
            .map_err(|reason| self.refused(reason))?;
        Ok(Request {
            method: request.method,
            url: request.url,
            headers: request.headers,
            body: request.body,
            timeout_ms: request.timeout_ms,
        })
    }

    fn classify_response(&self, response: Response) -> Result<Outcome> {
        let response = wit::Response {
            status: response.status,
            headers: response.headers,
            body: response.body,
        };
        Ok(
            match self.call(None, |guest, store| {
                guest.call_classify_response(store, &response)
            })? {
                wit::Outcome::Delivered(code) => Outcome::Delivered(code),
                wit::Outcome::Retry(seconds) => Outcome::Retry(seconds),
                wit::Outcome::Failed(code) => Outcome::Failed(code),
            },
        )
    }

    fn build_reconciliation(
        &self,
        notifications: &str,
        config: &str,
        signer: Arc<dyn Signer>,
    ) -> Result<Vec<u8>> {
        self.call(Some(signer), |guest, store| {
            guest.call_build_reconciliation(store, notifications, config)
        })?
        .map_err(|reason| self.refused(reason))
    }
}
